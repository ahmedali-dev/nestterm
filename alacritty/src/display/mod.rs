//! The display subsystem including window management, font rasterization, and
//! GPU drawing.

use std::cmp;
use std::fmt::{self, Formatter};
use std::mem::{self, ManuallyDrop};
use std::num::NonZeroU32;
use std::ops::Deref;
use std::time::{Duration, Instant};

use glutin::config::GetGlConfig;
use glutin::context::{NotCurrentContext, PossiblyCurrentContext};
use glutin::display::GetGlDisplay;
use glutin::error::ErrorKind;
use glutin::prelude::*;
use glutin::surface::{Surface, SwapInterval, WindowSurface};

use log::{debug, info};
use parking_lot::MutexGuard;
use serde::{Deserialize, Serialize};
use winit::dpi::PhysicalSize;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::RawWindowHandle;
use winit::window::CursorIcon;

use crossfont::{Rasterize, Rasterizer, Size as FontSize};
use unicode_width::UnicodeWidthChar;

use alacritty_terminal::event::{EventListener, OnResize, WindowSize};
use alacritty_terminal::grid::Dimensions as TermDimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::selection::Selection;
use alacritty_terminal::term::blocks::BlockSpan;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{
    self, LineDamageBounds, MIN_COLUMNS, MIN_SCREEN_LINES, Term, TermDamage, TermMode,
};
use alacritty_terminal::vte::ansi::{CursorShape, NamedColor};

use crate::config::UiConfig;
use crate::config::debug::RendererPreference;
use crate::config::font::Font;
use crate::config::window::Dimensions;
#[cfg(not(windows))]
use crate::config::window::StartupMode;
use crate::display::bell::VisualBell;
use crate::display::color::{List, Rgb};
use crate::display::content::{RenderableContent, RenderableCursor};
use crate::display::cursor::IntoRects;
use crate::display::damage::{DamageTracker, damage_y_to_viewport_y};
use crate::display::hint::{HintMatch, HintState};
use crate::display::meter::Meter;
use crate::display::window::Window;
use crate::event::{Event, EventType, Mouse, SearchState};
use crate::message_bar::{MessageBuffer, MessageType};
use crate::renderer::image::ImageRenderer;
use crate::renderer::rects::{RenderLine, RenderLines, RenderRect};
use crate::renderer::{self, GlyphCache, Renderer, platform};
use crate::scheduler::{Scheduler, TimerId, Topic};
use crate::string::{ShortenDirection, StrShortener};

pub mod color;
pub mod content;
pub mod cursor;
pub mod hint;
pub mod anim;
pub mod complete;
pub mod design;
pub mod history;
pub mod icons;
pub mod cards;
mod menu;
pub mod bidi;
pub mod dock;
pub mod dress;
pub mod panes;
pub mod saved;
#[cfg(all(feature = "screen-reader", not(any(target_os = "macos", windows))))]
pub mod speech;
pub mod settings_panel;
pub mod shape;
pub mod tabs;
pub mod wallpaper;
pub mod popup;
pub mod shells;
mod shell_prompt;
pub mod learn;
pub mod lookup;
pub mod secrets;
pub mod sources;
pub mod system;
pub mod theme;
pub mod warp;
pub mod window;

mod block_menu;
mod block_view;
mod completion;
mod editor;
mod find_bar;
mod frame;
mod input_card;
#[cfg(test)]
mod regression_tests;
mod settings_view;
mod size;
mod tab_view;

pub use block_menu::BlockAction;
pub use block_view::*;
pub use completion::*;
pub use editor::*;
pub use find_bar::{FindTool, Tally, pattern as find_pattern};
pub use input_card::*;
pub use size::*;
pub use tab_view::*;

mod bell;
mod damage;
mod meter;
pub mod options;
pub mod paths;

/// The character used to shorten the visible text like uri preview or search regex.
const SHORTENER: char = '…';

/// Color which is used to highlight damaged rects when debugging.
const DAMAGE_RECT_COLOR: Rgb = Rgb::new(255, 0, 255);

#[derive(Debug)]
pub enum Error {
    /// Error with window management.
    Window(window::Error),

    /// Error dealing with fonts.
    Font(crossfont::Error),

    /// Error in renderer.
    Render(renderer::Error),

    /// Error during context operations.
    Context(glutin::error::Error),
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Window(err) => err.source(),
            Error::Font(err) => err.source(),
            Error::Render(err) => err.source(),
            Error::Context(err) => err.source(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Error::Window(err) => err.fmt(f),
            Error::Font(err) => err.fmt(f),
            Error::Render(err) => err.fmt(f),
            Error::Context(err) => err.fmt(f),
        }
    }
}

impl From<window::Error> for Error {
    fn from(val: window::Error) -> Self {
        Error::Window(val)
    }
}

impl From<crossfont::Error> for Error {
    fn from(val: crossfont::Error) -> Self {
        Error::Font(val)
    }
}

impl From<renderer::Error> for Error {
    fn from(val: renderer::Error) -> Self {
        Error::Render(val)
    }
}

impl From<glutin::error::Error> for Error {
    fn from(val: glutin::error::Error) -> Self {
        Error::Context(val)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptStyle { Warp, Lean, Powerline, Arrow, Boxed, Connected, Shell }
impl PromptStyle {
    const NAMES: [(&'static str, Self); 7] = [
        ("warp", Self::Warp),
        ("lean", Self::Lean),
        ("powerline", Self::Powerline),
        ("arrow", Self::Arrow),
        ("boxed", Self::Boxed),
        ("connected", Self::Connected),
        ("shell", Self::Shell),
    ];

    /// The environment's choice, else the saved one.
    pub fn preferred() -> Self {
        let name = std::env::var("NESTTERM_PROMPT_STYLE")
            .ok()
            .or_else(|| alacritty_terminal::settings::load("style"));
        Self::NAMES.iter().find(|(n, _)| name.as_deref() == Some(*n)).map_or(Self::Warp, |s| s.1)
    }

    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|(_, style)| *style == self).map_or("warp", |s| s.0)
    }
    pub fn symbol(self) -> &'static str {
        match self { Self::Arrow => "➜", Self::Powerline => "$", _ => "❯" }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockStyle { Flat, Warp, Card, Rail, Tab, Divider, None }

impl BlockStyle {
    const NAMES: [(&'static str, Self); 7] = [
        ("flat", Self::Flat),
        ("warp", Self::Warp),
        ("card", Self::Card),
        ("rail", Self::Rail),
        ("tab", Self::Tab),
        ("divider", Self::Divider),
        ("none", Self::None),
    ];

    pub fn preferred() -> Self {
        let name = alacritty_terminal::settings::load("blocks");
        Self::NAMES.iter().find(|(n, _)| name.as_deref() == Some(*n)).map_or(Self::Flat, |s| s.1)
    }

    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|(_, style)| *style == self).map_or("flat", |s| s.0)
    }
}

/// The shell's own prompt as laid out for a width.
type PromptCache = std::cell::RefCell<Option<(String, usize, std::rc::Rc<shell_prompt::Prompt>)>>;

/// What the display keeps about one terminal's place on screen.
pub struct PaneState {
    pub size_info: SizeInfo,
    pub part: Option<panes::Part>,
    input_hidden: bool,
    last_alt_screen: bool,
    last_vi_mode: bool,
    command_footer_lines: usize,
    input_margin: f32,
    input_inset: (usize, usize),
    input_card: Option<tabs::Area>,
    card_path: Option<([f32; 2], f32)>,
    selected_block: Option<u64>,
    hovered_block: Option<u64>,
    hovered_spot: Option<cards::Spot>,
    highlighted_hint: Option<HintMatch>,
    vi_highlighted_hint: Option<HintMatch>,
    block_menu: Option<block_menu::BlockMenu>,
    popup_menu: Option<popup::Popup>,
    spots: Vec<(tabs::Area, cards::Spot)>,
    last_took: Option<u64>,
    welcome_shown: bool,
    focused: bool,
    caret_at: Option<(f32, f32, Instant)>,
    typed_text: String,
    typed_new: Vec<(usize, usize, Instant)>,
    ghost_line: String,
    prompt_cache: PromptCache,
}

impl PaneState {
    /// For a terminal which was just started with this size.
    pub fn new(size_info: SizeInfo) -> Self {
        Self {
            size_info,
            part: None,
            input_hidden: false,
            last_alt_screen: false,
            last_vi_mode: false,
            command_footer_lines: 0,
            input_margin: 0.,
            input_inset: (0, 0),
            input_card: None,
            card_path: None,
            selected_block: None,
            hovered_block: None,
            hovered_spot: None,
            highlighted_hint: None,
            vi_highlighted_hint: None,
            block_menu: None,
            popup_menu: None,
            spots: Vec::new(),
            last_took: None,
            welcome_shown: false,
            focused: false,
            caret_at: None,
            typed_text: String::new(),
            typed_new: Vec::new(),
            ghost_line: String::new(),
            prompt_cache: Default::default(),
        }
    }
}

/// Folders which exist, or the search for them.
type FoundFolders = Result<Vec<String>, lookup::Pending<Vec<String>>>;

/// Everything the display remembers about one tab's shell.
pub struct TabView {
    pub command_input: CommandInput,
    shell_at_prompt: bool,
    shell_integration_seen: bool,
    shell_prompt: bool,
    pub shell_ps: Option<String>,
    running_since: Option<std::time::Instant>,
    pub shell_cwd: Option<String>,
    /// A name given by hand, instead of the folder.
    pub tab_name: Option<String>,
    last_exit_code: Option<i32>,
    command_blocks: Vec<CommandBlock>,
    branch_cache: Option<(String, Option<String>)>,
}

impl TabView {
    pub fn state(&self) -> tabs::TabState {
        tab_state(self.shell_integration_seen, self.shell_at_prompt, self.last_exit_code)
    }

    /// The command which is running in this tab.
    pub fn running(&self) -> Option<String> {
        (self.state() == tabs::TabState::Running).then(|| running_command(&self.command_blocks))?
    }

    /// State for a new shell, keeping the input history and chosen styles.
    pub fn following(input: &CommandInput, cwd: Option<String>) -> Self {
        let command_input = CommandInput {
            history: input.history.clone(),
            prompt_style: input.prompt_style,
            block_style: input.block_style,
            cwd: cwd.clone(),
            ..CommandInput::default()
        };
        Self {
            command_input,
            shell_at_prompt: true,
            shell_integration_seen: false,
            shell_prompt: false,
            shell_ps: None,
            tab_name: None,
            running_since: None,
            shell_cwd: cwd,
            last_exit_code: None,
            command_blocks: Vec::new(),
            branch_cache: None,
        }
    }
}

/// Whether a folder is on another computer: `host:/folder`.
pub(crate) fn is_remote(folder: &str) -> bool {
    alacritty_terminal::term::blocks::is_remote(folder)
}

fn percent_decode(raw: &str) -> String {
    let raw = raw.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok());
        match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(byte) if raw[i] == b'%' => {
                bytes.push(byte);
                i += 3;
            },
            _ => {
                bytes.push(raw[i]);
                i += 1;
            },
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn save_setting(key: &str, value: &str) {
    if let Err(err) = alacritty_terminal::settings::save(key, value) {
        log::warn!("Could not save {key}: {err}");
    }
}

/// Space around the grid so block borders have a margin on every side.
pub fn grid_padding(config: &UiConfig, scale: f32) -> (f32, f32) {
    let (x, y) = config.window.padding(scale);
    let shape = shape::current();
    let side = (shape.get(shape::Field::Margin) + shape.get(shape::Field::SidePadding)) as f32;
    (x.max((side * scale).floor()), y.max((24. * scale).floor()))
}

use design::mix;

/// The display wraps a window, font rasterizer, and GPU renderer.
pub struct Display {
    pub command_input: CommandInput,
    /// Block picked with the mouse; Copy takes it when no text is selected.
    pub selected_block: Option<u64>,

    /// A menu took the last press, so its release is not a block click.
    pub press_taken: bool,
    /// The open list of shells.
    pub shell_menu: Option<shells::ShellMenu>,
    pub shell_at_prompt: bool,
    pub shell_integration_seen: bool,
    /// The shell draws its own prompt (Starship or the user's).
    pub shell_prompt: bool,
    /// The user's own prompt as the shell last expanded it.
    /// A name for the tab on screen, instead of its folder.
    pub tab_name: Option<String>,
    pub shell_ps: Option<String>,
    /// Tab bar labels, and which of them is on screen.
    tabs: Vec<String>,
    pub active_tab: usize,
    tab_states: Vec<tabs::TabState>,
    tab_notes: Vec<tabs::TabNote>,
    /// A tab is held with the mouse, and follows it to another place.
    pub tab_held: bool,
    pub tab_layout: tabs::TabLayout,
    /// The open settings panel.
    pub settings: Option<settings_panel::SettingsPanel>,

    /// Whether the settings tab is in front.
    settings_shown: bool,

    /// Command block under the pointer, which offers to be copied.
    pub hovered_block: Option<u64>,
    pub copied_block: Option<u64>,

    /// Close button under the pointer.
    pub hovered_close: Option<usize>,
    /// The background in use: `none`, a built-in name or a file.
    background_name: String,
    /// The last image file, so stepping through backgrounds can return to it.
    custom_image: Option<String>,
    /// Width of the side bar in cells.
    tab_columns: f32,
    /// The side bar's edge is being dragged.
    resizing_tabs: bool,
    /// The layout to return to after hiding.
    shown_layout: tabs::TabLayout,
    /// Picture behind the terminal, and how strongly it shows.
    background: Option<ImageRenderer>,
    background_opacity: f32,
    /// Left by the input layer for the window to carry out.
    pub tab_request: Option<tabs::TabRequest>,
    /// Selected colour theme.
    theme: String,
    /// Its colours, and what was shown before while one blends into the other.
    theme_colors: List,
    theme_before: Option<(List, theme::UiColors)>,
    pub shell_cwd: Option<String>,
    pub last_exit_code: Option<i32>,
    pub command_blocks: Vec<CommandBlock>,
    branch_cache: Option<(String, Option<String>)>,
    /// The kind of project in a folder, for the input styles which name it.
    runtime_cache: Option<(String, Option<String>)>,
    pub command_footer_lines: usize,
    /// Free space under the input, in pixels.
    input_margin: f32,
    /// A command is running where the input was.
    pub input_hidden: bool,
    /// When the running command started.
    running_since: Option<std::time::Instant>,
    pub command_popup_rows: usize,
    /// Where the suggestion menu was last drawn.
    pub popup_menu: Option<popup::Popup>,
    /// Pixels the input's text sits below its rows, to centre it in the card.
    input_shift: f32,
    /// Keep the input centred, or along the bottom across the window.
    pub input_centered: bool,
    /// Columns at each side and lines below the input as last drawn.
    input_inset: (usize, usize),
    last_alt_screen: bool,
    /// The shell's own prompt as laid out for a width.
    prompt_cache: PromptCache,
    /// The pointer is on the button which hides or shows the tabs.
    hovered_corner: bool,
    last_vi_mode: bool,
    pub window: Window,

    /// The grid of the terminal on screen: that of the pane in use, if there
    /// are several. Its edges are in window pixels.
    pub size_info: SizeInfo,
    /// The same for the whole window, as if it had no panes.
    pub whole: SizeInfo,
    /// The part of the window, without the tabs, which the pane in use has.
    pub pane: Option<panes::Part>,
    /// Rows of the pane in use with right-to-left text.
    turned: dress::Rows,
    /// Lines between panes.
    pub dividers: Vec<tabs::Area>,

    /// Hint highlighted by the mouse.
    pub highlighted_hint: Option<HintMatch>,
    /// Frames since hint highlight was created.
    highlighted_hint_age: usize,

    /// Hint highlighted by the vi mode cursor.
    pub vi_highlighted_hint: Option<HintMatch>,
    /// Frames since hint highlight was created.
    vi_highlighted_hint_age: usize,

    pub raw_window_handle: RawWindowHandle,

    /// UI cursor visibility for blinking.
    pub cursor_hidden: bool,

    pub visual_bell: VisualBell,

    /// Mapped RGB values for each terminal color.
    pub colors: List,

    /// State of the keyboard hints.
    pub hint_state: HintState,

    /// Unprocessed display updates.
    pub pending_update: DisplayUpdate,

    /// The renderer update that takes place only once before the actual rendering.
    pub pending_renderer_update: Option<RendererUpdate>,

    /// The ime on the given display.
    pub ime: Ime,

    /// The state of the timer for frame scheduling.
    pub frame_timer: FrameTimer,

    /// Asked before closing something which is still running.
    pub close_prompt: Option<ClosePrompt>,

    /// Transitions in progress.
    pub anim: anim::Animator,
    /// The bar as it was, while it slides away or a new one slides in.
    bar_slide: Option<BarSlide>,
    /// The side bar's top tab, and wheel movement not yet a whole tab.
    first_tab: usize,
    tab_scroll_px: f32,
    /// The tab the highlight is moving from.
    tab_from: usize,
    /// The menu as last drawn, which is shown while it fades away.
    menu_frame: Option<menu::Frame>,
    menu_drawn: bool,
    /// Top of the highlight in the menu: where it left from and goes to.
    pick_path: Option<[f32; 2]>,
    /// The list the highlight belongs to: only within one does it glide.
    pick_list: (String, usize),
    /// Top of the menu's card: where it left from and goes to.
    menu_top: Option<[f32; 2]>,
    /// Start of the completed word, and the widest the menu was for it.
    menu_width: Option<(usize, f32)>,
    /// The input's card as last drawn, and the columns of text it shows.
    input_card: Option<tabs::Area>,
    input_columns: usize,
    /// Wheel movement over the input not yet used, in columns and lines.
    input_scroll: (f64, f64),
    caret_in_view: bool,
    /// Bottom edge for menus: the top of the input's card.
    menu_floor: f32,
    /// Top edge for menus: that of the output.
    menu_ceiling: f32,
    welcome_shown: bool,
    /// Milliseconds the last command took, as its block says.
    last_took: Option<u64>,
    /// Whether the window has the keyboard.
    focused: bool,
    /// The theme was just set to follow the system, whose mode is not known yet.
    pub ask_system: bool,
    /// The input's card: where its top left from, and where it belongs.
    card_path: Option<([f32; 2], f32)>,
    /// Places which do something when clicked, from the last frame.
    pub spots: Vec<(tabs::Area, cards::Spot)>,
    /// The one under the pointer.
    pub hovered_spot: Option<cards::Spot>,
    /// What can be done with a block, while that list is open.
    pub block_menu: Option<block_menu::BlockMenu>,
    /// The search has the keyboard, so the input shows no caret.
    finding: bool,
    /// The state swapped in belongs to a tab which is not on screen.
    pub out_of_sight: bool,
    /// The tab clicked last, to notice a double click.
    pub tab_clicked: Option<(usize, std::time::Instant)>,
    /// Folders the welcome screen offers, for the folder it was asked in.
    welcome_folders: Option<(String, FoundFolders)>,
    /// Start of the clock which turns spinners.
    epoch: Instant,
    /// Where the caret was drawn last, and when.
    caret_at: Option<(f32, f32, Instant)>,
    /// The input as last drawn, to tell which letters are new.
    typed_text: String,
    /// New letters: the first, how many, and since when.
    typed_new: Vec<(usize, usize, Instant)>,
    /// The line with its grey suggestion, as last drawn.
    ghost_line: String,
    /// Length of the input text last drawn, to notice typing.

    /// Damage tracker for the given display.
    pub damage_tracker: DamageTracker,

    /// Font size used by the window.
    pub font_size: FontSize,

    // Mouse point position when highlighting hints.
    hint_mouse_point: Option<Point>,

    renderer: ManuallyDrop<Renderer>,
    renderer_preference: Option<RendererPreference>,

    surface: ManuallyDrop<Surface<WindowSurface>>,

    context: ManuallyDrop<PossiblyCurrentContext>,

    glyph_cache: GlyphCache,
    meter: Meter,
}

impl Display {
    pub fn new(
        window: Window,
        gl_context: NotCurrentContext,
        config: &UiConfig,
        _tabbed: bool,
    ) -> Result<Display, Error> {
        let raw_window_handle = window.raw_window_handle();

        let scale_factor = window.scale_factor as f32;
        let rasterizer = Rasterizer::new()?;

        let font_size = config.font.size().scale(scale_factor);
        debug!("Loading \"{}\" font", config.font.normal().family);
        let font = config.font.clone().with_size(font_size);
        let mut glyph_cache = GlyphCache::new(rasterizer, &font)?;

        let metrics = glyph_cache.font_metrics();
        let (cell_width, cell_height) = compute_cell_size(config, &metrics);

        // Resize the window to account for the user configured size.
        if let Some(dimensions) = config.window.dimensions() {
            let size = window_size(config, dimensions, cell_width, cell_height, scale_factor);
            window.request_inner_size(size);
        }

        // Create the GL surface to draw into.
        let surface = platform::create_gl_surface(
            &gl_context,
            window.inner_size(),
            window.raw_window_handle(),
        )?;

        // Make the context current.
        let context = gl_context.make_current(&surface)?;

        // Create renderer.
        let mut renderer = Renderer::new(&context, config.debug.renderer)?;

        // Load font common glyphs to accelerate rendering.
        debug!("Filling glyph cache with common glyphs");
        renderer.with_loader(|mut api| {
            glyph_cache.reset_glyph_cache(&mut api);
        });

        let padding = grid_padding(config, window.scale_factor as f32);
        let viewport_size = window.inner_size();

        // Create new size with at least one column and row.
        let mut size_info = SizeInfo::for_window(
            viewport_size.width as f32,
            viewport_size.height as f32,
            cell_width,
            cell_height,
            padding.0,
            padding.1,
            config.window.dynamic_padding && config.window.dimensions().is_none(),
        );
        let tab_layout = alacritty_terminal::settings::load("tabs")
            .and_then(|name| tabs::TabLayout::parse(&name))
            .unwrap_or_default();
        let tab_columns = alacritty_terminal::settings::load("tab_width")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(tabs::SIDE_COLUMNS);
        reserve_tabs(&mut size_info, tab_layout, tab_columns);
        apply_block_spacing(cell_height, window.scale_factor as f32);
        // Reserve the command input from the first frame.
        size_info.reserve_lines(input_layout(PromptStyle::preferred(), 0, 1, 1).rows);

        info!("Cell size: {cell_width} x {cell_height}");
        info!("Padding: {} x {}", size_info.padding_x(), size_info.padding_y());
        info!("Width: {}, Height: {}", size_info.width(), size_info.height());

        // Update OpenGL projection.
        renderer.resize(&size_info);

        // Clear screen.
        dock::reload();
        let look = dock::look();
        let background_color =
            look.map_or(config.colors.primary.background, |look| look.background);
        let opacity = look.map_or(config.window_opacity(), |look| look.opacity);
        renderer.clear(background_color, opacity);
        window.set_transparent(opacity < 1.);

        // Disable shadows for transparent windows on macOS.
        #[cfg(target_os = "macos")]
        window.set_has_shadow(opacity >= 1.0);

        let is_wayland = matches!(raw_window_handle, RawWindowHandle::Wayland(_));

        // On Wayland we can safely ignore this call, since the window isn't visible until you
        // actually draw something into it and commit those changes.
        if !is_wayland {
            surface.swap_buffers(&context).expect("failed to swap buffers.");
            renderer.finish();
        }

        // Set resize increments for the newly created window.
        if config.window.resize_increments {
            window.set_resize_increments(PhysicalSize::new(cell_width, cell_height));
        }

        window.set_visible(true);

        // Always focus new windows, even if no Alacritty window is currently focused.
        #[cfg(target_os = "macos")]
        window.focus_window();

        #[allow(clippy::single_match)]
        #[cfg(not(windows))]
        if !_tabbed {
            match config.window.startup_mode {
                #[cfg(target_os = "macos")]
                StartupMode::SimpleFullscreen => window.set_simple_fullscreen(true),
                StartupMode::Maximized if !is_wayland => window.set_maximized(true),
                _ => (),
            }
        }

        let hint_state = HintState::new(config.hints.alphabet());

        let mut damage_tracker = DamageTracker::new(size_info.screen_lines(), size_info.columns());
        damage_tracker.debug = config.debug.highlight_damage;

        // Disable vsync.
        if let Err(err) = surface.set_swap_interval(&context, SwapInterval::DontWait) {
            info!("Failed to disable vsync: {err}");
        }

        let mut display = Self {
            context: ManuallyDrop::new(context),
            visual_bell: VisualBell::from(&config.bell),
            renderer: ManuallyDrop::new(renderer),
            renderer_preference: config.debug.renderer,
            surface: ManuallyDrop::new(surface),
            colors: List::from(&theme::colors(&theme::saved(), &config.colors)),
            theme: theme::saved(),
            theme_colors: List::from(&theme::colors(&theme::saved(), &config.colors)),
            theme_before: None,
            frame_timer: FrameTimer::new(),
            anim: anim::Animator::new(
                alacritty_terminal::settings::load("animations")
                    .and_then(|name| anim::Speed::parse(&name))
                    .unwrap_or_default(),
            ),
            close_prompt: None,
            bar_slide: None,
            first_tab: 0,
            tab_scroll_px: 0.,
            tab_from: 0,
            menu_frame: None,
            menu_drawn: false,
            pick_path: None,
            pick_list: Default::default(),
            menu_top: None,
            menu_width: None,
            input_card: None,
            input_columns: 80,
            input_scroll: (0., 0.),
            caret_in_view: true,
            menu_floor: 0.,
            menu_ceiling: 0.,
            welcome_shown: false,
            last_took: None,
            focused: true,
            ask_system: true,
            card_path: None,
            spots: Vec::new(),
            hovered_spot: None,
            block_menu: None,
            finding: false,
            out_of_sight: false,
            tab_clicked: None,
            welcome_folders: None,
            epoch: Instant::now(),
            caret_at: None,
            typed_text: String::new(),
            typed_new: Vec::new(),
            ghost_line: String::new(),
            raw_window_handle,
            damage_tracker,
            glyph_cache,
            hint_state,
            size_info,
            whole: size_info,
            pane: None,
            dividers: Vec::new(),
            turned: Default::default(),
            font_size,
            window,
            pending_renderer_update: Default::default(),
            vi_highlighted_hint_age: Default::default(),
            highlighted_hint_age: Default::default(),
            vi_highlighted_hint: Default::default(),
            highlighted_hint: Default::default(),
            hint_mouse_point: Default::default(),
            pending_update: DisplayUpdate { dirty: true, ..Default::default() },
            cursor_hidden: Default::default(),
            meter: Default::default(),
            ime: Default::default(),
            command_input: CommandInput { history: loaded_history(), ..Default::default() },
            shell_at_prompt: true,
            shell_integration_seen: false,
            shell_prompt: false,
            shell_ps: None,
            tab_name: None,
            tabs: vec!["~".into()],
            active_tab: 0,
            tab_request: None,
            settings_shown: false,
            hovered_close: None,
            hovered_block: None,
            copied_block: None,
            tab_states: Vec::new(),
            tab_notes: Vec::new(),
            tab_held: false,
            tab_layout,
            tab_columns,
            resizing_tabs: false,
            settings: None,
            background_name: "none".into(),
            custom_image: None,
            shown_layout: match tab_layout {
                tabs::TabLayout::Hidden => tabs::TabLayout::Top,
                shown => shown,
            },
            background: None,
            background_opacity: alacritty_terminal::settings::load("background_opacity")
                .and_then(|v| v.parse::<f32>().ok())
                .map_or(0.35, |v| v.clamp(0.05, 1.)),
            shell_cwd: None,
            last_exit_code: None,
    selected_block: None,
            press_taken: false,
            shell_menu: None,
            command_blocks: Vec::new(),
            branch_cache: None,
            runtime_cache: None,
            command_footer_lines: input_layout(PromptStyle::preferred(), 0, 1, 1).rows,
            input_margin: 0.,
            input_hidden: false,
            running_since: None,
            command_popup_rows: 0,
            popup_menu: None,
            input_shift: 0.,
            input_centered: alacritty_terminal::settings::load("input_position").as_deref()
                != Some("bottom"),
            input_inset: (0, 0),
            last_alt_screen: false,
            hovered_corner: false,
            prompt_cache: Default::default(),
            last_vi_mode: false,
        };
        // Output stacks upwards from the command input.
        alacritty_terminal::term::blocks::set_bottom_anchor(true);
        let background = std::env::var("NESTTERM_BACKGROUND")
            .ok()
            .or_else(|| alacritty_terminal::settings::load("background"));
        if let Some(name) = background.filter(|name| name != "none" && !name.is_empty()) {
            if display.load_background(&name) {
                display.remember_background(name);
            }
        }
        Ok(display)
    }

    /// Exchange the shell state on screen with a stored one.
    pub fn swap_view(&mut self, view: &mut TabView) {
        use std::mem::swap;
        swap(&mut self.command_input, &mut view.command_input);
        // Styles belong to the window, not to one tab.
        swap(&mut self.command_input.prompt_style, &mut view.command_input.prompt_style);
        swap(&mut self.command_input.block_style, &mut view.command_input.block_style);
        swap(&mut self.shell_at_prompt, &mut view.shell_at_prompt);
        swap(&mut self.shell_integration_seen, &mut view.shell_integration_seen);
        swap(&mut self.shell_prompt, &mut view.shell_prompt);
        swap(&mut self.shell_ps, &mut view.shell_ps);
        swap(&mut self.tab_name, &mut view.tab_name);
        swap(&mut self.running_since, &mut view.running_since);
        swap(&mut self.shell_cwd, &mut view.shell_cwd);
        swap(&mut self.last_exit_code, &mut view.last_exit_code);
        swap(&mut self.command_blocks, &mut view.command_blocks);
        swap(&mut self.branch_cache, &mut view.branch_cache);
    }

    /// Exchange what belongs to one terminal's place on screen.
    pub fn swap_pane(&mut self, pane: &mut PaneState) {
        use std::mem::swap;
        swap(&mut self.size_info, &mut pane.size_info);
        swap(&mut self.pane, &mut pane.part);
        swap(&mut self.input_hidden, &mut pane.input_hidden);
        swap(&mut self.last_alt_screen, &mut pane.last_alt_screen);
        swap(&mut self.last_vi_mode, &mut pane.last_vi_mode);
        swap(&mut self.command_footer_lines, &mut pane.command_footer_lines);
        swap(&mut self.input_margin, &mut pane.input_margin);
        swap(&mut self.input_inset, &mut pane.input_inset);
        swap(&mut self.input_card, &mut pane.input_card);
        swap(&mut self.card_path, &mut pane.card_path);
        swap(&mut self.selected_block, &mut pane.selected_block);
        swap(&mut self.hovered_block, &mut pane.hovered_block);
        swap(&mut self.hovered_spot, &mut pane.hovered_spot);
        swap(&mut self.highlighted_hint, &mut pane.highlighted_hint);
        swap(&mut self.vi_highlighted_hint, &mut pane.vi_highlighted_hint);
        swap(&mut self.block_menu, &mut pane.block_menu);
        swap(&mut self.popup_menu, &mut pane.popup_menu);
        swap(&mut self.spots, &mut pane.spots);
        swap(&mut self.last_took, &mut pane.last_took);
        swap(&mut self.welcome_shown, &mut pane.welcome_shown);
        swap(&mut self.focused, &mut pane.focused);
        swap(&mut self.caret_at, &mut pane.caret_at);
        swap(&mut self.typed_text, &mut pane.typed_text);
        swap(&mut self.typed_new, &mut pane.typed_new);
        swap(&mut self.ghost_line, &mut pane.ghost_line);
        swap(&mut self.prompt_cache, &mut pane.prompt_cache);
    }

    /// The character under the pointer, and the side of it in reading order.
    pub fn cell_under(&self, mouse: &Mouse, display_offset: usize) -> (Point, alacritty_terminal::index::Side) {
        self.in_reading(mouse.point(&self.size_info, display_offset), mouse.cell_side, display_offset)
    }

    /// The same for a cell on screen.
    pub fn in_reading(
        &self,
        mut point: Point,
        side: alacritty_terminal::index::Side,
        display_offset: usize,
    ) -> (Point, alacritty_terminal::index::Side) {
        let line = (point.line.0 + display_offset as i32).max(0) as usize;
        let (column, side) = dress::under(&self.turned, line, point.column, side);
        point.column = column;
        (point, side)
    }

    /// The damage of one terminal says nothing about another.
    pub fn forget_damage(&mut self) {
        let size = self.size_info;
        self.damage_tracker.resize(size.screen_lines(), size.columns());
        self.damage_tracker.next_frame().mark_fully_damaged();
    }

    /// Follow the shell's integration marks.
    pub fn apply_shell_mark(&mut self, mark: &str) {
        if let Some(url) = mark.strip_prefix("7;file://") {
            let path = percent_decode(&alacritty_terminal::term::blocks::mark_folder(url));
            let path = path.split('?').next().unwrap_or_default().to_string();
            if is_remote(&path) {
                // Nothing known about this computer holds there.
                let ci = &mut self.command_input;
                let here = std::mem::take(&mut ci.shell);
                ci.shell_here.get_or_insert(here);
                self.shell_cwd = Some(path.clone());
                ci.cwd = Some(path);
                self.pending_update.dirty = true;
                return;
            }
            if let Some(here) = self.command_input.shell_here.take() {
                self.command_input.shell = here;
            }
            // The shell's aliases and PATH, written when they change.
            let pid = url.split("&sh=").nth(1).and_then(|p| p.parse().ok());
            if let Some(info) = pid.and_then(paths::ShellInfo::take) {
                self.command_input.shell = std::sync::Arc::new(info);
            }
            self.shell_cwd = Some(path.clone());
            sources::visit(&path);
            self.command_input.cwd = Some(path);
        } else if let Some(rest) = mark.strip_prefix("133;") {
            self.shell_integration_seen = true;
            let mut parts = rest.split(';');
            match parts.next() {
                Some("A") | Some("B") => {
                    self.running_since = None;
                    self.shell_prompt = mark.contains(";kind=ext;");
                    self.shell_at_prompt = true;
                },
                Some("P") => {
                    // Only the integration knows the token; output cannot fake it.
                    let token = std::env::var("NESTTERM_TOKEN").unwrap_or_default();
                    let suffix = format!(";nestterm={token}");
                    if let Some(ps) =
                        rest.strip_prefix("P;").and_then(|rest| rest.strip_suffix(&suffix))
                    {
                        self.shell_ps = Some(ps.to_owned());
                    }
                },
                Some("C") => {
                    self.shell_at_prompt = false;
                    self.running_since.get_or_insert_with(std::time::Instant::now);
                },
                Some("D") => {
                    let code = parts.next().and_then(|c| c.parse().ok());
                    self.running_since = None;
                    self.last_exit_code = code;
                    self.shell_at_prompt = true;
                    self.finish_command_block(code);
                },
                _ => {},
            }
        }
        self.pending_update.dirty = true;
    }

    fn redraw_all(&mut self) {
        self.damage_tracker.frame().mark_fully_damaged();
        self.damage_tracker.next_frame().mark_fully_damaged();
        self.pending_update.dirty = true;
    }

    fn draw_text_at(&mut self, text: &str, x: f32, y: f32, color: crate::display::color::Rgb) {
        let mut size = self.size_info;
        size.padding_x = x.floor();
        size.padding_right = 0.;
        size.padding_top = y.floor();
        size.padding_bottom = 0.;
        self.renderer.resize(&size);
        let bg = self.colors[NamedColor::Background];
        self.renderer.draw_string_alpha(
            Point::new(0, Column(0)),
            color,
            bg,
            0.,
            design::cells(text),
            &size,
            &mut self.glyph_cache,
        );
    }

    /// How soon the next frame is due while something turns or counts.
    pub fn next_tick(&self) -> Option<std::time::Duration> {
        let running = |state: &tabs::TabState| *state == tabs::TabState::Running;
        // A full-screen program needs no clock of ours over it.
        let quiet = self.last_alt_screen || !self.command_input.active;
        let turning = self
            .tab_states
            .iter()
            .enumerate()
            .any(|(i, state)| running(state) && !(quiet && i == self.active_tab));
        let every = if self.anim.speed == anim::Speed::Off { 1000 } else { 100 };
        turning.then(|| std::time::Duration::from_millis(every))
    }

    pub fn resize_next_frame(&mut self) {
        let size = self.whole;
        self.pending_update
            .set_dimensions(PhysicalSize::new(size.width() as u32, size.height() as u32));
    }

    /// How solid panels are; they let a background picture through.
    fn panel_alpha(&self) -> f32 {
        if self.background.is_some() {
            0.8
        } else if dock::look().is_some() {
            dock::PANEL
        } else {
            1.
        }
    }

    /// How solid the window's background is.
    pub fn opacity(&self, config: &UiConfig) -> f32 {
        dock::look().map_or_else(|| config.window_opacity(), |look| look.opacity)
    }

    /// Take the dock's colours as they are now.
    pub fn match_dock(&mut self, config: &UiConfig) {
        let id = self.theme.clone();
        self.use_colors(&id, config);
        self.window.set_transparent(self.opacity(config) < 1.);
    }

    #[inline]
    pub fn gl_context(&self) -> &PossiblyCurrentContext {
        &self.context
    }

    pub fn make_not_current(&mut self) {
        if self.context.is_current() {
            self.context.make_not_current_in_place().expect("failed to disable context");
        }
    }

    pub fn make_current(&mut self) {
        let is_current = self.context.is_current();

        // Attempt to make the context current if it's not.
        let context_loss = if is_current {
            self.renderer.was_context_reset()
        } else {
            match self.context.make_current(&self.surface) {
                Err(err) if err.error_kind() == ErrorKind::ContextLost => {
                    info!("Context lost for window {:?}", self.window.id());
                    true
                },
                _ => false,
            }
        };

        if !context_loss {
            return;
        }

        let gl_display = self.context.display();
        let gl_config = self.context.config();
        let raw_window_handle = Some(self.window.raw_window_handle());
        let context = platform::create_gl_context(&gl_display, &gl_config, raw_window_handle)
            .expect("failed to recreate context.");

        // Drop the old context and renderer.
        unsafe {
            ManuallyDrop::drop(&mut self.renderer);
            ManuallyDrop::drop(&mut self.context);
        }

        // Activate new context.
        let context = context.treat_as_possibly_current();
        self.context = ManuallyDrop::new(context);
        self.context.make_current(&self.surface).expect("failed to reativate context after reset.");

        // Recreate renderer.
        let had_background = self.background.take().is_some();
        let renderer = Renderer::new(&self.context, self.renderer_preference)
            .expect("failed to recreate renderer after reset");
        self.renderer = ManuallyDrop::new(renderer);

        // Resize the renderer.
        self.renderer.resize(&self.size_info);

        self.reset_glyph_cache();
        if had_background {
            let name = self.background_name.clone();
            self.load_background(&name);
        }
        self.damage_tracker.frame().mark_fully_damaged();

        debug!("Recovered window {:?} from gpu reset", self.window.id());
    }

    fn swap_buffers(&self) {
        #[allow(clippy::single_match)]
        let res = match (self.surface.deref(), &self.context.deref()) {
            #[cfg(not(any(target_os = "macos", windows)))]
            (Surface::Egl(surface), PossiblyCurrentContext::Egl(context))
                if matches!(self.raw_window_handle, RawWindowHandle::Wayland(_))
                    && !self.damage_tracker.debug =>
            {
                let damage = self.damage_tracker.shape_frame_damage(self.whole.into());
                surface.swap_buffers_with_damage(context, &damage)
            },
            (surface, context) => surface.swap_buffers(context),
        };
        if let Err(err) = res {
            debug!("error calling swap_buffers: {err}");
        }
    }

    /// Update font size and cell dimensions.
    ///
    /// This will return a tuple of the cell width and height.
    fn update_font_size(
        glyph_cache: &mut GlyphCache,
        config: &UiConfig,
        font: &Font,
    ) -> (f32, f32) {
        let _ = glyph_cache.update_font_size(font);

        // Compute new cell sizes.
        compute_cell_size(config, &glyph_cache.font_metrics())
    }

    /// Reset glyph cache.
    fn reset_glyph_cache(&mut self) {
        let cache = &mut self.glyph_cache;
        self.renderer.with_loader(|mut api| {
            cache.reset_glyph_cache(&mut api);
        });
    }

    // XXX: this function must not call to any `OpenGL` related tasks. Renderer updates are
    // performed in [`Self::process_renderer_update`] right before drawing.
    //
    /// Process update events.
    pub fn handle_update<T>(
        &mut self,
        terminal: &mut Term<T>,
        pty_resize_handle: &mut dyn OnResize,
        message_buffer: &MessageBuffer,
        search_state: &mut SearchState,
        config: &UiConfig,
    ) where
        T: EventListener,
    {
        let pending_update = mem::take(&mut self.pending_update);

        let (mut cell_width, mut cell_height) =
            (self.whole.cell_width(), self.whole.cell_height());

        if pending_update.font().is_some() || pending_update.cursor_dirty() {
            let renderer_update = self.pending_renderer_update.get_or_insert(Default::default());
            renderer_update.clear_font_cache = true
        }

        // Update font size and cell dimensions.
        if let Some(font) = pending_update.font() {
            let cell_dimensions = Self::update_font_size(&mut self.glyph_cache, config, font);
            cell_width = cell_dimensions.0;
            cell_height = cell_dimensions.1;

            info!("Cell size: {cell_width} x {cell_height}");

            // Mark entire terminal as damaged since glyph size could change without cell size
            // changes.
            self.damage_tracker.frame().mark_fully_damaged();
        }

        let (mut width, mut height) = (self.whole.width(), self.whole.height());
        if let Some(dimensions) = pending_update.dimensions() {
            width = dimensions.width as f32;
            height = dimensions.height as f32;
        }

        apply_block_spacing(cell_height, self.window.scale_factor as f32);
        let padding = grid_padding(config, self.window.scale_factor as f32);

        let mut whole = SizeInfo::for_window(
            width,
            height,
            cell_width,
            cell_height,
            padding.0,
            padding.1,
            config.window.dynamic_padding,
        );
        reserve_tabs(&mut whole, self.tab_layout, self.tab_columns);
        if whole != self.whole {
            let renderer_update = self.pending_renderer_update.get_or_insert(Default::default());
            renderer_update.resize = true;
        }
        self.whole = whole;

        // Update resize increments.
        if config.window.resize_increments {
            self.window.set_resize_increments(PhysicalSize::new(cell_width, cell_height));
        }

        self.fit_pane(terminal, pty_resize_handle, message_buffer, search_state, config);
    }

    /// Window pixels of a part of the room which panes share.
    pub fn part_area(&self, part: panes::Part) -> tabs::Area {
        let size = &self.whole;
        let (left, top) = (size.sidebar(), size.top());
        let (width, height) = (size.width() - left, size.height() - top);
        let x = (left + part.x * width).round();
        let y = (top + part.y * height).round();
        let right = (left + (part.x + part.width) * width).round();
        let bottom = (top + (part.y + part.height) * height).round();
        tabs::Area { x, y, width: right - x, height: bottom - y }
    }

    /// Give the terminal the size of its pane, less what the input needs.
    pub fn fit_pane<T: EventListener>(
        &mut self,
        terminal: &mut Term<T>,
        pty_resize_handle: &mut dyn OnResize,
        message_buffer: &MessageBuffer,
        search_state: &mut SearchState,
        config: &UiConfig,
    ) {
        let mut new_size = self.whole;
        if let Some(part) = self.pane {
            let area = self.part_area(part);
            let padding = grid_padding(config, self.window.scale_factor as f32);
            new_size = SizeInfo::for_window(
                area.width,
                area.height,
                self.whole.cell_width(),
                self.whole.cell_height(),
                padding.0,
                padding.1,
                config.window.dynamic_padding,
            )
            .placed(area.x, area.y, self.whole.height() - area.y - area.height);
        }

        // Update number of column/lines in the viewport.
        let message_bar_lines = message_buffer.message().map_or(0, |m| m.text(&new_size).len());
        let popup_reserve = 0; // Popup draws over the grid.
        let hidden = self.wants_input_hidden();
        if hidden != mem::replace(&mut self.input_hidden, hidden) {
            self.input_inset = (0, 0);
            self.popup_menu = None;
            self.damage_tracker.frame().mark_fully_damaged();
            self.damage_tracker.next_frame().mark_fully_damaged();
        }
        let docked = self.command_input.active
            && !terminal.mode().contains(TermMode::ALT_SCREEN)
            && !terminal.mode().contains(TermMode::VI);
        let command_visible = docked && !hidden;
        // A running command in the input's place keeps the margin, too.
        self.input_margin = if docked {
            let scale = self.window.scale_factor as f32;
            new_size.reserve_bottom(shape::current().px(shape::Field::InputBottom, scale))
        } else {
            0.
        };
        let search_lines = if command_visible { input_layout(
                self.command_input.prompt_style,
                0,
                self.input_lines(&new_size),
                self.prompt_above(),
            )
            .rows + popup_reserve } else { 0 };
        new_size.reserve_lines(message_bar_lines + search_lines);

        // Resize when terminal when its dimensions have changed.
        if self.size_info.screen_lines() != new_size.screen_lines
            || self.size_info.columns() != new_size.columns()
        {
            // Resize PTY.
            pty_resize_handle.on_resize(new_size.into());

            // Resize terminal.
            terminal.resize(new_size);

            // Resize damage tracking.
            self.damage_tracker.resize(new_size.screen_lines(), new_size.columns());
        }

        // Check if dimensions have changed.
        if new_size != self.size_info {
            // Queue renderer update.
            let renderer_update = self.pending_renderer_update.get_or_insert(Default::default());
            renderer_update.resize = true;

            // Clear focused search match.
            search_state.clear_focused_match();
        }
        self.size_info = new_size;
    }

    // NOTE: Renderer updates are split off, since platforms like Wayland require resize and other
    // OpenGL operations to be performed right before rendering. Otherwise they could lock the
    // back buffer and render with the previous state. This also solves flickering during resizes.
    //
    /// Update the state of the renderer.
    pub fn process_renderer_update(&mut self) {
        let renderer_update = match self.pending_renderer_update.take() {
            Some(renderer_update) => renderer_update,
            _ => return,
        };

        // Resize renderer.
        if renderer_update.resize {
            let width = NonZeroU32::new(self.whole.width() as u32).unwrap();
            let height = NonZeroU32::new(self.whole.height() as u32).unwrap();
            self.surface.resize(&self.context, width, height);
        }

        // Ensure we're modifying the correct OpenGL context.
        self.make_current();

        if renderer_update.clear_font_cache {
            self.reset_glyph_cache();
        }

        self.renderer.resize(&self.size_info);

        info!("Padding: {} x {}", self.size_info.padding_x(), self.size_info.padding_y());
        info!("Width: {}, Height: {}", self.size_info.width(), self.size_info.height());
    }

    /// Update to a new configuration.
    pub fn update_config(&mut self, config: &UiConfig) {
        self.damage_tracker.debug = config.debug.highlight_damage;
        self.visual_bell.update_config(&config.bell);
        self.theme_colors = List::from(&theme::colors(&self.theme, &config.colors));
        self.colors = self.theme_colors;
        self.theme_before = None;
    }

    /// Switch colour theme, keeping it for new windows.
    pub fn set_theme(&mut self, id: &str, config: &UiConfig) {
        self.use_colors(id, config);
        if let Err(err) = alacritty_terminal::settings::save("theme", id) {
            log::warn!("Could not save theme: {err}");
        }
        // Following the system, light and dark each keep their own choice.
        if learn::FOLLOW_SYSTEM.get() {
            let slot = if theme::is_light(id) { "theme_light" } else { "theme_dark" };
            save_setting(slot, id);
        }
    }

    /// Change the colours on screen, blending from the ones before.
    fn use_colors(&mut self, id: &str, config: &UiConfig) {
        let old = (self.colors, self.ui());
        self.theme = id.into();
        self.theme_colors = List::from(&theme::colors(id, &config.colors));
        self.colors = self.theme_colors;
        self.theme_before = Some(old);
        self.anim.start(anim::Motion::Theme);
        self.redraw_all();
    }

    /// Take the theme kept for the system's light or dark mode.
    pub fn follow_system(&mut self, light: bool, config: &UiConfig) {
        if !learn::FOLLOW_SYSTEM.get() || theme::is_light(&self.theme) == light {
            return;
        }
        let (slot, usual) = if light {
            ("theme_light", theme::INITIAL_LIGHT)
        } else {
            ("theme_dark", theme::INITIAL)
        };
        let kept = alacritty_terminal::settings::load(slot)
            .filter(|id| theme::find(id).is_some())
            .unwrap_or_else(|| usual.into());
        self.use_colors(&kept, config);
        save_setting("theme", &kept);
    }

    /// The interface's colours in this frame.
    fn ui(&self) -> theme::UiColors {
        let now = theme::ui_colors(&self.theme);
        let t = self.anim.progress(anim::Motion::Theme);
        match &self.theme_before {
            Some((_, before)) if t < 1. => before.blend(&now, t),
            _ => now,
        }
    }

    /// While the theme changes, every colour is on its way to the new one.
    fn blend_theme(&mut self) {
        let Some((before, _)) = &self.theme_before else { return };
        let t = self.anim.progress(anim::Motion::Theme);
        if t < 1. {
            self.colors = before.blend(&self.theme_colors, t);
        } else {
            self.colors = self.theme_colors;
            self.theme_before = None;
        }
    }

}

impl Drop for Display {
    fn drop(&mut self) {
        // Switch OpenGL context before dropping, otherwise objects (like programs) from other
        // contexts might be deleted when dropping renderer.
        self.make_current();
        unsafe {
            ManuallyDrop::drop(&mut self.renderer);
            ManuallyDrop::drop(&mut self.context);
            ManuallyDrop::drop(&mut self.surface);
        }
    }
}

/// Input method state.
#[derive(Debug, Default)]
pub struct Ime {
    /// Whether the IME is enabled.
    enabled: bool,

    /// Current IME preedit.
    preedit: Option<Preedit>,
}

impl Ime {
    #[inline]
    pub fn set_enabled(&mut self, is_enabled: bool) {
        if is_enabled {
            self.enabled = is_enabled
        } else {
            // Clear state when disabling IME.
            *self = Default::default();
        }
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[inline]
    pub fn set_preedit(&mut self, preedit: Option<Preedit>) {
        self.preedit = preedit;
    }

    #[inline]
    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    /// The preedit text.
    text: String,

    /// Byte offset for cursor start into the preedit text.
    ///
    /// `None` means that the cursor is invisible.
    cursor_byte_offset: Option<(usize, usize)>,

    /// The cursor offset from the end of the start of the preedit in char width.
    cursor_end_offset: Option<(usize, usize)>,
}

impl Preedit {
    pub fn new(text: String, cursor_byte_offset: Option<(usize, usize)>) -> Self {
        let cursor_end_offset = if let Some(byte_offset) = cursor_byte_offset {
            // Convert byte offset into char offset.
            let start_to_end_offset =
                text[byte_offset.0..].chars().fold(0, |acc, ch| acc + ch.width().unwrap_or(1));
            let end_to_end_offset =
                text[byte_offset.1..].chars().fold(0, |acc, ch| acc + ch.width().unwrap_or(1));

            Some((start_to_end_offset, end_to_end_offset))
        } else {
            None
        };

        Self { text, cursor_byte_offset, cursor_end_offset }
    }
}

/// Pending renderer updates.
///
/// All renderer updates are cached to be applied just before rendering, to avoid platform-specific
/// rendering issues.
#[derive(Debug, Default, Copy, Clone)]
pub struct RendererUpdate {
    /// Should resize the window.
    resize: bool,

    /// Clear font caches.
    clear_font_cache: bool,
}

/// The frame timer state.
pub struct FrameTimer {
    /// Base timestamp used to compute sync points.
    base: Instant,

    /// The last timestamp we synced to.
    last_synced_timestamp: Instant,

    /// The refresh rate we've used to compute sync timestamps.
    refresh_interval: Duration,
}

impl FrameTimer {
    pub fn new() -> Self {
        let now = Instant::now();
        Self { base: now, last_synced_timestamp: now, refresh_interval: Duration::ZERO }
    }

    /// Compute the delay that we should use to achieve the target frame
    /// rate.
    pub fn compute_timeout(&mut self, refresh_interval: Duration) -> Duration {
        let now = Instant::now();

        // Handle refresh rate change.
        if self.refresh_interval != refresh_interval {
            self.base = now;
            self.last_synced_timestamp = now;
            self.refresh_interval = refresh_interval;
            return refresh_interval;
        }

        let next_frame = self.last_synced_timestamp + self.refresh_interval;

        if next_frame < now {
            // Redraw immediately if we haven't drawn in over `refresh_interval` microseconds.
            let elapsed_micros = (now - self.base).as_micros() as u64;
            let refresh_micros = self.refresh_interval.as_micros() as u64;
            self.last_synced_timestamp =
                now - Duration::from_micros(elapsed_micros % refresh_micros);
            Duration::ZERO
        } else {
            // Redraw on the next `refresh_interval` clock tick.
            self.last_synced_timestamp = next_frame;
            next_frame - now
        }
    }
}

