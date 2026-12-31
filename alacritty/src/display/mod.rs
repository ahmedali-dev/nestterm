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
use alacritty_terminal::index::{Column, Direction, Line, Point};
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
pub mod settings_panel;
pub mod shape;
pub mod tabs;
pub mod wallpaper;
pub mod popup;
pub mod shells;
mod shell_prompt;
pub mod learn;
pub mod lookup;
pub mod sources;
pub mod system;
pub mod theme;
pub mod warp;
pub mod window;

mod bell;
mod damage;
mod meter;
pub mod options;
pub mod paths;

/// Label for the forward terminal search bar.
const FORWARD_SEARCH_LABEL: &str = "Search down…";

/// Label for the backward terminal search bar.
const BACKWARD_SEARCH_LABEL: &str = "Search up…";

/// Rows the search field takes from the grid.
pub const SEARCH_ROWS: usize = 2;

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

/// Terminal size info.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub struct SizeInfo<T = f32> {
    /// Terminal window width.
    width: T,

    /// Terminal window height.
    height: T,

    /// Width of individual cell.
    cell_width: T,

    /// Height of individual cell.
    cell_height: T,

    /// Offset of the first grid column: the padding plus any tab sidebar.
    padding_x: T,

    /// Padding right of the grid.
    padding_right: T,

    /// Width of the tab sidebar.
    sidebar: T,

    /// Vertical window padding.
    padding_bottom: T,

    /// Number of lines in the viewport.
    /// Height above the grid: the padding plus the tab bar.
    padding_top: T,

    screen_lines: usize,

    /// Number of columns in the viewport.
    columns: usize,
}

impl From<SizeInfo<f32>> for SizeInfo<u32> {
    fn from(size_info: SizeInfo<f32>) -> Self {
        Self {
            width: size_info.width as u32,
            height: size_info.height as u32,
            cell_width: size_info.cell_width as u32,
            cell_height: size_info.cell_height as u32,
            padding_x: size_info.padding_x as u32,
            padding_right: size_info.padding_right as u32,
            sidebar: size_info.sidebar as u32,
            padding_bottom: size_info.padding_bottom as u32,
            padding_top: size_info.padding_top as u32,
            screen_lines: size_info.screen_lines,
            columns: size_info.columns,
        }
    }
}

impl From<SizeInfo<f32>> for WindowSize {
    fn from(size_info: SizeInfo<f32>) -> Self {
        Self {
            num_cols: size_info.columns() as u16,
            num_lines: size_info.screen_lines() as u16,
            cell_width: size_info.cell_width() as u16,
            cell_height: size_info.cell_height() as u16,
        }
    }
}

impl<T: Clone + Copy> SizeInfo<T> {
    #[inline]
    pub fn width(&self) -> T {
        self.width
    }

    #[inline]
    pub fn height(&self) -> T {
        self.height
    }

    #[inline]
    pub fn cell_width(&self) -> T {
        self.cell_width
    }

    #[inline]
    pub fn cell_height(&self) -> T {
        self.cell_height
    }

    #[inline]
    pub fn padding_x(&self) -> T {
        self.padding_x
    }

    #[inline]
    pub fn padding_right(&self) -> T {
        self.padding_right
    }

    #[inline]
    pub fn sidebar(&self) -> T {
        self.sidebar
    }

    /// Offset of the first grid row from the top of the window.
    #[inline]
    pub fn padding_y(&self) -> T {
        self.padding_top
    }

    #[inline]
    pub fn padding_bottom(&self) -> T {
        self.padding_bottom
    }
}

/// The narrowest grid. Below this, line editors break: bash, for one, divides by
/// zero at two columns, and its end closes the window.
const LEAST_COLUMNS: usize = if MIN_COLUMNS > 10 { MIN_COLUMNS } else { 10 };

impl SizeInfo<f32> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        width: f32,
        height: f32,
        cell_width: f32,
        cell_height: f32,
        mut padding_x: f32,
        mut padding_y: f32,
        dynamic_padding: bool,
    ) -> SizeInfo {
        if dynamic_padding {
            padding_x = Self::dynamic_padding(padding_x.floor(), width, cell_width);
            padding_y = Self::dynamic_padding(padding_y.floor(), height, cell_height);
        }

        let lines = (height - 2. * padding_y) / cell_height;
        let screen_lines = cmp::max(lines as usize, MIN_SCREEN_LINES);

        let columns = (width - 2. * padding_x) / cell_width;
        let columns = cmp::max(columns as usize, MIN_COLUMNS);

        SizeInfo {
            width,
            height,
            cell_width,
            cell_height,
            padding_x: padding_x.floor(),
            padding_right: padding_x.floor(),
            sidebar: 0.,
            padding_bottom: padding_y.floor(),
            padding_top: padding_y.floor(),
            screen_lines,
            columns,
        }
    }

    /// The same for a real window, whose shell needs some room at any size.
    #[allow(clippy::too_many_arguments)]
    pub fn for_window(
        width: f32,
        height: f32,
        cell_width: f32,
        cell_height: f32,
        mut padding_x: f32,
        mut padding_y: f32,
        dynamic_padding: bool,
    ) -> SizeInfo {
        // Wide margins give way to the text in a small window.
        padding_x = padding_x.min(((width - 20. * cell_width) / 2.).max(0.));
        padding_y = padding_y.min(((height - 6. * cell_height) / 2.).max(0.));
        let mut size =
            Self::new(width, height, cell_width, cell_height, padding_x, padding_y, dynamic_padding);
        size.columns = cmp::max(size.columns, LEAST_COLUMNS);
        size
    }

    /// Keep room for the tab bar above the grid.
    pub fn reserve_top(&mut self, height: f32) {
        self.padding_top = self.padding_bottom + height;
        let lines = (self.height - self.padding_top - self.padding_bottom) / self.cell_height;
        self.screen_lines = cmp::max(lines as usize, MIN_SCREEN_LINES);
    }

    /// The area of a centred command input: `columns` narrower on both sides
    /// and lifted by `lines`.
    pub fn inset(mut self, columns: usize, lines: usize) -> Self {
        let dx = columns as f32 * self.cell_width;
        let dy = lines as f32 * self.cell_height;
        self.sidebar += dx;
        self.padding_x += dx;
        self.padding_right += dx;
        self.columns = self.columns.saturating_sub(2 * columns);
        self.padding_top -= dy;
        self.padding_bottom += dy;
        self
    }

    /// Keep room for a tab sidebar left of the grid.
    pub fn reserve_left(&mut self, width: f32) {
        self.sidebar = width;
        self.padding_x = self.padding_right + width;
        let columns = (self.width - self.padding_x - self.padding_right) / self.cell_width;
        self.columns = cmp::max(columns as usize, LEAST_COLUMNS);
    }

    #[inline]
    pub fn reserve_lines(&mut self, count: usize) {
        self.screen_lines = cmp::max(self.screen_lines.saturating_sub(count), MIN_SCREEN_LINES);
    }

    /// Rows between the paddings, those of the input included.
    pub fn total_rows(&self) -> usize {
        ((self.height - self.padding_top - self.padding_bottom) / self.cell_height).max(0.) as usize
    }

    /// Check if coordinates are inside the terminal grid.
    ///
    /// The padding, message bar or search are not counted as part of the grid.
    #[inline]
    pub fn contains_point(&self, x: usize, y: usize) -> bool {
        x <= (self.padding_x + self.columns as f32 * self.cell_width) as usize
            && x > self.padding_x as usize
            && y <= (self.padding_top + self.screen_lines as f32 * self.cell_height) as usize
            && y > self.padding_top as usize
    }

    /// Calculate padding to spread it evenly around the terminal content.
    #[inline]
    fn dynamic_padding(padding: f32, dimension: f32, cell_dimension: f32) -> f32 {
        padding + ((dimension - 2. * padding) % cell_dimension) / 2.
    }
}

impl TermDimensions for SizeInfo {
    #[inline]
    fn columns(&self) -> usize {
        self.columns
    }

    #[inline]
    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    #[inline]
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct DisplayUpdate {
    pub dirty: bool,

    dimensions: Option<PhysicalSize<u32>>,
    cursor_dirty: bool,
    font: Option<Font>,
}

impl DisplayUpdate {
    pub fn dimensions(&self) -> Option<PhysicalSize<u32>> {
        self.dimensions
    }

    pub fn font(&self) -> Option<&Font> {
        self.font.as_ref()
    }

    pub fn cursor_dirty(&self) -> bool {
        self.cursor_dirty
    }

    pub fn set_dimensions(&mut self, dimensions: PhysicalSize<u32>) {
        self.dimensions = Some(dimensions);
        self.dirty = true;
    }

    pub fn set_font(&mut self, font: Font) {
        self.font = Some(font);
        self.dirty = true;
    }

    pub fn set_cursor_dirty(&mut self) {
        self.cursor_dirty = true;
        self.dirty = true;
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

/// What a confirmation would close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    /// The tab with this id.
    Tab(u64),
    Window,
}

#[derive(Debug, Clone, Copy)]
pub struct ClosePrompt {
    pub target: CloseTarget,
    /// How many tabs are busy.
    pub running: usize,
}

/// A tab bar on the move: the old one leaving, or the current one arriving.
#[derive(Debug, Clone, Copy)]
struct BarSlide {
    /// Set while the old bar leaves, with the sizes it was laid out for.
    leaving: Option<(tabs::TabLayout, SizeInfo)>,
}

/// Runtime segment from version files only; never runs a tool.
pub fn runtime_segment(cwd: &str) -> Option<String> {
    let dir = std::path::Path::new(cwd);
    for (file, label) in [(".nvmrc", "node"), (".python-version", "python"), ("rust-toolchain.toml", "rust")] {
        if let Ok(v) = std::fs::read_to_string(dir.join(file)) {
            let v = v.trim().trim_start_matches('v');
            if !v.is_empty() { return Some(format!("via {label} {v}")); }
        }
    }
    if dir.join("Cargo.toml").exists() { return Some("via rust".into()); }
    if dir.join("composer.json").exists() { return Some("via php".into()); }
    if dir.join("package.json").exists() { return Some("via node".into()); }
    None
}

/// NestTerm command-type input bar (bottom of window).
#[derive(Debug)]
pub struct CommandInput {
    /// Columns the shell's prompt takes in front of the command, as drawn.
    pub text_col: usize,
    pub active: bool,
    pub text: String,
    pub history: Vec<String>,
    pub hist_idx: Option<usize>,
    pub popup: Vec<(String, &'static str, String)>,
    /// The line the ghost text was last worked out for, and that text or the
    /// search for it which is still running.
    ghost: std::cell::RefCell<Option<(String, Result<Option<String>, lookup::Pending<Option<String>>>)>>,
    /// The line before the caret which the menu's entries are for.
    popup_line: String,
    /// A lookup still running, and what to do with the menu once it is done.
    lookup: Option<(lookup::Pending, Arrival)>,
    /// A command to offer before anything is typed, and whether it corrects
    /// the last one.
    next: Option<(String, bool)>,
    /// Where typing or erasing would carry on, so that undo takes whole words.
    run: Option<(Run, usize)>,
    pub popup_sel: usize,
    pub popup_open: bool,
    /// The menu opened by itself while typing; Enter still runs the command.
    popup_auto: bool,
    /// The user moved inside the menu, so Enter accepts the entry.
    popup_navigated: bool,
    /// Closed with Escape; stays closed until the next word.
    popup_dismissed: bool,
    /// First input line on screen.
    pub view_line: usize,
    pub palette_open: bool,
    pub palette_query: String,
    /// The palette is listing past commands (Ctrl+R).
    pub history_search: bool,
    pub prompt_style: PromptStyle,
    pub block_style: BlockStyle,
    pub cursor: usize,
    pub sel_anchor: Option<usize>,
    pub view_start: usize,
    /// The view was moved with the wheel, away from the caret. It returns once
    /// the caret or the text (its length here) changes.
    pub view_held: Option<(usize, usize)>,
    pub mouse_dragging: bool,
    pub cwd: Option<String>,
    /// Aliases, functions and programs of this tab's shell.
    pub shell: std::sync::Arc<paths::ShellInfo>,
    undo_stack: Vec<(String, usize)>,
    redo_stack: Vec<(String, usize)>,
    draft: Option<String>,
}

/// What to do with a menu whose entries arrive late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    /// Only keep them.
    Quiet,
    /// It was wanted by typing.
    Typed,
    /// It was asked for with Tab.
    Asked,
}

/// Edits which are undone together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Run {
    Typing,
    Erasing,
}

impl Default for CommandInput {
    fn default() -> Self {
        Self {
            active: true,
            text: String::new(),
            history: Vec::new(),
            hist_idx: None,
            popup: Vec::new(),
            ghost: Default::default(),
            popup_line: String::new(),
            lookup: None,
            next: None,
            run: None,
            popup_sel: 0,
            popup_open: false,
            popup_auto: false,
            popup_navigated: false,
            popup_dismissed: false,
            view_line: 0,
            palette_open: false,
            palette_query: String::new(),
            history_search: false,
            prompt_style: PromptStyle::preferred(),
            block_style: BlockStyle::preferred(),
            cursor: 0,
            sel_anchor: None,
            view_start: 0,
            view_held: None,
            mouse_dragging: false,
            text_col: 0,
            cwd: None,
            shell: Default::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            draft: None,
        }
    }
}

impl CommandInput {
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.sel_anchor?;
        if anchor == self.cursor {
            None
        } else {
            Some((anchor.min(self.cursor), anchor.max(self.cursor)))
        }
    }
    pub fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection_range() else { return false };
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..a].iter().chain(&chars[b..]).collect();
        self.cursor = a;
        self.sel_anchor = None;
        true
    }
    fn snapshot(&mut self) {
        self.undo_stack.push((self.text.clone(), self.cursor));
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.run = None;
    }

    /// Like [`Self::snapshot`], unless this edit carries on the last one.
    fn snapshot_run(&mut self, run: Run) {
        if self.run != Some((run, self.cursor)) || self.selection_range().is_some() {
            self.snapshot();
        }
    }

    pub fn undo(&mut self) {
        self.run = None;
        if let Some((text, cursor)) = self.undo_stack.pop() {
            self.redo_stack.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.cursor = cursor.min(self.text.chars().count());
            self.sel_anchor = None;
            self.refresh_popup();
        }
    }

    pub fn redo(&mut self) {
        self.run = None;
        if let Some((text, cursor)) = self.redo_stack.pop() {
            self.undo_stack.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.cursor = cursor.min(self.text.chars().count());
            self.sel_anchor = None;
            self.refresh_popup();
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection_range()?;
        Some(self.text.chars().skip(a).take(b - a).collect())
    }

    pub fn insert_text(&mut self, text: &str) {
        // Line breaks are kept; other control characters never reach the shell.
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let text: String = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
        let typed = text.chars().count() == 1 && text != "\n";
        if text.chars().any(char::is_whitespace) {
            self.popup_dismissed = false;
        }
        let text = text.as_str();
        // Each word is one step to undo, the space in front of it included.
        if typed && !text.starts_with(char::is_whitespace) {
            self.snapshot_run(Run::Typing);
        } else {
            self.snapshot();
        }
        self.delete_selection();
        // An empty selection must not swallow the next character.
        self.sel_anchor = None;
        let byte =
            self.text.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(self.text.len());
        self.text.insert_str(byte, text);
        self.cursor += text.chars().count();
        self.hist_idx = None;
        if typed {
            self.run = Some((Run::Typing, self.cursor));
            self.look_up(Arrival::Typed);
        } else {
            self.refresh_popup();
            if self.popup_auto {
                self.popup_open = false;
            }
        }
    }

    /// Pasted text. The line break copied along at its end is left out.
    pub fn paste(&mut self, text: &str) {
        if self.palette_open {
            let line = text.lines().next().unwrap_or_default();
            self.palette_query.extend(line.chars().filter(|c| !c.is_control()));
            self.refresh_palette();
            return;
        }
        self.insert_text(text.trim_end_matches(['\n', '\r']));
    }

    /// Text from the keyboard: brackets and quotes are closed as they open.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            return self.insert_text(text);
        };
        let before = self.cursor.checked_sub(1).and_then(|i| self.text.chars().nth(i));
        let after = self.text.chars().nth(self.cursor);
        if self.selection_range().is_none() {
            // Typing the closer which is already there steps over it.
            if after == Some(typed) && matches!(typed, ')' | ']' | '}' | '"' | '\'' | '`') {
                self.cursor += 1;
                self.sel_anchor = None;
                self.refresh_popup();
                return;
            }
        }
        let Some(closer) = closer(typed) else {
            self.insert_text(text);
            if typed == ' ' {
                self.expand_abbreviation();
            }
            return;
        };
        let quote = typed == closer;
        let room = after.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}'));
        // An apostrophe inside a word, or a quote which ends a string, stays single.
        let odd = quote && self.text.chars().filter(|&c| c == typed).count() % 2 == 1;
        let in_word = quote && before.is_some_and(|c| c.is_alphanumeric() || c == '\\');
        if self.selection_range().is_some() || !room || odd || in_word || before == Some('\\') {
            return self.insert_text(text);
        }
        self.insert_text(&format!("{typed}{closer}"));
        self.cursor -= 1;
        self.refresh_popup();
    }

    pub fn backspace(&mut self) {
        self.snapshot_run(Run::Erasing);
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        // Deleting an opening bracket or quote takes its empty partner along.
        let before = self.cursor.checked_sub(1).and_then(|i| self.text.chars().nth(i));
        if let Some(end) = before.and_then(closer) {
            let after = self.text.char_indices().nth(self.cursor);
            if let Some((byte, _)) = after.filter(|&(_, c)| c == end) {
                self.text.remove(byte);
            }
        }
        if self.cursor > 0 {
            let byte = self.text.char_indices().nth(self.cursor - 1).map(|(i, _)| i).unwrap_or(0);
            self.text.remove(byte);
            self.cursor -= 1;
        }
        self.run = Some((Run::Erasing, self.cursor));
        let auto = self.popup_auto && self.popup_open;
        self.look_up(if auto { Arrival::Typed } else { Arrival::Quiet });
    }

    pub fn delete_forward(&mut self) {
        self.snapshot();
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        if self.cursor < self.text.chars().count() {
            let byte = self.text.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(0);
            self.text.remove(byte);
        }
        self.refresh_popup();
    }

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.snapshot();
        }
        self.text.clear();
        self.cursor = 0;
        self.sel_anchor = None;
        self.view_start = 0;
        self.hist_idx = None;
        self.draft = None;
        self.popup_open = false;
        self.refresh_popup();
    }

    fn word_bounds(&self, from: usize, forward: bool) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = from.min(chars.len());
        if forward {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
        } else {
            while i > 0 && chars[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !chars[i - 1].is_whitespace() {
                i -= 1;
            }
        }
        i
    }

    pub fn move_word(&mut self, forward: bool, select: bool) {
        if select && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.cursor);
        }
        if !select {
            self.sel_anchor = None;
        }
        self.cursor = self.word_bounds(self.cursor, forward);
    }

    pub fn delete_word(&mut self, forward: bool) {
        self.delete_to(self.word_bounds(self.cursor, forward));
    }

    /// Delete up to the next break inside a word, such as one folder of a path.
    pub fn delete_part(&mut self, forward: bool) {
        let chars: Vec<char> = self.text.chars().collect();
        let plain = |i: usize| chars[i].is_alphanumeric() || chars[i] == '_';
        let mut i = self.cursor.min(chars.len());
        if forward {
            while i < chars.len() && !plain(i) {
                i += 1;
            }
            while i < chars.len() && plain(i) {
                i += 1;
            }
        } else {
            while i > 0 && !plain(i - 1) {
                i -= 1;
            }
            while i > 0 && plain(i - 1) {
                i -= 1;
            }
        }
        self.delete_to(i);
    }

    fn delete_to(&mut self, target: usize) {
        self.snapshot();
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        let (a, b) = (self.cursor.min(target), self.cursor.max(target));
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..a].iter().chain(&chars[b..]).collect();
        self.cursor = a;
        self.refresh_popup();
    }

    /// Show the menu for the word being typed, if it has anything to offer.
    fn auto_popup(&mut self) {
        if !learn::AUTO_MENU.get() || self.palette_open || self.popup_dismissed || (self.popup_open && !self.popup_auto) {
            return;
        }
        let line = self.line_before_cursor();
        let paths::Word { text: word, command: first, .. } = paths::last_word(&line);
        // A lone first letter would list every program on the system.
        // Branches, scripts and artisan commands are short lists worth showing at once.
        let project_list = word.is_empty()
            && (self.popup.first().is_some_and(|p| matches!(p.1, "branch" | "script"))
                || line.trim_end().ends_with("artisan")
                || wants_folder(&line));
        let enough = if first { word.len() >= 2 } else { !word.is_empty() || project_list };
        let only_itself = self.popup.len() == 1 && self.popup[0].0 == word;
        self.popup_open = enough && !self.popup.is_empty() && !only_itself;
        self.popup_auto = self.popup_open;
        self.popup_navigated = false;
    }

    /// Open the menu on request (Tab).
    pub fn open_popup(&mut self) {
        self.popup_open = true;
        self.popup_auto = false;
        self.popup_dismissed = false;
    }

    pub fn close_popup(&mut self) {
        self.popup_dismissed = self.popup_open && self.popup_auto;
        self.popup_open = false;
        self.palette_open = false;
        self.history_search = false;
    }

    /// Whether Enter takes the highlighted entry instead of running the line.
    pub fn enter_accepts(&self) -> bool {
        self.popup_open && !self.popup.is_empty() && (!self.popup_auto || self.popup_navigated)
    }

    /// Tab takes the highlighted entry of an open menu, as its strip says.
    pub fn tab_accepts(&self) -> bool {
        self.popup_open && !self.popup.is_empty()
    }

    /// The menu came up by itself and was not touched, so Up means history.
    pub fn popup_idle(&self) -> bool {
        self.popup_auto && !self.popup_navigated
    }

    pub fn popup_step(&mut self, forward: bool) {
        let n = self.popup.len().max(1);
        self.popup_sel = (self.popup_sel + if forward { 1 } else { n - 1 }) % n;
        self.popup_navigated = true;
    }

    pub fn line_count(&self) -> usize {
        self.text.matches('\n').count() + 1
    }

    /// `(line, column)` of a character index.
    pub fn line_col(&self, index: usize) -> (usize, usize) {
        self.text.chars().take(index).fold((0, 0), |(line, col), c| {
            if c == '\n' {
                (line + 1, 0)
            } else {
                (line, col + 1)
            }
        })
    }

    /// Character index nearest to a line and column.
    pub fn index_at(&self, line: usize, column: usize) -> usize {
        let mut start = 0;
        let last = self.line_count() - 1;
        for (i, text) in self.text.split('\n').enumerate() {
            let len = text.chars().count();
            if i == line.min(last) {
                return start + column.min(len);
            }
            start += len + 1;
        }
        start
    }

    /// Character index at a line and a column on screen, where wide letters
    /// take two columns.
    pub fn index_at_cell(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        let text = self.text.split('\n').nth(line).unwrap_or_default();
        self.index_at(line, design::chars_before(text, column))
    }

    pub fn line_start(&self) -> usize {
        self.index_at(self.line_col(self.cursor).0, 0)
    }

    pub fn line_end(&self) -> usize {
        self.index_at(self.line_col(self.cursor).0, usize::MAX)
    }

    fn line_before_cursor(&self) -> String {
        let start = self.line_start();
        self.text.chars().skip(start).take(self.cursor - start).collect()
    }

    /// Move between input lines; `false` at the first or last one.
    pub fn move_line(&mut self, up: bool, select: bool) -> bool {
        let (line, col) = self.line_col(self.cursor);
        if (up && line == 0) || (!up && line + 1 >= self.line_count()) {
            return false;
        }
        if !select {
            self.sel_anchor = None;
        } else if self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.cursor);
        }
        self.cursor = self.index_at(if up { line - 1 } else { line + 1 }, col);
        true
    }

    pub fn delete_to_line_end(&mut self) {
        self.snapshot();
        let end = self.line_end();
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..self.cursor].iter().chain(&chars[end..]).collect();
        self.sel_anchor = None;
        self.refresh_popup();
    }

    /// Step through past commands which start with what was typed.
    pub fn history_move(&mut self, older: bool) {
        let typed = match self.hist_idx {
            Some(_) => self.draft.clone().unwrap_or_default(),
            None => self.text.clone(),
        };
        let same_start = |c: &String| c.starts_with(&typed) && *c != typed;
        // With nothing alike, all of the history is better than none.
        let any = self.history.iter().any(same_start);
        let fits = |i: &usize| {
            let command = &self.history[*i];
            *command != self.text && (!any || same_start(command))
        };
        let found = match (older, self.hist_idx) {
            (true, at) => (0..at.unwrap_or(self.history.len())).rev().find(fits),
            (false, Some(at)) => (at + 1..self.history.len()).find(fits),
            (false, None) => return,
        };
        match found {
            Some(index) => {
                if self.hist_idx.is_none() {
                    self.draft = Some(typed);
                }
                self.hist_idx = Some(index);
                self.text = self.history[index].clone();
            },
            // Nothing older: stay on the oldest.
            None if older => return,
            None => {
                self.hist_idx = None;
                self.text = self.draft.take().unwrap_or_default();
            },
        }
        self.cursor = self.text.chars().count();
        self.sel_anchor = None;
        self.run = None;
        self.popup_open = false;
        self.refresh_popup();
    }

    /// The grey text after the caret, which Right takes.
    pub fn suggestion(&self) -> Option<String> {
        if self.text.is_empty() {
            let idle = !self.palette_open && !self.popup_open && learn::GHOST.get();
            return self.next.as_ref().filter(|_| idle).map(|(command, _)| command.clone());
        }
        if self.cursor != self.text.chars().count()
            || self.selection_range().is_some()
        {
            return None;
        }
        // An entry picked in the menu shows where it would go.
        if self.popup_open && !self.palette_open && !self.popup_idle() {
            return self.entry_ghost(self.popup.get(self.popup_sel)?);
        }
        if !learn::GHOST.get() {
            return None;
        }
        // The correction of a slip, or what usually comes next, is the best guess.
        if let Some((command, _)) = &self.next {
            if let Some(rest) = command.strip_prefix(&self.text).filter(|rest| !rest.is_empty()) {
                return Some(rest.to_string());
            }
        }
        // This runs for every frame, so search only when the line has changed.
        let mut cache = self.ghost.borrow_mut();
        if cache.as_ref().is_none_or(|(line, _)| *line != self.text) {
            // It checks files and folders, which may be slow to reach.
            let (cwd, shell, typed) = (self.cwd.clone(), self.shell.clone(), self.text.clone());
            let history = self.history.clone();
            let past = lookup::away(move || {
                let cwd = cwd.as_deref();
                let here = cwd.map(history::here).unwrap_or_default();
                let known = |name: &str| known_command(name, &shell);
                history_suggestion(&history, &here, &typed, cwd, &known)
            });
            *cache = Some((self.text.clone(), past));
        }
        if let Some((_, past)) = cache.as_mut() {
            if let Some(found) = past.as_ref().err().and_then(|pending| pending.poll()) {
                *past = Ok(found);
            }
        }
        if let Some((_, Ok(Some(past)))) = cache.as_ref() {
            return Some(past.clone());
        }
        // Else the menu's own entries, best first.
        let word = paths::last_word(&self.popup_line);
        if self.palette_open || word.text.chars().count() < 2 {
            return None;
        }
        self.popup.iter().find_map(|entry| self.entry_ghost(entry))
    }

    /// Work out what to offer now that a command has ended.
    fn plan_next(&mut self, command: &str, code: Option<i32>) {
        let cwd = self.cwd.as_deref();
        self.next = match code {
            Some(0) | None => history::usual_next(&self.history).map(|next| (next, false)),
            // Stopped with Ctrl+C, which is no slip.
            Some(design::STOPPED) => None,
            Some(code) => correction(command, code, &self.history, cwd, &self.shell)
                .map(|fixed| (fixed, true)),
        };
        self.ghost.take();
    }

    /// A few words behind the command offered in an empty input.
    fn next_hint(&self) -> &'static str {
        match &self.next {
            Some((_, true)) => "  did you mean this?  → takes it",
            Some((_, false)) => "  → takes it",
            None => "",
        }
    }

    /// What accepting a menu entry would add after the caret.
    fn entry_ghost(&self, (candidate, kind, _): &paths::Entry) -> Option<String> {
        let line = self.line_before_cursor();
        let word = paths::last_word(&line);
        let full = paths::insertion(candidate, kind, word.quote);
        full.strip_prefix(&line[word.start..]).filter(|rest| !rest.is_empty()).map(str::to_string)
    }

    /// Put another command in the input; undo brings the old one back.
    pub fn replace(&mut self, command: &str) {
        self.clear();
        self.insert_text(command);
        self.popup_open = false;
    }

    /// Begin a command and list what can follow it.
    pub fn start_with(&mut self, command: &str) {
        self.replace(command);
        self.popup_dismissed = false;
        self.insert_text(" ");
        if !self.popup.is_empty() {
            self.open_popup();
        }
    }

    /// Take the next word of the grey suggestion.
    pub fn accept_word(&mut self) -> bool {
        let Some(ghost) = self.suggestion() else { return false };
        let start = ghost.len() - ghost.trim_start().len();
        let end = ghost[start..]
            .find([' ', '/'])
            .map_or(ghost.len(), |i| start + i + 1);
        self.insert_text(&ghost[..end]);
        true
    }

    /// Ctrl+A: everything typed, so that typing replaces it.
    pub fn select_all(&mut self) {
        self.cursor = self.text.chars().count();
        self.sel_anchor = (self.cursor > 0).then_some(0);
        self.popup_open = false;
    }

    /// Replace a fish abbreviation which was just followed by a space.
    fn expand_abbreviation(&mut self) {
        let line = self.line_before_cursor();
        let Some(typed) = line.strip_suffix(' ') else { return };
        let word = paths::last_word(typed);
        if !word.command || word.quote.is_some() {
            return;
        }
        let Some((_, value)) = self.shell.abbreviations.iter().find(|(n, _)| *n == word.text)
        else {
            return;
        };
        let value = value.clone();
        // Undo brings the short form back.
        self.snapshot();
        let start = self.cursor - word.text.chars().count() - 1;
        let chars: Vec<char> = self.text.chars().collect();
        let head: String = chars[..start].iter().chain(value.chars().collect::<Vec<_>>().iter()).collect();
        let tail: String = chars[self.cursor - 1..].iter().collect();
        self.cursor = head.chars().count() + 1;
        self.text = head + &tail;
        self.popup_open = false;
        self.refresh_popup();
    }

    pub fn refresh_popup(&mut self) {
        self.look_up(Arrival::Quiet);
    }

    /// Find what can complete the word at the caret.
    fn look_up(&mut self, arrival: Arrival) {
        if self.palette_open {
            self.refresh_palette();
            return;
        }
        let line = self.line_before_cursor();
        self.ghost.take();
        self.lookup = None;
        self.popup_sel = 0;
        self.popup_navigated = false;
        let before = std::mem::replace(&mut self.popup_line, line.clone());
        // With nothing typed there is nothing to complete.
        if line.trim().is_empty() {
            self.popup.clear();
            self.settle(arrival);
            return;
        }
        let word = paths::last_word(&line);
        let history: Vec<String> = if word.command {
            // Only the names of programs matter for the first word.
            let first = |command: &String| command.split_whitespace().next().map(str::to_string);
            self.history.iter().filter_map(first).collect()
        } else {
            let before = line[..word.start].rsplit(['|', '&', ';']).next().unwrap_or_default();
            let programs: Vec<&str> = before.split_whitespace().collect();
            let same = |command: &&String| {
                command.split_whitespace().next().is_some_and(|name| programs.contains(&name))
            };
            self.history.iter().filter(same).cloned().collect()
        };
        match lookup::start(line, history, self.cwd.clone(), self.shell.clone()) {
            Ok(found) => {
                self.popup = found;
                self.settle(arrival);
            },
            Err(pending) => {
                // Until then, those of the old entries which still fit.
                let old = paths::last_word(&before);
                let depth = |text: &str| text.matches('/').count();
                let same = old.start == word.start
                    && !old.text.is_empty()
                    && depth(&old.text) == depth(&word.text);
                if same && !word.text.is_empty() {
                    self.popup.retain(|e| complete::score(&e.0, &word.text).is_some());
                } else {
                    self.popup.clear();
                }
                self.popup_open &= !self.popup.is_empty();
                self.lookup = Some((pending, arrival));
            },
        }
    }

    /// Show, or not, the menu whose entries are now known.
    fn settle(&mut self, arrival: Arrival) {
        match arrival {
            Arrival::Quiet => (),
            Arrival::Typed => self.auto_popup(),
            Arrival::Asked if self.popup.is_empty() => self.popup_open = false,
            Arrival::Asked => {
                self.open_popup();
                if self.popup.len() == 1 {
                    self.accept_popup();
                }
            },
        }
    }

    /// Take entries which arrived late; `true` when there is something new.
    pub fn poll_lookup(&mut self) -> bool {
        let Some((pending, arrival)) = &self.lookup else { return false };
        let arrival = *arrival;
        let Some(found) = pending.poll() else { return false };
        self.lookup = None;
        if self.palette_open || self.popup_line != self.line_before_cursor() {
            return false;
        }
        self.popup = found;
        self.settle(arrival);
        true
    }

    /// Tab without an open menu.
    pub fn ask_popup(&mut self) {
        self.look_up(Arrival::Asked);
    }

    /// The caret moved on its own, so the entries belong to another word.
    pub fn follow_caret(&mut self) {
        if !self.palette_open && self.popup_line != self.line_before_cursor() {
            self.popup_open = false;
            self.refresh_popup();
        }
    }

    /// List past commands, filtered by what was typed so far.
    pub fn open_history_search(&mut self) {
        self.history_search = true;
        self.palette_open = true;
        self.popup_open = true;
        self.popup_auto = false;
        self.palette_query = self.text.clone();
        self.refresh_palette();
    }

    pub fn refresh_palette(&mut self) {
        self.popup = if self.history_search {
            history::search(&self.history, &self.palette_query)
                .into_iter()
                .map(|command| (command.clone(), "hist", String::new()))
                .collect()
        } else {
            find_actions(palette_actions(), &self.palette_query)
        };
        // The list never vanishes, or typing would seem to go nowhere.
        if self.popup.is_empty() {
            let what = if self.history_search { "command" } else { "action" };
            self.popup.push((format!("No matching {what}"), "none", String::new()));
        }
        self.popup_open = true;
        self.popup_sel = 0;
    }

    pub fn accept_popup(&mut self) {
        if let Some((cand, kind, _)) = self.popup.get(self.popup_sel).cloned() {
            self.snapshot();
            let cursor_byte = self
                .text
                .char_indices()
                .nth(self.cursor)
                .map(|(i, _)| i)
                .unwrap_or(self.text.len());
            let word = paths::last_word(&self.text[..cursor_byte]);
            // In the middle of a word, the entry replaces the rest of it too.
            let rest = &self.text[cursor_byte..];
            let rest = if word.text.is_empty() { rest } else { &rest[paths::word_end(rest)..] };
            let suffix = rest.to_string();
            self.text.truncate(word.start);
            let insertion = paths::insertion(&cand, kind, word.quote);
            // The completion brought its own closing quote, so drop the paired one.
            let suffix = match word.quote {
                Some(quote) if insertion.ends_with(quote) => {
                    suffix.strip_prefix(quote).map(str::to_string).unwrap_or(suffix)
                },
                _ => suffix,
            };
            self.text.push_str(&insertion);
            // Another word follows, but not in front of a closing bracket.
            if !cand.ends_with('/') && !suffix.starts_with([' ', '\t', '\n', ')', '}', ']', ';']) {
                self.text.push(' ');
            }
            self.cursor = self.text.chars().count();
            self.text.push_str(&suffix);
            self.sel_anchor = None;
        }
        self.popup_open = false;
        // Carry on into the folder which was just completed.
        self.popup_dismissed = false;
        let folder = self.line_before_cursor().ends_with('/');
        self.look_up(if folder { Arrival::Typed } else { Arrival::Quiet });
        if folder && !self.popup.is_empty() {
            self.popup_open = true;
            self.popup_auto = true;
        }
    }
}

/// Subcommands of the most used programs.
fn subcommands(program: &str) -> &'static [&'static str] {
    match program {
        "git" => &[
            "status", "add", "commit", "push", "pull", "checkout", "switch", "branch", "log",
            "diff", "clone", "merge", "rebase", "stash", "fetch", "remote", "restore", "reset",
            "show", "tag", "init", "revert", "cherry-pick", "blame",
        ],
        "cargo" => &[
            "build", "run", "test", "check", "clippy", "fmt", "add", "update", "clean", "new",
            "init", "doc", "install", "remove", "tree",
        ],
        "docker" => &[
            "ps", "images", "build", "run", "exec", "logs", "stop", "rm", "compose", "pull",
            "push", "start", "restart", "inspect", "volume", "network",
        ],
        "brew" => &["install", "uninstall", "update", "upgrade", "list", "search", "info"],
        "npm" => &["install", "run", "start", "test", "init", "update"],
        _ => &[],
    }
}

/// Commands of the shell itself, which are in no folder.
const BUILTINS: [&str; 57] = [
    "alias", "bg", "bind", "break", "builtin", "case", "cd", "command", "continue", "declare",
    "dirs", "disown", "do", "done", "echo", "eval", "exec", "exit", "export", "fc", "fg", "for",
    "function", "getopts", "hash", "help", "history", "if", "jobs", "kill", "let", "local",
    "logout", "popd", "printf", "pushd", "pwd", "read", "readonly", "return", "select", "set",
    "shift", "shopt", "source", "test", "time", "times", "trap", "type", "ulimit", "umask",
    "unalias", "unset", "until", "wait", "while",
];

/// Whether the shell would find something to run under this name.
fn known_command(name: &str, shell: &paths::ShellInfo) -> bool {
    // Paths, assignments, brackets and the like cannot be looked up by name.
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
    if name.contains('/') || !name.chars().all(plain) || BUILTINS.contains(&name) {
        return true;
    }
    let programs = if shell.commands.is_empty() { path_commands() } else { &shell.commands };
    programs.iter().any(|program| program == name)
        || shell.functions.iter().any(|function| function == name)
        || shell.aliases.iter().any(|(alias, _)| alias == name)
        || shell.abbreviations.iter().any(|(short, _)| short == name)
}

/// Words given to the same command before, in the order they were typed.
fn used_words(history: &[String], line: &[String]) -> Vec<String> {
    let Some(program) = line.first() else { return Vec::new() };
    // After `git checkout`, what was given to `git add` is of no interest.
    let sub = line.get(1).filter(|word| !word.starts_with('-'));
    let mut found = Vec::new();
    // Quoted text would fall into words which mean nothing alone.
    for command in history.iter().filter(|command| !command.contains(['"', '\'', '\\', '\n'])) {
        let mut words = command.split_whitespace();
        if words.next() != Some(program) || sub.is_some_and(|sub| words.next() != Some(sub)) {
            continue;
        }
        found.extend(words.take_while(|word| !["|", "&&", "||", ";", ">"].contains(word)));
    }
    found.into_iter().map(str::to_string).collect()
}

/// Whether a word from an earlier command makes sense by itself. Files are
/// listed from the folder, where it is known that they exist.
fn worth_offering(name: &str, line: &[&str]) -> bool {
    let remote = matches!(
        line.first(),
        Some(&("ssh" | "scp" | "ping" | "curl" | "wget" | "dig" | "rsync" | "mosh"))
    );
    let folders = matches!(line.first(), Some(&("cd" | "pushd" | "rmdir" | "z")));
    // These take files, which are listed when they exist.
    let files = [
        "cat", "less", "more", "head", "tail", "bat", "ls", "rm", "cp", "mv", "touch", "mkdir",
        "vim", "vi", "nvim", "nano", "code", "open", "xdg-open", "chmod", "chown", "grep", "wc",
        "stat", "file", "source", "sort", "diff", "tar", "unzip", "zip",
    ];
    !folders
        && !line.first().is_some_and(|program| files.contains(program))
        && name.chars().count() > 1
        && !line.contains(&name)
        && !name.starts_with(['-', '~', '$', '.', '/'])
        && !name.contains([';', '&', '|', '<', '>', '*', '(', ')', '`', '$'])
        && !name.chars().all(|c| c.is_ascii_digit())
        && (remote || !name.contains(['.', '/']))
}

/// What was probably meant by a command which failed for a slip of the finger.
fn correction(
    command: &str,
    code: i32,
    history: &[String],
    cwd: Option<&str>,
    shell: &paths::ShellInfo,
) -> Option<String> {
    if command.contains(['|', '&', ';', '\n', '"', '\'']) {
        return None;
    }
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let used = complete::by_use(history.iter().filter_map(|h| h.split_whitespace().next()));
    // The one used most; else swapped letters, the commonest slip.
    let best = |names: &mut dyn Iterator<Item = &str>, typed: &str| -> Option<String> {
        let letters = |word: &str| {
            let mut letters: Vec<char> = word.chars().collect();
            letters.sort_unstable();
            letters
        };
        names
            .filter(|name| complete::one_slip(name, typed))
            .min_by_key(|name| {
                let place = used.iter().position(|word| word == name).unwrap_or(usize::MAX);
                (place, letters(name) != letters(typed), name.len())
            })
            .map(str::to_string)
    };
    if code == 127 {
        if known_command(program, shell) {
            return None;
        }
        let programs = if shell.commands.is_empty() { path_commands() } else { &shell.commands };
        let mut names = programs
            .iter()
            .chain(&shell.functions)
            .chain(shell.aliases.iter().map(|(name, _)| name))
            .map(String::as_str)
            .chain(BUILTINS);
        let fixed = best(&mut names, program)?;
        return Some(command.replacen(program, &fixed, 1));
    }
    let word = words.next().filter(|_| code != 0)?;
    if program == "cd" && words.next().is_none() && !word.contains(['/', '~', '$', '\\']) {
        let names: Vec<String> = std::fs::read_dir(cwd?)
            .ok()?
            .flatten()
            .take(2000)
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let fixed = best(&mut names.iter().map(String::as_str), word)?;
        return Some(format!("cd {}", paths::escape(&fixed, None)));
    }
    let subs = subcommands(program);
    if subs.is_empty() || subs.contains(&word) {
        return None;
    }
    let fixed = best(&mut subs.iter().copied(), word)?;
    let (head, rest) = command.split_at(command.find(program)? + program.len());
    Some(head.to_string() + &rest.replacen(word, &fixed, 1))
}

/// Whether only a folder can come next, right after `cd `.
fn wants_folder(line: &str) -> bool {
    let segment = line.rsplit(['|', '&', ';']).next().unwrap_or_default().trim_start();
    segment.ends_with(' ') && matches!(segment.trim_end(), "cd" | "pushd" | "rmdir")
}

/// Actions matching what was typed, best first. Loose matches are only shown
/// when nothing matches well.
fn find_actions(all: Vec<paths::Entry>, query: &str) -> Vec<paths::Entry> {
    let query = query.trim();
    if query.is_empty() {
        return all;
    }
    let mut found: Vec<(u8, paths::Entry)> = all
        .into_iter()
        .filter_map(|entry| {
            let title = complete::fuzzy(&entry.0, query);
            let about = complete::fuzzy(&entry.2, query).filter(|&s| s < complete::LOOSE);
            Some((title.into_iter().chain(about.map(|s| s + 3)).min()?, entry))
        })
        .collect();
    let best = found.iter().map(|(score, _)| *score).min().unwrap_or_default();
    found.retain(|(score, _)| *score < complete::LOOSE || best >= complete::LOOSE);
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, entry)| entry).collect()
}

fn closer(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(open),
        _ => None,
    }
}

/// One layout for resize, drawing and mouse clicks.
/// Popup rows draw over the grid; they never resize the PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputLayout {
    pub rows: usize,
    pub chip_row: usize,
    pub input_row: usize,
    pub popup_rows: usize,
}

/// Input lines shown at once; longer commands scroll.
/// A command running this long takes over the input's place. Quicker ones
/// leave the window still.
pub const HIDE_INPUT_AFTER: std::time::Duration = std::time::Duration::from_millis(120);

pub const MAX_INPUT_LINES: usize = 12;

/// Lines of the shell's own prompt shown over the command.
const MAX_PROMPT_LINES: usize = 5;

/// Lines of a command shown at once: never more than half of the window, nor
/// than what is left beside the input's own edges.
pub fn lines_shown(total_rows: usize, style: PromptStyle, above: usize, lines: usize) -> usize {
    let edges = input_layout(style, 0, 1, above).rows - 1;
    let room = total_rows.saturating_sub(edges + MIN_SCREEN_LINES);
    lines.clamp(1, room.min(total_rows / 2).clamp(1, MAX_INPUT_LINES))
}

/// `above` is how many lines the prompt has over the command.
pub fn input_layout(
    style: PromptStyle,
    popup_visible: usize,
    lines: usize,
    above: usize,
) -> InputLayout {
    let warp = style == PromptStyle::Warp;
    let shape = shape::current();
    let padding = shape.get(shape::Field::InputPadding) as usize;
    let lines = lines.clamp(1, MAX_INPUT_LINES);
    // A wide outer margin needs rows of its own.
    let margin = shape.get(shape::Field::Margin).saturating_sub(8).div_ceil(18) as usize;
    InputLayout {
        // Warp: the text, and one row for the card's edges.
        // Others: margin, context lines, field padding, text, field padding.
        rows: if warp { above + lines + 1 } else { 3 + above.max(1) + lines }
            + 2 * padding
            + margin,
        chip_row: if warp { 0 } else { 1 + padding },
        input_row: if warp { above } else { 2 + above.max(1) + padding },
        // The entries and the line above them.
        popup_rows: if popup_visible > 0 { popup_visible + 1 } else { 0 },
    }
}

fn running_command(blocks: &[CommandBlock]) -> Option<String> {
    let command = &blocks.iter().rev().find(|block| block.running)?.command;
    Some(command.lines().next().unwrap_or_default().trim().to_string())
}

/// Whether the files a command only reads are in this folder. Anything which is
/// not a plain name is trusted.
fn files_exist(command: &str, cwd: Option<&str>) -> bool {
    let Some(cwd) = cwd.map(std::path::Path::new).filter(|cwd| cwd.is_dir()) else { return true };
    let mut words = command.split_whitespace();
    let reads = ["cat", "less", "more", "head", "tail", "bat", "wc", "stat", "file", "source"];
    if !words.next().is_some_and(|program| reads.contains(&program)) {
        return true;
    }
    let special = |c: char| "\"'\\$*?[]{}()<>|&;`~=".contains(c);
    words
        .take_while(|word| !word.contains(special))
        .filter(|word| !word.starts_with(['-', '+']) && !word.chars().all(|c| c.is_ascii_digit()))
        .all(|word| cwd.join(word).exists())
}

/// The switch behind a row of the settings.
fn switch_of(row: settings_panel::Row) -> Option<&'static learn::Switch> {
    use settings_panel::Row;
    Some(match row {
        Row::AutoMenu => &learn::AUTO_MENU,
        Row::ShellHistory => &learn::SHELL_HISTORY,
        Row::AskHelp => &learn::ASK_HELP,
        Row::Ghost => &learn::GHOST,
        Row::HiddenFiles => &learn::HIDDEN_FILES,
        Row::FollowSystem => &learn::FOLLOW_SYSTEM,
        _ => return None,
    })
}

/// Everything the display remembers about one tab's shell.
pub struct TabView {
    pub command_input: CommandInput,
    shell_at_prompt: bool,
    shell_integration_seen: bool,
    shell_prompt: bool,
    pub shell_ps: Option<String>,
    running_since: Option<std::time::Instant>,
    pub shell_cwd: Option<String>,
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
            running_since: None,
            shell_cwd: cwd,
            last_exit_code: None,
            command_blocks: Vec::new(),
            branch_cache: None,
        }
    }
}

/// Column of the first typed character in the command box.
pub const INPUT_TEXT_COL: usize = 4;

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

/// The entry `step` places from `current`, wrapping round.
fn cycle<T: Clone + PartialEq>(all: &[T], current: &T, step: i32) -> T {
    let at = all.iter().position(|v| v == current).unwrap_or(0) as i32;
    all[(at + step).rem_euclid(all.len() as i32) as usize].clone()
}

fn title(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn save_setting(key: &str, value: &str) {
    if let Err(err) = alacritty_terminal::settings::save(key, value) {
        log::warn!("Could not save {key}: {err}");
    }
}

fn reserve_tabs(size: &mut SizeInfo, layout: tabs::TabLayout, columns: f32) {
    match layout {
        tabs::TabLayout::Top => size.reserve_top(tabs::bar_height(size.cell_height())),
        tabs::TabLayout::Side => {
            size.reserve_left(tabs::side_width(size.cell_width(), size.width(), columns))
        },
        tabs::TabLayout::Hidden => (),
    }
}

/// The icon colour of a tab.
pub fn tab_state(integrated: bool, at_prompt: bool, exit: Option<i32>) -> tabs::TabState {
    if integrated && !at_prompt {
        tabs::TabState::Running
    } else {
        match exit {
            Some(0) => tabs::TabState::Succeeded,
            Some(design::STOPPED) => tabs::TabState::Idle,
            Some(_) => tabs::TabState::Failed,
            None => tabs::TabState::Idle,
        }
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

/// A dot on a tab's icon: something finished there unseen.
fn unseen_dot(
    rects: &mut Vec<RenderRect>,
    (x, y): (f32, f32),
    scale: f32,
    color: crate::display::color::Rgb,
    back: crate::display::color::Rgb,
) {
    for (side, color) in [(9. * scale, back), (6. * scale, color)] {
        let (left, top) = (x - side / 2., y - side / 2. + scale);
        rects.push(RenderRect::rounded(left, top, side, side, color, 1., side / 2.));
    }
}

/// Where `new` has letters which `old` lacks, if that is all that changed.
fn inserted(old: &str, new: &str) -> Option<(usize, usize)> {
    let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let count = new.len().checked_sub(old.len()).filter(|&count| count > 0)?;
    let same = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    (old[same..] == new[same + count..]).then_some((same, count))
}

/// Filled, bordered background for each command block. Drawn before the text.
#[allow(clippy::too_many_arguments)]
fn block_rects(
    spans: &[BlockSpan],
    style: BlockStyle,
    size: &SizeInfo,
    scale: f32,
    // How bright the mark of the running command is, if one runs.
    running: Option<f32>,
    bg: crate::display::color::Rgb,
    fg: crate::display::color::Rgb,
    ui: theme::UiColors,
    alpha: f32,
    selected: Option<u64>,
    // Room above and below a block's text, in rows.
    padding: f32,
) -> Vec<RenderRect> {
    let shape = shape::current();
    let corner = shape.px(shape::Field::BlockRadius, scale);
    let theme::UiColors { accent, error, success, .. } = ui;
    let cell_h = size.cell_height();
    let inset = 0.5 * cell_h;
    let margin = shape.px(shape::Field::Margin, scale);
    let line = scale.max(1.);
    let left = size.sidebar() + margin;
    let width = size.width() - size.sidebar() - 2. * margin;
    let grid_bottom = size.padding_y() + size.screen_lines() as f32 * cell_h;
    // Nothing of a block reaches into the input below the grid.
    let limit = grid_bottom + 0.15 * cell_h;

    let full_gap = shape.gap_rows(cell_h, scale);
    let between = shape.margin_rows(cell_h, scale);

    let mut rects = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        // Neighbours share the empty rows between them. The factors are
        // relative to the normal padding of half a row.
        let room = |gap: u8| {
            let rows = f32::from(gap);
            // With fewer rows than usual, margin and padding share them.
            let side = if gap >= full_gap { padding } else { (rows - between.min(rows / 2.)) / 2. };
            side.min(padding) / 0.5
        };
        // The first block has no empty row above it, so its padding goes into
        // the window's own.
        let above = if span.gap == 0 { padding / 0.5 } else { room(span.gap) };
        let below = spans.get(index + 1).map_or(padding / 0.5, |next| room(next.gap));
        // A block with a header starts at the row kept for it.
        let first = span.header.as_ref().map_or(span.start, |header| header.line);
        let header_rows = span.header_rows + (span.start - first).max(0) as usize;
        let y = (size.padding_y() + first as f32 * cell_h - above * inset).max(-20. * scale);
        let bottom = (size.padding_y() + (span.end + 1) as f32 * cell_h + below * inset)
            .min(limit);
        let height = bottom - y;
        let failed = design::failed(span.exit);
        let active = running.is_some() && span.exit.is_none();

        let succeeded = span.exit == Some(0);
        // Success is the usual case: its mark says enough, and output keeps the
        // colours it was written for.
        let tint = if failed { error } else { fg };
        let strength = if failed { 0.09 } else { 0.045 };
        let fill = mix(bg, tint, strength);
        let header = mix(bg, tint, strength + 0.05);
        let border = if active || span.bookmarked {
            accent
        } else if failed {
            mix(bg, error, 0.6)
        } else if succeeded {
            mix(bg, success, if style == BlockStyle::Rail { 0.55 } else { 0.32 })
        } else {
            mix(bg, fg, 0.17)
        };

        let picked = selected == Some(span.id);
        match style {
            BlockStyle::None => {},
            BlockStyle::Flat => {
                // A soft panel inset from the edges, lined up with the input.
                let x = left;
                let w = width;
                let top = size.padding_y() + (first as f32 - 0.5 * above) * cell_h;
                let under = span.end as f32 + 1. + 0.5 * below;
                let bottom = (size.padding_y() + under * cell_h).min(limit);
                let height = bottom - top;
                let radius = corner;
                let mut tinted = |x, y, w, h, color, alpha, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                if active {
                    let ring = 3. * scale;
                    tinted(
                        x - ring,
                        top - ring,
                        w + 2. * ring,
                        height + 2. * ring,
                        mix(bg, accent, 0.13),
                        1.,
                        radius + ring,
                    );
                    tinted(x, top, w, height, mix(bg, accent, 0.5), 1., radius);
                    let (inner_w, inner_h) = (w - 2. * line, height - 2. * line);
                    let panel = mix(bg, fg, 0.045);
                    tinted(x + line, top + line, inner_w, inner_h, panel, 1., radius - line);
                } else if failed {
                    tinted(x, top, w, height, error, 0.11, radius);
                } else {
                    // Nothing to look at when all went well.
                    tinted(x, top, w, height, fg, 0.03, radius);
                }
                // The stripe on the left tells the state at a glance.
                let mark = if failed {
                    Some(error)
                } else if active || span.bookmarked {
                    Some(accent)
                } else if succeeded {
                    Some(success)
                } else {
                    None
                };
                if let Some(mark) = mark {
                    let bar = 3. * scale;
                    let inset = (0.4 * cell_h).min(height / 4.);
                    let strength = match running.filter(|_| active) {
                        Some(pulse) => pulse,
                        None if failed || span.bookmarked => 1.,
                        None => 0.45,
                    };
                    let tall = height - 2. * inset;
                    tinted(x + 5. * scale, top + inset, bar, tall, mark, strength, bar / 2.);
                }
                if picked {
                    let edge = 2. * scale;
                    tinted(x, top, w, height, accent, 0.14, radius);
                    tinted(x + radius, top, w - 2. * radius, edge, accent, 1., 0.);
                    tinted(x + radius, bottom - edge, w - 2. * radius, edge, accent, 1., 0.);
                }
            },
            BlockStyle::Warp => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                // A card with a margin outside and room inside: the empty
                // header row above and half a row below the output.
                let top = size.padding_y() + (first as f32 - 0.5 * above) * cell_h;
                let bottom = (size.padding_y() + (span.end as f32 + 1. + 0.5 * below) * cell_h)
                    .min(limit);
                let mark = if failed {
                    error
                } else if active || span.bookmarked {
                    accent
                } else if succeeded {
                    success
                } else {
                    mix(bg, fg, 0.3)
                };
                // A rounded card with a fine outline, and the state shown by
                // a pill which sits inside the corners.
                let radius = corner;
                let height = bottom - top;
                add(left, top, width, height, mix(bg, mark, 0.24), radius);
                add(
                    left + line,
                    top + line,
                    width - 2. * line,
                    height - 2. * line,
                    fill,
                    radius - line,
                );
                let bar = 4. * scale;
                let inset = (0.45 * cell_h).min(height / 4.);
                add(left + 7. * scale, top + inset, bar, height - 2. * inset, mark, bar / 2.);
            },
            BlockStyle::Divider => {
                rects.push(RenderRect::rounded(left, y, width, line, border, alpha, 0.));
            },
            BlockStyle::Rail => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                // The rail follows the corners of the panel lying on it.
                let rail = 4. * scale;
                let radius = corner.min(height / 2.);
                add(left, y, (2. * radius + rail).min(width), height, border, radius);
                add(left + rail, y, width - rail, height, fill, radius);
            },
            BlockStyle::Card | BlockStyle::Tab => {
                let mut add = |x, y, w, h, color, radius| {
                    rects.push(RenderRect::rounded(x, y, w, h, color, alpha, radius));
                };
                let radius = corner;
                add(left, y, width, height, border, radius);
                let (x, w) = (left + line, width - 2. * line);
                let inner = radius - line;
                add(x, y + line, w, height - 2. * line, fill, inner);
                if first >= 0 {
                    let header_w = if style == BlockStyle::Tab {
                        let cols = span.header_len as f32 * size.cell_width();
                        (cols + 2. * (size.padding_right() - margin)).min(w)
                    } else {
                        w
                    };
                    let header_rows = header_rows as f32 * cell_h;
                    let header_h = (above * inset + header_rows).min(height - line) - line;
                    add(x, y + line, header_w, header_h, header, inner);
                    if header_h + 2. * line < height - inner {
                        add(x, y + line + header_h - inner, header_w, inner, header, 0.);
                    }
                }
            },
        }
        // Cards show the selection as an outline around the whole block.
        if picked && !matches!(style, BlockStyle::Flat | BlockStyle::None) {
            rects.push(RenderRect::rounded(left, y, width, height, accent, 0.16, corner));
        }
    }
    rects
}

/// Empty rows between blocks: the margin, plus the padding on both sides.
fn apply_block_spacing(cell_height: f32, scale: f32) {
    let rows = shape::current().gap_rows(cell_height, scale);
    alacritty_terminal::term::blocks::set_block_gap(rows);
}

pub fn palette_actions() -> Vec<(String, &'static str, String)> {
    let mut actions = Vec::new();
    actions.extend([
        ("New tab".to_string(), "action", "Open a new tab".to_string()),
        ("Close tab".to_string(), "action", "Close this tab".to_string()),
        ("Settings".to_string(), "action", "Open the settings panel".to_string()),
        ("Keyboard shortcuts".to_string(), "action", "See every shortcut".to_string()),
        ("Input: Center or bottom".to_string(), "action", "Move the command input".to_string()),
        ("Tabs: Top".to_string(), "tabs", "Tabs across the top".to_string()),
        ("Tabs: Side".to_string(), "tabs", "Vertical tabs".to_string()),
        ("Tabs: Hidden".to_string(), "tabs", "Show them again with the corner button".to_string()),
        ("Background: Aurora".to_string(), "image", "Built-in gradient".to_string()),
        ("Background: Dusk".to_string(), "image", "Built-in gradient".to_string()),
        ("Background: Image path in input".to_string(), "image", "Type a PNG or JPEG path first".to_string()),
        ("Background: Stronger".to_string(), "image", "Show more of the image".to_string()),
        ("Background: Fainter".to_string(), "image", "Show less of the image".to_string()),
        ("Background: None".to_string(), "image", "Remove the image".to_string()),
        ("New window".to_string(), "action", "Open a new window".to_string()),
        ("Search output".to_string(), "action", "Find in terminal output".to_string()),
        ("Clear history".to_string(), "action", "Clear scrollback".to_string()),
        ("Forget typed commands".to_string(), "action", "Empty the saved history".to_string()),
        ("Search history".to_string(), "action", "Find an earlier command".to_string()),
        ("Toggle command input".to_string(), "action", "Show or hide the editor".to_string()),
        ("Copy last command".to_string(), "action", "Copy the latest command".to_string()),
        ("Rerun last command".to_string(), "action", "Insert the latest command".to_string()),
        ("Style: Warp".to_string(), "style", "Flat input like Warp".to_string()),
        ("Style: Lean".to_string(), "style", "Starship-like prompt".to_string()),
        ("Style: Powerline".to_string(), "style", "Filled segments".to_string()),
        ("Style: Arrow".to_string(), "style", "robbyrussell-like".to_string()),
        ("Style: Boxed".to_string(), "style", "Box frame prompt".to_string()),
        ("Style: Connected".to_string(), "style", "Two-line connected".to_string()),
        ("Style: Shell".to_string(), "style", "Your shell prompt (restart to restore)".to_string()),
        ("Prompt: Starship".to_string(), "prompt", "For new windows".to_string()),
        ("Prompt: NestTerm".to_string(), "prompt", "For new windows".to_string()),
        ("Prompt: My shell".to_string(), "prompt", "For new windows".to_string()),
        ("Theme: Default".to_string(), "theme", "Colours from your config".to_string()),
        ("Blocks: Flat".to_string(), "blocks", "Quiet panels, red on failure".to_string()),
        ("Blocks: Warp".to_string(), "blocks", "Divider and header".to_string()),
        ("Blocks: Rail".to_string(), "blocks", "Left rail border".to_string()),
        ("Blocks: Card".to_string(), "blocks", "Card border".to_string()),
        ("Blocks: Tab".to_string(), "blocks", "Tab border".to_string()),
        ("Blocks: Divider".to_string(), "blocks", "Divider line".to_string()),
        ("Blocks: None".to_string(), "blocks", "No block borders".to_string()),
        ("Copy last output".to_string(), "blocks", "Copy the latest output".to_string()),
        ("Bookmark last block".to_string(), "blocks", "Toggle bookmark".to_string()),
    ]);
    actions.extend(
        theme::all()
            .iter()
            .map(|t| (format!("Theme: {}", t.name), "theme", "Colour theme".to_string())),
    );
    actions
}

/// The keys of a palette action, where it has some.
fn palette_shortcut(action: &str) -> Option<String> {
    let mac = cfg!(target_os = "macos");
    let cmd = if mac { "Cmd+" } else { "Ctrl+Shift+" };
    let key = match action {
        "New tab" => "T",
        "Close tab" => "W",
        "Settings" => ",",
        "Keyboard shortcuts" => "/",
        "Input: Center or bottom" => "J",
        "Toggle command input" => "I",
        "Search history" => return Some("Ctrl+R".into()),
        _ => return None,
    };
    Some(format!("{cmd}{key}"))
}

/// Shared popup scroll window: drawing and mouse clicks must agree.
pub fn popup_start(sel: usize, len: usize, visible: usize) -> usize {
    // The selection stays on screen even when only one or two entries fit.
    sel.saturating_sub(visible.saturating_sub(1).min(3)).min(len.saturating_sub(visible))
}

fn path_commands() -> &'static Vec<String> {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| paths::programs(&std::env::var("PATH").unwrap_or_default()))
}

#[cfg(test)]
pub fn completion_candidates(
    text: &str,
    history: &[String],
) -> Vec<(String, &'static str, String)> {
    completion_candidates_in(text, history, None, &Default::default())
}

pub fn completion_candidates_in(
    text: &str,
    history: &[String],
    shell_cwd: Option<&str>,
    shell: &paths::ShellInfo,
) -> Vec<(String, &'static str, String)> {
    let paths::Word { start, text: word, command, .. } = paths::last_word(text);
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/"));
    let cwd = shell_cwd
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or(home));
    let mut out: Vec<(String, &'static str, String)> = Vec::new();
    // Words of earlier commands, the most used first.
    let mut used = complete::by_use(history.iter().filter_map(|h| h.split_whitespace().next()));
    let push_desc = |out: &mut Vec<(String, &'static str, String)>,
                     cand: String,
                     kind: &'static str,
                     desc: String| {
        if !out.iter().any(|(c, _, _)| *c == cand) && out.len() < 2000 {
            out.push((cand, kind, desc));
        }
    };
    let push = |out: &mut Vec<(String, &'static str, String)>, cand: String, kind: &'static str| {
        push_desc(out, cand, kind, String::new());
    };
    if word.starts_with('$') && !word.contains('/') {
        return paths::variables(&word);
    }
    // `./target/release/app`, `~/bin/tool`: a program named by its path.
    if command && paths::is_path(&word) {
        return paths::path_entries(&word, &cwd, paths::Wanted::Runnable);
    }
    if command {
        // `done` is finished, not the start of `dnsdomainname`.
        if paths::is_keyword(&word) {
            return out;
        }
        if word.is_empty() {
            for name in &used {
                push(&mut out, name.clone(), "hist");
            }
            for (name, value) in &shell.aliases {
                push_desc(&mut out, name.clone(), "alias", value.clone());
            }
            for b in [
                "cd", "ls", "git", "docker", "cargo", "brew", "npm", "python3", "uname", "echo",
                "cat", "grep", "find", "ssh", "curl", "open", "clear", "history",
            ] {
                push(&mut out, b.to_string(), "cmd");
            }
            return out;
        }
        let matches = |c: &str| complete::score(c, &word).is_some();
        for (name, value) in shell.aliases.iter().filter(|(n, _)| matches(n)) {
            push_desc(&mut out, name.clone(), "alias", value.clone());
        }
        for name in shell.functions.iter().filter(|n| matches(n)) {
            push(&mut out, name.clone(), "func");
        }
        // A name which is no command was a slip, and is not offered again.
        for name in used.iter().filter(|name| matches(name) && !paths::is_path(name)) {
            if known_command(name, shell) {
                push(&mut out, name.clone(), "hist");
            }
        }
        for b in [
            "cd", "ls", "echo", "export", "source", "alias", "exit", "history", "jobs", "fg", "bg",
            "kill", "pwd", "type", "which", "open", "clear",
        ] {
            if matches(b) {
                push(&mut out, b.to_string(), "cmd");
            }
        }
        // The shell's own PATH knows more than the terminal's.
        let programs =
            if shell.commands.is_empty() { path_commands() } else { &shell.commands };
        // `docker` before `docker-proxy`: the plain name is what is wanted.
        let mut found: Vec<&String> = programs.iter().filter(|c| matches(c)).collect();
        found.sort_by_key(|name| (name.len(), *name));
        for name in found {
            push(&mut out, name.clone(), "cmd");
        }
        with_typos(&mut out, programs.iter(), &word, "cmd");
        if out.is_empty() {
            return paths::path_entries(&word, &cwd, paths::Wanted::Runnable);
        }
        return ranked(out, &word, &used);
    }
    // Option completion from `<cmd> --help` (e.g. docker --help).
    let segment = text[..start].rsplit(['|', '&', ';']).next().unwrap_or_default();
    let mut before_words: Vec<String> =
        segment.split_whitespace().map(|w| w.to_string()).collect();
    // `g checkout` completes like `git checkout`.
    if let Some((_, value)) =
        before_words.first().and_then(|w| shell.aliases.iter().find(|(a, _)| a == w))
    {
        let expanded: Vec<String> = value
            .trim_matches(['\'', '"'])
            .split_whitespace()
            .map(str::to_string)
            .collect();
        before_words.splice(..1, expanded);
    }
    // `sudo git che` completes like `git che`.
    let skip = before_words
        .iter()
        .take_while(|w| {
            matches!(w.as_str(), "sudo" | "time" | "nohup" | "nice" | "env" | "command" | "exec")
                || paths::BEFORE_COMMAND.contains(&w.as_str())
                || w.split_once('=').is_some_and(|(name, _)| !name.starts_with('-'))
        })
        .count();
    before_words.drain(..skip);
    let earlier = used_words(history, &before_words);
    used = complete::by_use(earlier.iter().map(String::as_str));
    if word.starts_with('-') && !before_words.is_empty() {
        let path = options::command_path(&before_words);
        let found = path.map(|path| help_candidates(&path).0).unwrap_or_default();
        let nothing = found.is_empty();
        for (opt, desc) in found {
            // An option already on the line is not offered again.
            let there = before_words.contains(&opt);
            if !there && complete::score(&opt, &word).is_some() {
                push_desc(&mut out, opt, "option", desc);
            }
        }
        // Nearly every program knows these.
        if nothing {
            for opt in ["--help", "--version"] {
                if complete::score(opt, &word).is_some() {
                    push(&mut out, opt.to_string(), "option");
                }
            }
        }
        return ranked(out, &word, &used);
    }
    if before_words.last().is_some_and(|w| w == "-m")
        && before_words.first().is_some_and(|w| w.starts_with("python"))
    {
        for (module, desc) in options::PYTHON_MODULES {
            if complete::score(module, &word).is_some() {
                push_desc(&mut out, module.to_string(), "cmd", desc.to_string());
            }
        }
        return ranked(out, &word, &used);
    }
    // Branches, scripts and artisan commands of the project.
    let words: Vec<&str> = before_words.iter().map(String::as_str).collect();
    for (cand, kind, desc) in complete::project_candidates(&words, &cwd) {
        if complete::score(&cand, &word).is_some() {
            push_desc(&mut out, cand, kind, desc);
        }
    }
    // Packages, services and processes already on this computer.
    for (cand, kind, desc) in sources::installed(&words, &cwd) {
        if complete::score(&cand, &word).is_some() {
            push_desc(&mut out, cand, kind, desc);
        }
    }
    if out.first().is_some_and(|entry| entry.1 == "pkg") {
        return ranked(out, &word, &used);
    }
    // Only a script or artisan command can follow these.
    if !out.is_empty() && matches!(words.last(), Some(&("run" | "artisan" | "run-script"))) {
        return ranked(out, &word, &used);
    }
    // Subcommands from --help parsing.
    let known_sub = before_words.len() == 1
        || before_words.get(..2).is_some_and(|w| {
            help_candidates(&w[..1]).1.iter().any(|(name, _)| *name == w[1])
        });
    if !before_words.is_empty() && before_words.len() <= 2 && known_sub {
        let (_, commands) = help_candidates(&before_words);
        for (c, desc) in commands {
            // fish writes some arguments as code to run, such as `(__helper)`.
            // A lone `-` or an option is not a subcommand.
            let code = c.contains(['(', ')', '$']) || c.starts_with('-');
            if !code && complete::score(&c, &word).is_some() {
                push_desc(&mut out, c, "cmd", desc);
            }
        }
    }
    // Subcommands.
    let prev = words.last().copied().unwrap_or("");
    let subs = subcommands(prev);
    for s in subs {
        if complete::score(s, &word).is_some() {
            push(&mut out, s.to_string(), "cmd");
        }
    }
    let names: Vec<String> = subs.iter().map(|s| s.to_string()).collect();
    with_typos(&mut out, names.iter(), &word, "cmd");
    // Hosts, branches and other names given to the same command before.
    for name in used.iter().filter(|name| worth_offering(name, &words)).take(40) {
        let fits = complete::score(name, &word).is_some_and(|score| score < 2);
        if fits && out.iter().filter(|entry| entry.1 == "used").count() < 5 {
            push(&mut out, name.clone(), "used");
        }
    }
    // Files and folders; some commands only take folders.
    let folders = matches!(words.first(), Some(&("cd" | "rmdir" | "pushd")));
    let wanted = if folders { paths::Wanted::Folders } else { paths::Wanted::All };
    let mut found = paths::path_entries(&word, &cwd, wanted);
    // Scripts the program can run come before other files.
    let endings = words.first().map_or(&[][..], |w| complete::script_endings(w));
    if words.len() == 1 && !endings.is_empty() {
        found.sort_by_key(|(path, kind, _)| {
            *kind != "dir" && !endings.iter().any(|ending| path.ends_with(ending))
        });
        found.sort_by_key(|(_, kind, _)| *kind != "dir");
    }
    for (path, kind, _) in found {
        push(&mut out, path, kind);
    }
    // What the line names already is rarely wanted twice.
    let (again, out): (Vec<_>, Vec<_>) = out
        .into_iter()
        .partition(|(name, kind, _)| matches!(*kind, "file" | "exec") && words.contains(&name.as_str()));
    let mut out = sectioned(ranked(out, &word, &used));
    out.extend(again);
    // Folders visited before, found by name from anywhere.
    if matches!(words.first(), Some(&("cd" | "pushd" | "z"))) && !word.contains('/') {
        out.extend(recent_folders(&word, &cwd, &sources::visited(), &home_dir()));
    }
    out
}

fn home_dir() -> std::path::PathBuf {
    std::env::var_os("HOME").map(Into::into).unwrap_or_else(|| "/".into())
}

/// The latest folders whose name matches, written from `~` where possible.
fn recent_folders(
    typed: &str,
    cwd: &std::path::Path,
    visited: &[String],
    home: &std::path::Path,
) -> Vec<(String, &'static str, String)> {
    visited
        .iter()
        .rev()
        .map(std::path::Path::new)
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
            typed.is_empty() || complete::score(&name, typed).is_some_and(|score| score < 3)
        })
        // What is right here is listed already.
        .filter(|path| path.parent() != Some(cwd) && *path != cwd && path.is_dir())
        .take(5)
        .map(|path| {
            let shown = match path.strip_prefix(home) {
                Ok(rest) => format!("~/{}/", rest.display()),
                Err(_) => format!("{}/", path.display()),
            };
            (shown, "recent", "visited before".to_string())
        })
        .collect()
}

/// The rest of the latest command which starts with `typed`. A command which
/// once followed the one just run is preferred, and `cd` into a folder which
/// is not here is passed over.
fn history_suggestion(
    history: &[String],
    here: &[String],
    typed: &str,
    cwd: Option<&str>,
    known: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let usable = |command: &str| {
        if command.len() <= typed.len() || !command.starts_with(typed) {
            return false;
        }
        match (command.strip_prefix("cd "), cwd) {
            // Nor is there any use in going where we are.
            (Some(dir), Some(cwd)) if dir.starts_with(['~', '/']) => {
                let dir = dir.trim_end_matches('/').replace('\\', "");
                warp::tilde(cwd, &home_dir().to_string_lossy()) != dir && cwd != dir
            },
            // Only plain relative names can be checked.
            (Some(dir), Some(cwd)) if !dir.starts_with(['~', '/', '-', '$', '"', '\'']) => {
                !std::path::Path::new(cwd).is_dir()
                    || std::path::Path::new(cwd).join(dir.replace('\\', "")).is_dir()
                    || dir.contains([' ', ';', '&'])
            },
            _ => true,
        }
    };
    // Mistyped names stay in the history, but are not suggested.
    let usable = |command: &str| {
        usable(command) && files_exist(command, cwd) && command.split_whitespace().next().is_some_and(known)
    };
    let followed = history.last().and_then(|last| {
        let at = (1..history.len())
            .rev()
            .find(|&i| history[i - 1] == *last && usable(&history[i]))?;
        Some(&history[at])
    });
    // What went well in this folder comes before what ran elsewhere.
    let found = followed
        .or_else(|| here.iter().rev().find(|command| usable(command)))
        .or_else(|| history.iter().rev().find(|command| usable(command)))?;
    Some(found[typed.len()..].to_string())
}

/// The terminal's own history, with the shells' underneath if wanted.
fn loaded_history() -> Vec<String> {
    let own = history::load();
    if cfg!(test) || !learn::SHELL_HISTORY.get() {
        return own;
    }
    sources::merge_history(sources::shell_history(), own)
}

/// The heading a kind of entry is listed under.
pub fn section(kind: &str) -> &'static str {
    match kind {
        "dir" | "file" | "exec" => "Files and folders",
        "recent" => "Recent folders",
        "branch" => "Branches",
        "script" => "Scripts",
        "option" => "Options",
        "pkg" => "Installed",
        "host" => "Hosts",
        "used" => "Used before",
        _ => "Commands",
    }
}

/// Keep each section together, in the order of their best entries.
fn sectioned(out: Vec<paths::Entry>) -> Vec<paths::Entry> {
    let mut order: Vec<&str> = Vec::new();
    for entry in &out {
        if !order.contains(&section(entry.1)) {
            order.push(section(entry.1));
        }
    }
    let mut out = out;
    out.sort_by_key(|entry| order.iter().position(|&s| s == section(entry.1)));
    out
}

/// Names one slip away (`gti`), when nothing starts with what was typed.
fn with_typos<'a>(
    out: &mut Vec<paths::Entry>,
    names: impl Iterator<Item = &'a String>,
    typed: &str,
    kind: &'static str,
) {
    if out.iter().any(|entry| complete::score(&entry.0, typed).is_some_and(|s| s < 2)) {
        return;
    }
    for name in names.filter(|name| complete::one_slip(name, typed)) {
        if !out.iter().any(|entry| entry.0 == *name) {
            out.push((name.clone(), kind, String::new()));
        }
    }
}

/// Best matches first, keeping the source order among equals.
fn ranked(
    mut out: Vec<(String, &'static str, String)>,
    typed: &str,
    used: &[String],
) -> Vec<(String, &'static str, String)> {
    let places: std::collections::HashMap<&str, usize> =
        used.iter().enumerate().map(|(i, word)| (word.as_str(), i)).collect();
    // Paths are already filtered by their last part.
    out.sort_by_cached_key(|(c, _, _)| {
        // A name still being typed is one letter short, which is no slip.
        let score = match complete::score(c, typed) {
            Some(0) => 0,
            _ if complete::one_slip(c, typed) => 1,
            score => score.unwrap_or(1),
        };
        // The very word comes first, then what is used most.
        (c != typed, score, places.get(c.as_str()).copied().unwrap_or(usize::MAX))
    });
    out.truncate(200);
    out
}

type DescribedCandidates = (Vec<(String, String)>, Vec<(String, String)>);

fn help_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Forget what was learnt, after a change to where it is learnt from.
fn forget_options() {
    if let Ok(mut cache) = help_cache().lock() {
        cache.clear();
    }
}

/// Static completion specs (no process execution).
pub fn static_spec(cmd: &str) -> String {
    match cmd {
        "docker" => "Commands:\n  run         Create and run a new container from an image\n  exec        Execute a command in a running container\n  ps          List containers\n  build       Build an image from a Dockerfile\n  bake        Build from a file\n  pull        Download an image from a registry\n  push        Upload an image to a registry\n  images      List images\n  login       Authenticate to a registry\n  logout      Log out from a registry\n  search      Search Docker Hub for images\n  version     Show the Docker version information\n  info        Display system-wide information\n  compose     Docker Compose\n  container   Manage containers\n  image       Manage images\n  volume      Manage volumes\n  network     Manage networks\nOptions:\n      --help          Print usage\n      --version       Print version\n  -H, --host          Daemon socket to connect to\n      --context       Name of the context to use\n      --config        Location of client config files\n      --debug         Enable debug mode\n".to_string(),
        "uname" => "usage: uname [-amnoprsv]\n".to_string(),
        "ls" => "usage: ls [-ABCFGHLOPRSTUWabcdefghiklmnopqrstuvwxy1]\n".to_string(),
        "git" => "Commands:\n  clone       Clone a repository\n  init        Create an empty repository\n  add         Add file contents to the index\n  commit      Record changes\n  status      Show working tree status\n  push        Update remote refs\n  pull        Fetch and integrate\n  branch      List branches\n  checkout    Switch branches\n  log         Show commit logs\n  diff        Show changes\n  merge       Join histories\n  rebase      Reapply commits\n  stash       Stash changes\nOptions:\n      --help          Print usage\n      --version       Print version\n".to_string(),
        _ => String::new(),
    }
}

/// Parse fish completion file for a command: options + descriptions.
/// Covers most commands on macOS/Linux where fish is installed.
pub fn fish_candidates(cmd: &str) -> DescribedCandidates {
    // Parsed once: this is asked for on nearly every keystroke.
    if let Some(found) = fish_cache().lock().ok().and_then(|cache| cache.get(cmd).cloned()) {
        return found;
    }
    let found = read_fish_file(cmd);
    if let Ok(mut cache) = fish_cache().lock() {
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(cmd.to_string(), found.clone());
    }
    found
}

fn fish_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn read_fish_file(cmd: &str) -> DescribedCandidates {
    if cmd.is_empty() || !cmd.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c)) {
        return (Vec::new(), Vec::new());
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let dirs = [
        home.join(".config/fish/completions"),
        std::path::PathBuf::from("/opt/homebrew/share/fish/completions"),
        std::path::PathBuf::from("/usr/local/share/fish/completions"),
        std::path::PathBuf::from("/usr/share/fish/completions"),
        std::path::PathBuf::from("/usr/share/fish/vendor_completions.d"),
        home.join(".local/share/fish/vendor_completions.d"),
    ];
    // Folders the running fish reports, such as those its plugins added.
    let dirs = dirs.into_iter().chain(learn::folders());
    let mut options = Vec::new();
    let mut commands = Vec::new();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(format!("{cmd}.fish"))) else {
            continue;
        };
        // Where a file marks which arguments are subcommands, take only those;
        // the others belong after some subcommand (`git stash save`).
        let is_top_level = |line: &str| {
            line.contains("needs_command") || line.contains("__fish_use_subcommand")
        };
        let marked = text.lines().any(|line| line.contains(" -a ") && is_top_level(line));
        for line in text.lines() {
            let line = line.trim();
            if !line.starts_with("complete ") {
                continue;
            }
            let desc = line
                .split("-d ")
                .nth(1)
                .map(|d| {
                    d.trim()
                        .trim_matches(|c| c == '\'' || c == '"')
                        .chars()
                        .take(64)
                        .collect::<String>()
                })
                .unwrap_or_default();
            // Values listed for an option (`ls --format across`) are not
            // arguments of the command itself.
            let for_option = line.split_whitespace().any(|tok| {
                matches!(tok, "-s" | "-l" | "-o" | "--short-option" | "--long-option" | "--old-option")
            });
            let mut toks = line.split_whitespace().peekable();
            while let Some(tok) = toks.next() {
                match tok {
                    "-s" | "--short-option" => {
                        if let Some(v) = toks.next() {
                            options.push((format!("-{v}"), desc.clone()));
                        }
                    },
                    "-l" | "--long-option" => {
                        if let Some(v) = toks.next() {
                            options.push((format!("--{v}"), desc.clone()));
                        }
                    },
                    "-a" | "--arguments" if !for_option && (!marked || is_top_level(line)) => {
                        if let Some(v) = toks.next() {
                            let v = v.trim_matches(|c| c == '\'' || c == '"');
                            if !v.is_empty() && !v.contains('$') {
                                commands.push((v.to_string(), desc.clone()));
                            }
                        }
                    },
                    _ => {},
                }
            }
        }
        break;
    }
    options.sort();
    options.dedup();
    commands.sort();
    commands.dedup();
    (options, commands)
}

/// Parse `<cmd> --help` (fallback `-h`) for options/subcommands + descriptions.
pub fn help_candidates(cmd_path: &[String]) -> DescribedCandidates {
    if cmd_path.is_empty() || cmd_path.len() > 4 {
        return (Vec::new(), Vec::new());
    }
    let key = cmd_path.join(" ");
    let kept = || help_cache().lock().ok().and_then(|cache| cache.get(&key).cloned());
    if let Some(found) = kept() {
        return found;
    }
    // Keys typed while a manual is being read wait for the same one.
    static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = kept() {
        return found;
    }
    // Safety: never execute commands for completion. Static specs + fish files only.
    // They describe the program itself, not what follows `git add`.
    let text = if cmd_path.len() == 1 { static_spec(&cmd_path[0]) } else { String::new() };
    let mut options: Vec<(String, String)> = Vec::new();
    let mut commands: Vec<(String, String)> = Vec::new();
    let mut in_commands = false;
    let clean_desc = |d: &str| -> String {
        d.trim().trim_start_matches(|c| "-: ".contains(c)).chars().take(64).collect()
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with("Commands:") || trimmed == "Commands:" {
            in_commands = true;
            continue;
        }
        if in_commands && line.starts_with(char::is_whitespace) && !trimmed.is_empty() {
            let mut parts = trimmed.splitn(2, "  ");
            let word = parts.next().unwrap_or("").trim();
            let desc = clean_desc(parts.next().unwrap_or(""));
            if !word.is_empty()
                && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !commands.iter().any(|(c, _)| c == word)
            {
                commands.push((word.to_string(), desc));
            }
            continue;
        }
        if in_commands && !trimmed.is_empty() && !line.starts_with(char::is_whitespace) {
            in_commands = false;
        }
        // Description: text after 2+ spaces following the option area.
        let desc = line.split_once("  ").map(|(_, d)| clean_desc(d)).unwrap_or_default();
        for tok in line.split(|c: char| c.is_whitespace() || c == ',' || c == '=') {
            let tok = tok.trim_matches(|c| "[]()<>|".contains(c));
            if tok.starts_with("--") && tok.len() > 2 {
                if !options.iter().any(|(o, _)| o == tok) {
                    options.push((tok.to_string(), desc.clone()));
                }
            } else if tok.starts_with('-')
                && tok.len() >= 2
                && tok[1..].chars().all(|c| c.is_ascii_alphabetic())
            {
                for c in tok[1..].chars() {
                    let opt = format!("-{c}");
                    if !options.iter().any(|(o, _)| *o == opt) {
                        options.push((opt, desc.clone()));
                    }
                }
            }
        }
    }
    // Fish lists every option of a program under its name, so they only stand
    // in for a subcommand when nothing better is known.
    let (fish_opts, fish_cmds) = fish_candidates(&cmd_path[0]);
    let listed = options::known(&key);
    let complete = listed.is_some();
    if let Some(listed) = listed {
        options = listed;
    } else if cmd_path.len() > 1 || (options.is_empty() && fish_opts.is_empty()) {
        options = options::manual(cmd_path);
    }
    // Completion files of zsh, then the program's own help if allowed.
    if !complete && cfg!(not(test)) {
        let zsh = if cmd_path.len() == 1 { learn::zsh_options(&cmd_path[0]) } else { Vec::new() };
        let help = learn::help_text(cmd_path);
        for (opt, desc) in zsh.into_iter().chain(options::parse_manual(&help)) {
            match options.iter_mut().find(|(o, _)| *o == opt) {
                Some((_, d)) if d.is_empty() => *d = desc,
                None => options.push((opt, desc)),
                _ => (),
            }
        }
        for (c, desc) in learn::parse_subcommands(&help) {
            if !commands.iter().any(|(o, _)| *o == c) {
                commands.push((c, desc));
            }
        }
    }
    let fish_opts = if options.is_empty() || cmd_path.len() == 1 { fish_opts } else { Vec::new() };
    for (opt, desc) in fish_opts {
        match options.iter_mut().find(|(o, _)| *o == opt) {
            Some((_, d)) if d.is_empty() => *d = desc,
            None => options.push((opt, desc)),
            _ => {},
        }
    }
    // Subcommands of the program itself don't apply after one of them.
    for (c, desc) in fish_cmds.into_iter().filter(|_| cmd_path.len() == 1) {
        match commands.iter_mut().find(|(o, _)| *o == c) {
            Some((_, d)) if d.is_empty() => *d = desc,
            None => commands.push((c, desc)),
            _ => {},
        }
    }
    if let Ok(mut cache) = help_cache().lock() {
        cache.insert(key, (options.clone(), commands.clone()));
    }
    (options, commands)
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // command/cwd kept for history search
pub struct CommandBlock {
    pub command: String,
    pub cwd: Option<String>,
    pub started: std::time::Instant,
    pub duration: Option<std::time::Duration>,
    pub exit_code: Option<i32>,
    pub running: bool,
}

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
    pub shell_ps: Option<String>,
    /// Tab bar labels, and which of them is on screen.
    tabs: Vec<String>,
    active_tab: usize,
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
    prompt_cache: std::cell::RefCell<Option<(String, usize, std::rc::Rc<shell_prompt::Prompt>)>>,
    /// The pointer is on the button which hides or shows the tabs.
    hovered_corner: bool,
    last_vi_mode: bool,
    pub window: Window,

    pub size_info: SizeInfo,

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
        let background_color = config.colors.primary.background;
        renderer.clear(background_color, config.window_opacity());

        // Disable shadows for transparent windows on macOS.
        #[cfg(target_os = "macos")]
        window.set_has_shadow(config.window_opacity() >= 1.0);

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
        swap(&mut self.running_since, &mut view.running_since);
        swap(&mut self.shell_cwd, &mut view.shell_cwd);
        swap(&mut self.last_exit_code, &mut view.last_exit_code);
        swap(&mut self.command_blocks, &mut view.command_blocks);
        swap(&mut self.branch_cache, &mut view.branch_cache);
    }

    /// Follow the shell's integration marks.
    pub fn apply_shell_mark(&mut self, mark: &str) {
        if let Some(url) = mark.strip_prefix("7;file://") {
            let path = percent_decode(&url[url.find('/').unwrap_or(0)..]);
            let path = path.split('?').next().unwrap_or_default().to_string();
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

    /// Move or hide the tabs, keeping the choice for new windows.
    pub fn set_tab_layout(&mut self, layout: tabs::TabLayout) {
        if layout != tabs::TabLayout::Hidden {
            self.shown_layout = layout;
        }
        if layout != self.tab_layout {
            let leaving = (layout == tabs::TabLayout::Hidden)
                .then_some((self.tab_layout, self.size_info));
            self.bar_slide = Some(BarSlide { leaving });
            self.anim.start(anim::Motion::Bar);
        }
        self.tab_layout = layout;
        save_setting("tabs", layout.name());
        self.resize_next_frame();
    }

    /// Columns at each side of the input and lines below it.
    fn input_area(&self, empty: bool, running: bool, rows: usize) -> (usize, usize) {
        if !self.input_centered {
            return (0, 0);
        }
        // Output stacks from the bottom, so only an empty screen leaves room.
        let fresh = !running && empty;
        let size = self.size_info;
        let total = ((size.height() - size.padding_y() - size.padding_bottom())
            / size.cell_height()) as usize;
        let lift = if fresh { total.saturating_sub(rows) / 2 } else { 0 };
        // Docked, it lines up with the blocks above it.
        if lift == 0 {
            return (0, 0);
        }
        (size.columns().saturating_sub(88) / 2, lift)
    }

    /// The input caret, which glides from where it was.
    fn caret(&mut self, point: Point<usize>, size: &SizeInfo, color: crate::display::color::Rgb) -> RenderRect {
        let scale = self.window.scale_factor as f32;
        let to = [
            size.padding_x() + point.column.0 as f32 * size.cell_width(),
            size.padding_y() + point.line as f32 * size.cell_height(),
        ];
        let now = self.anim.now();
        let (mut x, y, before) = self.caret_at.unwrap_or((to[0], to[1], now));
        // Jumps between lines or across the input are not followed.
        if y != to[1] || (x - to[0]).abs() > 24. * size.cell_width() {
            x = to[0];
        }
        if x != to[0] {
            x = self.anim.chase(x, to[0], now.saturating_duration_since(before));
            // Frames keep coming until it has arrived.
            self.anim.start(anim::Motion::Caret);
        }
        let to_y = to[1];
        self.caret_at = Some((x, to_y, now));
        let width = (2. * scale).max(2.).floor();
        RenderRect::rounded(x, to_y + scale, width, size.cell_height() - 2. * scale, color, 1., width / 2.)
    }

    /// Size of the area the command input was drawn in.
    pub fn input_size(&self) -> SizeInfo {
        let mut size = self.size_info.inset(self.input_inset.0, self.input_inset.1);
        // Moving both keeps the number of rows.
        size.padding_top += self.input_shift;
        size.padding_bottom -= self.input_shift;
        size
    }

    /// Lines of the command shown at once in a window of this size.
    pub fn input_lines(&self, size: &SizeInfo) -> usize {
        let ci = &self.command_input;
        lines_shown(size.total_rows(), ci.prompt_style, self.prompt_above(), ci.line_count())
    }

    /// The wheel over the input or an open menu; `false` leaves it to the output.
    /// `by` is how many columns and lines it moved, upwards being positive.
    pub fn scroll_input(&mut self, x: usize, y: usize, (across, up): (f64, f64)) -> bool {
        let (x, y) = (x as f32, y as f32);
        if self.settings_active() {
            return false;
        }
        let palette = self.command_input.palette_open;
        if let Some(menu) = &self.popup_menu {
            if menu.card.contains(x, y) {
                self.input_scroll.1 += up;
                let steps = self.input_scroll.1.trunc();
                self.input_scroll.1 -= steps;
                let ci = &mut self.command_input;
                let last = ci.popup.len().saturating_sub(1);
                let at = ci.popup_sel as i64 - steps as i64;
                if steps != 0. {
                    ci.popup_sel = at.clamp(0, last as i64) as usize;
                    ci.popup_navigated = true;
                }
                return true;
            }
        }
        if palette {
            return true;
        }
        let over = self.input_card.is_some_and(|card| card.contains(x, y));
        if !over || self.input_hidden {
            self.input_scroll = (0., 0.);
            return false;
        }
        let shown = self.input_lines(&self.size_info);
        let columns = self.input_columns;
        let ci = &mut self.command_input;
        let most = ci.line_count().saturating_sub(shown);
        let widest = ci.text.split('\n').map(design::width).max().unwrap_or(0) + 1;
        let most_across = widest.saturating_sub(columns);
        // A single short line has nowhere to go, so the output scrolls instead.
        if most == 0 && (most_across == 0 || across == 0.) {
            return false;
        }
        self.input_scroll.0 += across;
        self.input_scroll.1 += up;
        let (right, down) = (-self.input_scroll.0.trunc(), -self.input_scroll.1.trunc());
        self.input_scroll.0 += right;
        self.input_scroll.1 += down;
        let step = |at: usize, by: f64, most: usize| (at as i64 + by as i64).clamp(0, most as i64);
        ci.view_line = step(ci.view_line, down, most) as usize;
        ci.view_start = step(ci.view_start, right, most_across.max(ci.view_start)) as usize;
        ci.view_held = Some((ci.cursor, ci.text.len()));
        // The menu belongs to the caret, which may be out of sight now.
        if ci.popup_open {
            ci.close_popup();
        }
        true
    }

    /// Lines of context the input shows above the command.
    pub fn prompt_above(&self) -> usize {
        // The shell's prompt is in the output already.
        if self.shell_prompt {
            return 0;
        }
        let size = &self.size_info;
        // A tall prompt may not fill a small window.
        let most = (size.height() / size.cell_height() / 4.) as usize;
        let warp = self.command_input.prompt_style == PromptStyle::Warp;
        match self.own_prompt(size.columns()) {
            // Elsewhere the last line is not in front of the command.
            Some(own) => (own.above.len() + usize::from(!warp))
                .min(most.clamp(1, MAX_PROMPT_LINES)),
            None => 1,
        }
    }

    /// The shell's own prompt laid out for `columns`; read again only when it
    /// or the width changes.
    fn own_prompt(&self, columns: usize) -> Option<std::rc::Rc<shell_prompt::Prompt>> {
        let raw = self.shell_ps.as_deref()?;
        let mut cache = self.prompt_cache.borrow_mut();
        match &*cache {
            Some((of, wide, prompt)) if of == raw && *wide == columns => Some(prompt.clone()),
            _ => {
                let prompt = std::rc::Rc::new(shell_prompt::layout(raw, columns));
                *cache = Some((raw.to_owned(), columns, prompt.clone()));
                Some(prompt)
            },
        }
    }

    /// Air between the context line and the command, in rows. The lines of the
    /// shell's own prompt stay together, as frames drawn around them need.
    fn prompt_air(&self) -> f32 {
        if self.shell_ps.is_none() && self.prompt_above() > 0 { 0.2 } else { 0. }
    }

    pub fn set_input_centered(&mut self, centered: bool) {
        self.input_centered = centered;
        save_setting("input_position", if centered { "center" } else { "bottom" });
        self.redraw_all();
    }

    /// Open the settings on a page, or close them if it is already showing.
    /// Whether the settings tab is the one on screen.
    pub fn settings_active(&self) -> bool {
        self.settings_shown && self.settings.is_some()
    }

    /// Show the settings tab at `page`; asking for the page on screen closes it.
    pub fn toggle_settings_page(&mut self, page: settings_panel::Page) {
        if self.settings_active() && self.settings.as_ref().is_some_and(|p| p.page == page) {
            return self.close_settings();
        }
        self.settings = Some(settings_panel::SettingsPanel::on(page));
        self.anim.start(anim::Motion::Page);
        self.show_settings();
    }

    /// Open the settings tab, come back to it, or close it when on screen.
    pub fn toggle_settings(&mut self) {
        if self.settings_active() {
            return self.close_settings();
        }
        self.settings.get_or_insert_with(Default::default);
        self.show_settings();
    }

    /// There is only ever one settings tab.
    pub fn show_settings(&mut self) {
        if !self.settings_shown {
            self.anim.start(anim::Motion::Page);
        }
        self.settings_shown = true;
        self.shell_menu = None;
        self.redraw_all();
    }

    /// Leave the settings tab open behind another one.
    pub fn hide_settings(&mut self) {
        if std::mem::take(&mut self.settings_shown) {
            self.redraw_all();
        }
    }

    pub fn close_settings(&mut self) {
        self.settings = None;
        self.settings_shown = false;
        self.redraw_all();
    }

    /// The block under a window position.
    pub fn block_at(&self, spans: &[BlockSpan], x: usize, y: usize) -> Option<BlockSpan> {
        let size = self.size_info;
        let y = y as f32 - size.padding_y();
        let grid = size.screen_lines() as f32 * size.cell_height();
        if y < 0. || y > grid + 0.15 * size.cell_height() || (x as f32) < size.sidebar() {
            return None;
        }
        // A block reaches half a row beyond its text on both sides.
        let row = y / size.cell_height();
        spans
            .iter()
            .find(|span| {
                let first = span.header.as_ref().map_or(span.start, |header| header.line);
                row >= first as f32 - 0.5 && row < span.end as f32 + 1.5
            })
            .cloned()
    }

    /// Note where the pointer is; `true` when the tab bar must be redrawn.
    pub fn hover_tabs(&mut self, x: usize, y: usize) -> bool {
        let over = self
            .tab_geometry()
            .close
            .iter()
            .position(|area| area.contains(x as f32, y as f32));
        let corner = self.tab_geometry().toggle.contains(x as f32, y as f32);
        let changed = over != self.hovered_close
            || (corner != self.hovered_corner && self.corner_leaves());
        self.hovered_close = over;
        self.hovered_corner = corner;
        changed
    }

    /// Whether the button which brings hidden tabs back stays out of sight, as
    /// a full-screen program has the whole window. The pointer brings it back.
    fn corner_leaves(&self) -> bool {
        self.tab_layout == tabs::TabLayout::Hidden && self.last_alt_screen
    }

    /// The part of the window the settings page covers.
    fn settings_area(&self) -> tabs::Area {
        let size = self.size_info;
        let (x, y) = match self.tab_layout {
            tabs::TabLayout::Top => (0., tabs::bar_height(size.cell_height())),
            tabs::TabLayout::Side => (size.sidebar(), 0.),
            tabs::TabLayout::Hidden => (0., 0.),
        };
        tabs::Area { x, y, width: size.width() - x, height: size.height() - y }
    }

    fn redraw_all(&mut self) {
        self.damage_tracker.frame().mark_fully_damaged();
        self.damage_tracker.next_frame().mark_fully_damaged();
        self.pending_update.dirty = true;
    }

    fn remember_background(&mut self, name: String) {
        if !matches!(name.as_str(), "none" | "aurora" | "dusk") {
            self.custom_image = Some(name.clone());
        }
        self.background_name = name;
    }

    /// Carry out a key or click meant for the settings panel.
    pub fn settings_input(&mut self, input: settings_panel::PanelInput, config: &UiConfig) {
        use settings_panel::{Effect, PanelInput};
        // Keys bring the chosen row back into view; a click uses what is shown.
        if let (Some(panel), PanelInput::Key(_)) = (&mut self.settings, &input) {
            panel.wheeled = false;
        }
        let Some(layout) = self.settings_layout() else { return };
        // What typing starts from on the chosen row.
        let initial = self
            .settings
            .as_ref()
            .and_then(|panel| layout.rows.get(panel.selected))
            .and_then(|entry| match &entry.control {
                settings_panel::Control::Field { value, .. } => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let Some(panel) = &mut self.settings else { return };
        let before = panel.page;
        let effect = match input {
            PanelInput::Key(key) => panel.key(key, &initial),
            PanelInput::Click(x, y) => panel.click(&layout, x as f32, y as f32),
        };
        if panel.page != before {
            self.anim.start(anim::Motion::Page);
        }
        match effect {
            Effect::None => (),
            Effect::Close => self.close_settings(),
            Effect::Change(row, step) => self.change_setting(row, step, config),
            Effect::Set(row, value) => self.set_choice(row, value, config),
            Effect::Apply(row, item, text) => self.apply_text(row, item, &text, config),
            Effect::Reset(row) => self.reset_setting(row, config),
        }
        // The chosen row stays in view, wherever it went.
        let first = self.settings_layout().map(|layout| layout.first);
        if let (Some(panel), Some(first)) = (&mut self.settings, first) {
            panel.scroll = first;
        }
        self.redraw_all();
    }

    /// Use what was typed on a settings row.
    fn apply_text(
        &mut self,
        row: settings_panel::Row,
        item: usize,
        text: &str,
        config: &UiConfig,
    ) {
        use settings_panel::Row;
        let message = match row {
            Row::ImagePath if self.set_background(text) => "Image loaded".into(),
            Row::ImagePath => "Could not load that file. Use a PNG or JPEG.".into(),
            Row::Number(field) => match text.parse() {
                Ok(value) => {
                    self.set_shape(field, value);
                    let used = field.show(shape::current().get(field));
                    format!("{} set to {used}", field.label())
                },
                Err(_) => "That number is too large".into(),
            },
            Row::Colors => match theme::parse_color(text) {
                Some(color) => {
                    let saved = theme::set_color(&self.theme, item, color);
                    self.use_theme(saved, "Colour saved", config)
                },
                None => "Type six hex digits, like #1e1e2e".into(),
            },
            Row::ThemeName => match theme::rename(&self.theme, text) {
                Ok(id) => {
                    self.set_theme(&id, config);
                    "Theme renamed".into()
                },
                Err(problem) => problem.into(),
            },
            Row::ThemeImport => match theme::import(text) {
                Ok(id) => {
                    self.set_theme(&id, config);
                    "Theme imported".into()
                },
                Err(problem) => problem.into(),
            },
            _ => return,
        };
        self.say(message);
    }

    /// A line at the foot of the settings page.
    fn say(&mut self, message: String) {
        if let Some(panel) = &mut self.settings {
            panel.message = Some(message);
        }
    }

    /// Switch to a theme which was just written, or report why it was not.
    fn use_theme(
        &mut self,
        saved: std::io::Result<String>,
        done: &str,
        config: &UiConfig,
    ) -> String {
        match saved {
            Ok(id) => {
                self.set_theme(&id, config);
                done.into()
            },
            Err(err) => format!("Could not save the theme: {err}"),
        }
    }

    /// The buttons of the theme editor: copy, and delete after a second press.
    fn theme_button(&mut self, index: usize, config: &UiConfig) {
        let confirm = self.settings.as_mut().is_some_and(|panel| {
            let confirmed = index == 1 && panel.confirm_delete;
            panel.confirm_delete = index == 1 && !confirmed;
            confirmed
        });
        let message = if index == 0 {
            let copy = theme::copy_of(&self.theme);
            self.use_theme(copy, "Copied. Click a colour to change it.", config)
        } else if !theme::is_custom(&self.theme) {
            if let Some(panel) = &mut self.settings {
                panel.confirm_delete = false;
            }
            "Only your own themes can be deleted".into()
        } else if !confirm {
            "Press Delete again to remove this theme".into()
        } else {
            match theme::delete(&self.theme) {
                Ok(()) => {
                    let next = match theme::find(&self.theme) {
                        Some(theme) => theme.id,
                        None => theme::INITIAL,
                    };
                    self.set_theme(next, config);
                    "Theme deleted".into()
                },
                Err(err) => format!("Could not delete the theme: {err}"),
            }
        };
        self.say(message);
    }

    fn set_shape(&mut self, field: shape::Field, value: u32) {
        shape::set(field, value);
        // Margins, paddings and the input's height all move the grid.
        self.resize_next_frame();
    }

    /// Take the value at `index` among what a row offers.
    fn set_choice(&mut self, row: settings_panel::Row, index: usize, config: &UiConfig) {
        use settings_panel::{Control, Row};
        if row == Row::Density {
            if let Some((_, values)) = shape::DENSITIES.get(index) {
                for (field, value) in shape::DENSITY_FIELDS.into_iter().zip(*values) {
                    self.set_shape(field, value);
                }
            }
        } else if row == Row::ThemeActions {
            self.theme_button(index, config);
        } else if row == Row::Theme {
            if let Some(theme) = theme::all().get(index) {
                self.set_theme(theme.id, config);
            }
        } else if let Control::Choices { current, .. } = self.setting_control(row) {
            if index != current {
                self.change_setting(row, index as i32 - current as i32, config);
            }
        }
    }

    fn setting_control(&self, row: settings_panel::Row) -> settings_panel::Control {
        use settings_panel::{Control, Row};
        let choices = |all: &[&str], current: &str| Control::Choices {
            options: all.iter().map(|name| title(name)).collect(),
            current: all.iter().position(|name| *name == current).unwrap_or(0),
        };
        if let Some(switch) = switch_of(row) {
            return Control::Switch(switch.get());
        }
        match row {
            // Numbers changed by hand are none of the presets.
            Row::Density => Control::Choices {
                options: shape::DENSITIES.iter().map(|(name, _)| title(name)).collect(),
                current: shape::density().unwrap_or(usize::MAX),
            },
            Row::Theme => Control::Themes {
                names: theme::all().iter().map(|t| t.name.to_string()).collect(),
                current: theme::all().iter().position(|t| t.id == self.theme),
                scroll: self.settings.as_ref().and_then(|panel| panel.theme_scroll),
            },
            Row::BlockStyle => choices(
                &BlockStyle::NAMES.map(|s| s.0),
                self.command_input.block_style.name(),
            ),
            Row::Number(field) => Control::Stepper(field.show(shape::current().get(field))),
            // Built-in themes cannot be deleted.
            Row::ThemeActions if theme::is_custom(&self.theme) => {
                Control::Buttons(vec!["New copy".into(), "Delete".into()])
            },
            Row::ThemeActions => Control::Buttons(vec!["New copy".into()]),
            Row::ThemeName => Control::Field {
                value: theme::find(&self.theme).map(|t| t.name.to_string()).unwrap_or_default(),
                placeholder: "Theme name".into(),
            },
            Row::Colors => {
                let look = theme::find(&self.theme).or_else(|| theme::find(theme::INITIAL));
                Control::Swatches(
                    (0..theme::SLOTS.len())
                        .map(|slot| format!("#{:06x}", look.map_or(0, |t| t.color(slot))))
                        .collect(),
                )
            },
            Row::ThemeImport => Control::Field {
                value: String::new(),
                placeholder: "Click to type the path of a theme file".into(),
            },
            Row::Tabs => choices(&["top", "side", "hidden"], self.tab_layout.name()),
            Row::InputPosition => choices(
                &["center", "bottom"],
                if self.input_centered { "center" } else { "bottom" },
            ),
            Row::Prompt if std::env::var_os("NESTTERM_PROMPT").is_none() => {
                let mode = alacritty_terminal::settings::prompt_mode();
                let mut control = choices(&["nestterm", "starship", "shell"], &mode);
                if let Control::Choices { options, .. } = &mut control {
                    *options = vec!["NestTerm".into(), "Starship".into(), "My shell".into()];
                }
                control
            },
            Row::Background => {
                let mut names = vec!["none", "aurora", "dusk"];
                if self.custom_image.is_some() {
                    names.push("my image");
                }
                let current = match self.background_name.as_str() {
                    name @ ("none" | "aurora" | "dusk") => name,
                    _ => "my image",
                };
                choices(&names, current)
            },
            Row::Animations => choices(&anim::Speed::NAMES, self.anim.speed.name()),
            Row::ImagePath => Control::Field {
                value: self.custom_image.clone().unwrap_or_default(),
                placeholder: "Click to type a path".into(),
            },
            _ => Control::Stepper(self.setting_value(row)),
        }
    }

    fn settings_layout(&self) -> Option<settings_panel::Layout> {
        self.settings_layout_at(true)
    }

    /// `follow` brings the chosen row into view; the wheel may leave it.
    fn settings_layout_at(&self, follow: bool) -> Option<settings_panel::Layout> {
        let panel = self.settings.as_ref()?;
        let entries = panel
            .rows()
            .into_iter()
            .map(|row| settings_panel::Entry {
                row,
                control: self.setting_control(row),
                changed: self.setting_changed(row),
            })
            .collect();
        // A sample beside the results of a search would be out of place.
        let page =
            if panel.query.is_empty() { panel.page } else { settings_panel::Page::Completion };
        let follow = (follow && !panel.wheeled).then_some(panel.selected);
        let area = self.settings_area();
        let size = &self.size_info;
        let mut layout =
            settings_panel::Layout::new(size, area, page, entries, panel.scroll, follow);
        // The button which brings hidden tabs back has the corner.
        if self.tab_layout == tabs::TabLayout::Hidden {
            layout.close.x -= self.tab_geometry().toggle.width;
        }
        Some(layout)
    }

    /// Whether a setting is not what it was at first.
    fn setting_changed(&self, row: settings_panel::Row) -> bool {
        use settings_panel::Row;
        if let Some(switch) = switch_of(row) {
            return !switch.is_default();
        }
        match row {
            Row::Number(field) => shape::current().get(field) != field.default_value(),
            Row::InputStyle => self.command_input.prompt_style != PromptStyle::Warp,
            Row::BlockStyle => self.command_input.block_style != BlockStyle::Flat,
            Row::Tabs => self.tab_layout != tabs::TabLayout::Top,
            Row::InputPosition => !self.input_centered,
            Row::Animations => self.anim.speed != anim::Speed::Normal,
            Row::Background => self.background_name != "none",
            Row::Strength => (self.background_opacity - 0.35).abs() > 0.01,
            Row::Density => shape::density() != Some(1),
            _ => false,
        }
    }

    fn reset_setting(&mut self, row: settings_panel::Row, config: &UiConfig) {
        use settings_panel::Row;
        if !self.setting_changed(row) {
            return;
        }
        match row {
            Row::Number(field) => self.set_shape(field, field.default_value()),
            Row::InputStyle => {
                self.command_input.prompt_style = PromptStyle::Warp;
                self.save_styles();
            },
            Row::BlockStyle => {
                self.command_input.block_style = BlockStyle::Flat;
                self.save_styles();
            },
            Row::Tabs => self.set_tab_layout(tabs::TabLayout::Top),
            Row::Animations => {
                self.anim.speed = anim::Speed::Normal;
                save_setting("animations", "normal");
            },
            Row::Background => _ = self.set_background("none"),
            Row::Strength => self.fade_background(0.35 - self.background_opacity),
            Row::Density => self.set_choice(row, 1, config),
            // These have two values, and this is the other one.
            _ => self.change_setting(row, 1, config),
        }
        self.say(format!("{} is back to its first value", row.label()));
    }

    pub fn change_setting(&mut self, row: settings_panel::Row, step: i32, config: &UiConfig) {
        use settings_panel::Row;
        // Stepping with the arrows keeps the chosen theme in view.
        if let (Row::Theme, Some(panel)) = (row, &mut self.settings) {
            panel.theme_scroll = None;
        }
        match row {
            Row::Theme => {
                let ids: Vec<&str> = std::iter::once(theme::DEFAULT)
                    .chain(theme::all().iter().map(|t| t.id))
                    .collect();
                let current = self.theme.clone();
                let id = cycle(&ids, &current.as_str(), step);
                self.set_theme(id, config);
            },
            Row::Prompt => {
                let mode = alacritty_terminal::settings::prompt_mode();
                let modes = ["nestterm", "starship", "shell"];
                save_setting("prompt", cycle(&modes, &mode.as_str(), step));
            },
            Row::InputStyle => {
                let styles = PromptStyle::NAMES.map(|s| s.1);
                self.command_input.prompt_style =
                    cycle(&styles, &self.command_input.prompt_style, step);
                self.save_styles();
            },
            Row::BlockStyle => {
                let styles = BlockStyle::NAMES.map(|s| s.1);
                self.command_input.block_style =
                    cycle(&styles, &self.command_input.block_style, step);
                self.save_styles();
            },
            Row::Number(field) => {
                let value = field.stepped(shape::current().get(field), step);
                self.set_shape(field, value);
            },
            Row::Animations => {
                let next = cycle(&anim::Speed::NAMES, &self.anim.speed.name(), step);
                self.anim.speed = anim::Speed::parse(next).unwrap_or_default();
                save_setting("animations", next);
                // Show what the new speed looks like.
                self.anim.start(anim::Motion::Page);
                self.pending_update.dirty = true;
            },
            Row::Tabs => {
                use tabs::TabLayout::{Hidden, Side, Top};
                self.set_tab_layout(cycle(&[Top, Side, Hidden], &self.tab_layout, step));
            },
            Row::SidebarWidth => {
                let size = self.size_info;
                let cw = size.cell_width();
                // Start from the width on screen, which may be clamped.
                let now = tabs::side_width(cw, size.width(), self.tab_columns) / cw;
                let width = tabs::side_width(cw, size.width(), now + 2. * step as f32);
                self.tab_columns = width / cw;
                save_setting("tab_width", &format!("{:.2}", self.tab_columns));
                self.resize_next_frame();
            },
            Row::Background => {
                let mut names = vec!["none".to_string(), "aurora".into(), "dusk".into()];
                names.extend(self.custom_image.clone());
                let next = cycle(&names, &self.background_name, step);
                if !self.set_background(&next) {
                    // The file has gone; forget it.
                    self.custom_image = None;
                    self.set_background("none");
                }
            },
            Row::Strength => self.fade_background(0.05 * step as f32),
            Row::InputPosition => self.set_input_centered(!self.input_centered),
            Row::Density => {
                let now = shape::density().unwrap_or(1) as i32;
                let next = (now + step).rem_euclid(shape::DENSITIES.len() as i32);
                self.set_choice(row, next as usize, config);
            },
            Row::AutoMenu
            | Row::ShellHistory
            | Row::AskHelp
            | Row::Ghost
            | Row::HiddenFiles
            | Row::FollowSystem => {
                let Some(switch) = switch_of(row) else { return };
                switch.set(!switch.get());
                match row {
                    Row::ShellHistory => self.command_input.history = loaded_history(),
                    Row::AskHelp => forget_options(),
                    // What is chosen now becomes the choice for its mode.
                    Row::FollowSystem if switch.get() => {
                        let id = self.theme.clone();
                        self.set_theme(&id, config);
                        self.ask_system = true;
                    },
                    _ => (),
                }
            },
            Row::ImagePath
            | Row::ThemeActions
            | Row::ThemeName
            | Row::Colors
            | Row::ThemeImport => (),
        }
    }

    fn setting_value(&self, row: settings_panel::Row) -> String {
        use settings_panel::Row;
        match row {
            Row::InputStyle => title(self.command_input.prompt_style.name()),
            Row::SidebarWidth => {
                let size = self.size_info;
                let width = tabs::side_width(size.cell_width(), size.width(), self.tab_columns);
                format!("{} columns", (width / size.cell_width()).round())
            },
            Row::Strength => format!("{:.0}%", self.background_opacity * 100.),
            Row::Prompt => "Set by NESTTERM_PROMPT".into(),
            _ => String::new(),
        }
    }

    /// The settings tab's page.
    fn draw_settings(&mut self) {
        use settings_panel::{Control, Page};
        let Some(layout) = self.settings_layout() else { return };
        let Some(panel) = &self.settings else { return };
        let (page, selected) = (panel.page, panel.selected);
        let (editing, message) = (panel.editing.clone(), panel.message.clone());
        let (item, confirm_delete) = (panel.item, panel.confirm_delete);
        let (searching, query) = (panel.searching, panel.query.clone());
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let surface = mix(bg, fg, 0.055);
        let side_bg = mix(bg, fg, 0.025);
        let line = scale.max(1.);

        let mut rects = Vec::new();
        let fill = |rects: &mut Vec<RenderRect>, a: tabs::Area, color, radius: f32| {
            rects.push(RenderRect::rounded(a.x, a.y, a.width, a.height, color, 1., radius));
        };
        // A rounded box with a fine outline.
        let boxed = |rects: &mut Vec<RenderRect>, a: tabs::Area, edge, inside, radius: f32| {
            fill(rects, a, edge, radius);
            let inner = tabs::Area {
                x: a.x + line,
                y: a.y + line,
                width: a.width - 2. * line,
                height: a.height - 2. * line,
            };
            fill(rects, inner, inside, radius - line);
        };
        let mut texts: Vec<(String, f32, f32, crate::display::color::Rgb)> = Vec::new();
        let fit = |text: &str, width: f32| design::fit_px(text, width, cw);

        // The page replaces the terminal.
        let p = layout.panel;
        let unit = layout.unit;
        fill(&mut rects, p, surface, 0.);
        let list = tabs::Area { width: layout.nav_width, ..p };
        fill(&mut rects, list, side_bg, 0.);
        let rule = tabs::Area { x: list.x + list.width, width: line, ..list };
        fill(&mut rects, rule, mix(bg, fg, 0.12), 0.);
        texts.push(("Settings".into(), p.x + 2.5 * cw, p.y + 1.4 * unit, fg));
        let a = layout.search;
        let edge = if searching { ui.accent } else { mix(side_bg, fg, 0.14) };
        boxed(&mut rects, a, edge, mix(side_bg, fg, 0.05), 9. * scale);
        let icon = (0.75 * ch).floor();
        let at = (a.x + cw, a.y + (a.height - icon) / 2., icon);
        icons::draw(&mut rects, icons::Icon::Search, at, ui.muted, side_bg);
        let room = ((a.width - 4.5 * cw) / cw).max(1.) as usize;
        let (text, shade) = if searching {
            (format!("{}▏", design::fit_end(&query, room - 1)), fg)
        } else {
            (design::fit("Search", room), ui.muted)
        };
        texts.push((text, a.x + 3.5 * cw, a.y + (a.height - ch) / 2., shade));

        let icon_side = (0.75 * ch).floor();
        for &(entry, a) in &layout.nav {
            let active = entry == page && query.is_empty();
            let back = if active { mix(side_bg, ui.accent, 0.22) } else { side_bg };
            if active {
                fill(&mut rects, a, back, 9. * scale);
            }
            let icon = match entry {
                Page::Appearance => icons::Icon::Palette,
                Page::Input => icons::Icon::Command,
                Page::Completion => icons::Icon::Option,
                Page::Layout => icons::Icon::Tabs,
                Page::Shortcuts => icons::Icon::Keyboard,
            };
            let at = (a.x + cw, a.y + (a.height - icon_side) / 2., icon_side);
            let color = if active { ui.accent } else { ui.muted };
            icons::draw(&mut rects, icon, at, color, back);
            let label = fit(entry.label(), a.width - 3.5 * cw);
            let shade = if active { fg } else { ui.muted };
            texts.push((label, a.x + 3.5 * cw, a.y + (a.height - ch) / 2., shade));
        }

        let close = layout.close;
        boxed(&mut rects, close, mix(surface, fg, 0.14), mix(surface, fg, 0.05), 8. * scale);
        let side = (0.7 * ch).floor();
        let at = (close.x + (close.width - side) / 2., close.y + (close.height - side) / 2., side);
        icons::draw(&mut rects, icons::Icon::Close, at, ui.muted, surface);
        let (content_x, content_w) = layout.column;
        let (heading, about) = match layout.rows.len() {
            _ if query.is_empty() => (page.label().to_string(), page.about().to_string()),
            0 => ("No settings found".into(), format!("Nothing matches “{query}”")),
            1 => ("1 setting".into(), format!("Matching “{query}”")),
            count => (format!("{count} settings"), format!("Matching “{query}”")),
        };
        texts.push((heading, content_x, p.y + unit, fg));
        let about = fit(&about, close.x - content_x - cw);
        texts.push((about, content_x, p.y + unit + ch, ui.muted));

        if let Some((track, thumb)) = layout.scrollbar {
            fill(&mut rects, track, mix(surface, fg, 0.05), track.width / 2.);
            fill(&mut rects, thumb, mix(surface, fg, 0.25), track.width / 2.);
        }
        if let Some(area) = layout.preview {
            self.draw_sample(page, area, &mut rects, &mut texts);
        }
        let card = mix(surface, fg, 0.03);
        for (i, entry) in layout.rows.iter().enumerate() {
            if entry.area.height == 0. {
                continue;
            }
            let active = i == selected;
            let a = entry.area;
            let back = if active { mix(card, ui.accent, 0.08) } else { card };
            let edge = if active { mix(card, ui.accent, 0.5) } else { mix(surface, fg, 0.09) };
            boxed(&mut rects, a, edge, back, 12. * scale);
            let (x, y) = entry.label;
            let themes = matches!(entry.control, Control::Themes { .. } | Control::Swatches(_));
            // The label stops where the control starts.
            let limit = match entry.parts.first() {
                Some(part) if !themes => entry.reset.map_or(part.x, |reset| reset.x) - cw,
                _ => a.x + a.width - cw,
            };
            let title_color = if active { fg } else { mix(back, fg, 0.88) };
            let help = entry.row.hint();
            if themes {
                texts.push((fit(entry.row.label(), limit - x), x, y, title_color));
            } else if a.height >= 2. * ch && !help.is_empty() {
                let y = a.y + (a.height - 2. * ch) / 2.;
                texts.push((fit(entry.row.label(), limit - x), x, y, title_color));
                texts.push((fit(help, limit - x), x, y + ch, mix(back, ui.muted, 0.75)));
            } else {
                let y = a.y + (a.height - ch) / 2.;
                texts.push((fit(entry.row.label(), limit - x), x, y, title_color));
            }
            let surface = back;
            let well = mix(surface, fg, 0.07);
            if let Some(a) = entry.reset {
                fill(&mut rects, a, mix(surface, fg, 0.06), a.width / 2.);
                let side = (0.65 * ch).floor();
                let at = (a.x + (a.width - side) / 2., a.y + (a.height - side) / 2., side);
                icons::draw(&mut rects, icons::Icon::Rerun, at, ui.muted, surface);
            }
            match &entry.control {
                Control::Switch(on) => {
                    let Some(&part) = entry.parts.first() else { continue };
                    let round = part.height / 2.;
                    let track = if *on { ui.accent } else { mix(surface, fg, 0.22) };
                    fill(&mut rects, part, track, round);
                    let inset = 3. * scale;
                    let side = part.height - 2. * inset;
                    let x = if *on { part.x + part.width - side - inset } else { part.x + inset };
                    let knob = tabs::Area { x, y: part.y + inset, width: side, height: side };
                    fill(&mut rects, knob, design::WHITE, side / 2.);
                },
                Control::Themes { names, current, .. } => {
                    if entry.parts.iter().any(|part| part.height == 0.) {
                        let note = format!("{} themes · scroll for more", names.len());
                        let wide = note.chars().count() as f32 * cw;
                        let x = entry.area.x + entry.area.width - wide - 1.5 * cw;
                        texts.push((note, x, entry.label.1, ui.muted));
                    }
                    for (n, (name, &card)) in names.iter().zip(&entry.parts).enumerate() {
                        let Some(look) = theme::all().get(n) else { continue };
                        if card.height == 0. {
                            continue;
                        }
                        let preview = look.preview();
                        let chosen = *current == Some(n);
                        let edge = if chosen {
                            ui.accent
                        } else {
                            mix(preview.background, preview.foreground, 0.18)
                        };
                        if chosen {
                            let ring = tabs::Area {
                                x: card.x - 2. * scale,
                                y: card.y - 2. * scale,
                                width: card.width + 4. * scale,
                                height: card.height + 4. * scale,
                            };
                            fill(&mut rects, ring, ui.accent, 11. * scale);
                        }
                        boxed(&mut rects, card, edge, preview.background, 9. * scale);
                        let dot = (0.5 * ch).floor();
                        let dot_y = card.y + (card.height - dot) / 2.;
                        let step = dot + 3. * scale;
                        let spare = card.width - (name.chars().count() as f32 + 1.5) * cw;
                        let dots = ((spare / step).max(0.) as usize).min(3);
                        for (k, color) in preview.dots.into_iter().take(dots).enumerate() {
                            let x = card.x + card.width - (dots - k) as f32 * step;
                            let area = tabs::Area {
                                x: x - 4. * scale,
                                y: dot_y,
                                width: dot,
                                height: dot,
                            };
                            fill(&mut rects, area, color, dot / 2.);
                        }
                        let room = card.width - 1.5 * cw - dots as f32 * step;
                        texts.push((
                            fit(name, room),
                            card.x + cw,
                            card.y + (card.height - ch) / 2.,
                            preview.foreground,
                        ));
                    }
                },
                Control::Choices { options, current } => {
                    let Some(first) = entry.parts.first() else { continue };
                    let total: f32 = entry.parts.iter().map(|part| part.width).sum();
                    let track = tabs::Area { width: total, ..*first };
                    boxed(&mut rects, track, mix(surface, fg, 0.14), well, 10. * scale);
                    for (n, (option, &part)) in options.iter().zip(&entry.parts).enumerate() {
                        let chosen = n == *current;
                        if chosen {
                            let knob = tabs::Area {
                                x: part.x + 3. * scale,
                                y: part.y + 3. * scale,
                                width: part.width - 6. * scale,
                                height: part.height - 6. * scale,
                            };
                            fill(&mut rects, knob, mix(surface, ui.accent, 0.55), 8. * scale);
                        }
                        let text = fit(option, part.width);
                        let wide = text.chars().count() as f32 * cw;
                        texts.push((
                            text,
                            part.x + (part.width - wide) / 2.,
                            part.y + (part.height - ch) / 2.,
                            if chosen { fg } else { ui.muted },
                        ));
                    }
                },
                Control::Stepper(value) => {
                    let Some(&part) = entry.parts.first() else { continue };
                    boxed(&mut rects, part, mix(surface, fg, 0.14), well, 10. * scale);
                    let y = part.y + (part.height - ch) / 2.;
                    let arrow = if active { ui.accent } else { ui.muted };
                    let typed = editing.as_ref().filter(|_| active).map(|t| format!("{t}▏"));
                    let text = fit(typed.as_ref().unwrap_or(value), part.width - 8. * cw);
                    let wide = text.chars().count() as f32 * cw;
                    texts.push(("‹".into(), part.x + cw, y, arrow));
                    texts.push((text, part.x + (part.width - wide) / 2., y, fg));
                    texts.push(("›".into(), part.x + part.width - 2. * cw, y, arrow));
                },
                Control::Field { value, placeholder } => {
                    let Some(&part) = entry.parts.first() else { continue };
                    let typing = editing.as_ref().filter(|_| active);
                    let edge = if typing.is_some() { ui.accent } else { mix(surface, fg, 0.14) };
                    boxed(&mut rects, part, edge, well, 10. * scale);
                    let (value, color) = match typing {
                        Some(text) => (format!("{text}▏"), fg),
                        None if value.is_empty() => (placeholder.clone(), ui.muted),
                        None => (value.clone(), fg),
                    };
                    // Keep the end of a long path, where the typing is.
                    let room = ((part.width / cw) as usize).saturating_sub(2);
                    let skip = value.chars().count().saturating_sub(room);
                    let value: String = value.chars().skip(skip).collect();
                    texts.push((value, part.x + cw, part.y + (part.height - ch) / 2., color));
                },
                Control::Buttons(options) => {
                    for (n, (option, &part)) in options.iter().zip(&entry.parts).enumerate() {
                        let button = tabs::Area { width: part.width - cw / 2., ..part };
                        let armed = n == 1 && confirm_delete;
                        let edge = if armed {
                            ui.error
                        } else if active && n == item {
                            ui.accent
                        } else {
                            mix(surface, fg, 0.14)
                        };
                        boxed(&mut rects, button, edge, well, 10. * scale);
                        let text = fit(option, button.width);
                        let wide = text.chars().count() as f32 * cw;
                        texts.push((
                            text,
                            button.x + (button.width - wide) / 2.,
                            button.y + (button.height - ch) / 2.,
                            if armed { ui.error } else { fg },
                        ));
                    }
                },
                Control::Swatches(values) => {
                    for (n, (value, &card)) in values.iter().zip(&entry.parts).enumerate() {
                        let chosen = active && n == item;
                        let edge = if chosen { ui.accent } else { mix(surface, fg, 0.14) };
                        boxed(&mut rects, card, edge, well, 9. * scale);
                        let side = (card.height - 10. * scale).max(4. * scale);
                        let chip = tabs::Area {
                            x: card.x + 5. * scale,
                            y: card.y + (card.height - side) / 2.,
                            width: side,
                            height: side,
                        };
                        let color = theme::parse_color(value).unwrap_or(0);
                        let [_, r, g, b] = color.to_be_bytes();
                        let color = crate::display::color::Rgb::new(r, g, b);
                        boxed(&mut rects, chip, mix(surface, fg, 0.3), color, 6. * scale);
                        let x = chip.x + side + cw / 2.;
                        let y = card.y + (card.height - ch) / 2.;
                        let room = card.x + card.width - x - cw / 2.;
                        // Narrow cards show the name, and the code once chosen.
                        let name = theme::SLOTS[n];
                        let (text, shade) = match &editing {
                            Some(text) if chosen => (format!("{text}▏"), fg),
                            _ => {
                                // All cards alike: with codes only where every one fits.
                                let longest = theme::SLOTS.iter().map(|s| s.len()).max();
                                let both = longest.unwrap_or(0) + 1 + value.len();
                                if both as f32 * cw <= room {
                                    (format!("{name} {value}"), fg)
                                } else if chosen {
                                    (value.clone(), fg)
                                } else {
                                    (name.to_string(), fg)
                                }
                            },
                        };
                        texts.push((fit(&text, room), x, y, shade));
                    }
                },
            }
        }

        if page == Page::Shortcuts {
            let list = settings_panel::shortcuts();
            let top = p.y + 4. * unit;
            let step = ((p.height - 7. * unit) / list.len() as f32).min(2.3 * unit);
            for (i, (keys, what)) in list.into_iter().enumerate() {
                let y = top + i as f32 * step;
                let row = tabs::Area {
                    x: content_x,
                    y,
                    width: content_w,
                    height: step - 3. * scale,
                };
                boxed(&mut rects, row, mix(surface, fg, 0.09), mix(surface, fg, 0.03), 9. * scale);
                let text_y = y + (row.height - ch) / 2.;
                texts.push((fit(what, content_w - 28. * cw), content_x + 1.5 * cw, text_y, fg));
                let wide = (keys.chars().count() + 2) as f32 * cw;
                let x = content_x + content_w - wide - 1.5 * cw;
                let cap = tabs::Area {
                    x,
                    y: text_y - scale,
                    width: wide,
                    height: ch + 2. * scale,
                };
                boxed(&mut rects, cap, mix(surface, fg, 0.2), mix(surface, fg, 0.08), 6. * scale);
                texts.push((keys, x + cw, text_y, fg));
            }
        }

        let (hint, color) = match message {
            Some(message) => (message, ui.accent),
            None if searching => {
                ("↑↓ move  ←→ change  Esc back to the page".into(), ui.muted)
            },
            None => {
                let keys = "↑↓ move  ←→ change  Delete reset  Type to search  Esc close";
                (keys.into(), ui.muted)
            },
        };
        let hint = fit(&hint, content_w);
        texts.push((hint, content_x, p.y + p.height - 1.5 * ch, color));

        // The page's contents rise into place over its background.
        let shown = self.anim.progress(anim::Motion::Page);
        let drop = (1. - shown) * 18. * scale;
        for rect in rects.iter_mut().skip(1) {
            rect.alpha *= shown;
            rect.y += drop;
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y, color) in texts {
            self.draw_text_at(&text, x, y + drop, mix(surface, color, shown));
        }
        self.renderer.resize(&self.size_info);
    }

    /// Text at a pixel position. The caller restores the renderer's size.
    /// How blocks or the input look with the sizes chosen now.
    fn draw_sample(
        &self,
        page: settings_panel::Page,
        area: tabs::Area,
        rects: &mut Vec<RenderRect>,
        texts: &mut Vec<(String, f32, f32, crate::display::color::Rgb)>,
    ) {
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (self.size_info.cell_width(), self.size_info.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        design::outlined(rects, area, bg, mix(bg, fg, 0.14), 12. * scale, scale);
        let shape = shape::current();
        let margin = shape.px(shape::Field::Margin, scale);
        let side = shape.px(shape::Field::SidePadding, scale);
        let x = area.x + side.max(margin + cw);
        let green = self.colors[NamedColor::Green];

        if page == settings_panel::Page::Input {
            let padding = shape.get(shape::Field::InputPadding) as f32;
            let height = ((1.9 + 2. * padding) * ch).min(area.height - 12. * scale);
            let card = tabs::Area {
                x: area.x + margin.max(6. * scale),
                y: area.y + (area.height - height) / 2.,
                width: area.width - 2. * margin.max(6. * scale),
                height,
            };
            let ring = 3. * scale;
            let radius = shape.px(shape::Field::InputRadius, scale);
            let glow = tabs::Area {
                x: card.x - ring,
                y: card.y - ring,
                width: card.width + 2. * ring,
                height: card.height + 2. * ring,
            };
            design::fill(rects, glow, mix(bg, ui.accent, 0.15), radius + ring);
            design::outlined(rects, card, mix(bg, fg, 0.045), mix(bg, ui.accent, 0.6), radius, scale);
            let y = card.y + (card.height - ch) / 2.;
            texts.push((self.command_input.prompt_style.symbol().into(), x, y, ui.accent));
            texts.push(("git".into(), x + 2. * cw, y, green));
            texts.push(("status".into(), x + 6. * cw, y, self.colors[NamedColor::BrightBlue]));
            texts.push((" --short".into(), x + 12. * cw, y, mix(bg, fg, 0.38)));
            return;
        }

        // Real blocks, drawn on a grid of the sample's own.
        let gap = i32::from(shape.gap_rows(ch, scale));
        let mut size = self.size_info;
        size.sidebar = area.x;
        size.width = area.x + area.width;
        size.padding_top = area.y + 0.9 * ch;
        size.screen_lines = ((area.height - 1.4 * ch) / ch) as usize;
        let block = |line: i32, exit: i32| BlockSpan {
            gap: if line == 0 { 0 } else { gap as u8 },
            id: line as u64 + 1,
            header: Some(alacritty_terminal::term::blocks::BlockHeader {
                line,
                cwd: None,
                millis: None,
                branch: None,
            }),
            start: line + 1,
            header_rows: 1,
            end: line + 1,
            exit: Some(exit),
            header_len: 8,
            bookmarked: false,
            command: String::new(),
            folded: None,
        };
        let mut blocks = vec![(block(0, 0), "cargo build", "~/app"), (block(2 + gap, 1), "cargo test", "~/app")];
        blocks.retain(|(span, ..)| span.end < size.screen_lines as i32);
        let spans: Vec<BlockSpan> = blocks.iter().map(|(span, ..)| span.clone()).collect();
        rects.extend(block_rects(
            &spans,
            self.command_input.block_style,
            &size,
            scale,
            None,
            bg,
            fg,
            ui,
            1.,
            None,
            shape.padding_rows(ch, scale),
        ));
        for (span, command, folder) in blocks {
            let y = size.padding_top + (span.start - 1) as f32 * ch;
            texts.push((folder.into(), x, y, ui.muted));
            texts.push((command.into(), x, y + ch, fg));
            let (status, color) =
                if span.exit == Some(0) { ("1.20 s ✔", ui.muted) } else { ("✘ exit 1", ui.error) };
            let end = area.x + area.width - side.max(margin + cw);
            texts.push((status.into(), end - design::width(status) as f32 * cw, y, color));
        }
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

    /// Whether `x` is on the draggable edge of the side bar.
    pub fn on_tab_edge(&self, x: usize) -> bool {
        let grab = 4. * self.window.scale_factor as f32;
        self.tab_layout == tabs::TabLayout::Side
            && (x as f32 - self.size_info.sidebar()).abs() <= grab
    }

    pub fn start_tab_resize(&mut self, x: usize) -> bool {
        self.resizing_tabs = self.on_tab_edge(x);
        self.resizing_tabs
    }

    /// Follow the pointer; `false` when the edge is not held.
    pub fn drag_tab_edge(&mut self, x: usize) -> bool {
        if !self.resizing_tabs {
            return false;
        }
        let size = self.size_info;
        let width = tabs::side_width(size.cell_width(), size.width(), x as f32 / size.cell_width());
        if width != size.sidebar() {
            self.tab_columns = width / size.cell_width();
            self.resize_next_frame();
        }
        true
    }

    /// Let go of the edge and remember the width.
    /// The tab under the pointer while another one is held over it.
    pub fn drag_tab(&mut self, x: usize, y: usize) -> bool {
        if !self.tab_held || self.settings_active() {
            return false;
        }
        let shells = self.tabs.len() - usize::from(self.settings.is_some());
        let over = self.tab_geometry().tabs.iter().position(|tab| tab.contains(x as f32, y as f32));
        if let Some(index) = over.filter(|&index| index != self.active_tab && index < shells) {
            self.tab_request = Some(tabs::TabRequest::Move(index));
        }
        true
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

    pub fn end_tab_resize(&mut self) -> bool {
        self.tab_held = false;
        let held = std::mem::take(&mut self.resizing_tabs);
        if held {
            save_setting("tab_width", &format!("{:.2}", self.tab_columns));
        }
        held
    }

    /// Carry out a request which only changes how tabs look.
    pub fn apply_tab_layout(&mut self, request: tabs::TabRequest) {
        use tabs::TabLayout::{Hidden, Side, Top};
        let layout = match (request, self.tab_layout) {
            (tabs::TabRequest::ToggleHidden, Hidden) => self.shown_layout,
            (tabs::TabRequest::ToggleHidden, _) => Hidden,
            (tabs::TabRequest::ToggleSide, Side) => Top,
            (tabs::TabRequest::ToggleSide, _) => Side,
            _ => return,
        };
        self.set_tab_layout(layout);
    }

    /// Whether the running command should have the input's rows as well.
    fn wants_input_hidden(&self) -> bool {
        !self.shell_at_prompt
            && !self.command_input.palette_open
            && self.running_since.is_some_and(|since| since.elapsed() >= HIDE_INPUT_AFTER)
    }

    /// Recompute the layout once the delay after a command's start has passed.
    pub fn refresh_input_visibility(&mut self) {
        if self.wants_input_hidden() != self.input_hidden {
            self.resize_next_frame();
        }
    }

    fn resize_next_frame(&mut self) {
        let size = self.size_info;
        self.pending_update
            .set_dimensions(PhysicalSize::new(size.width() as u32, size.height() as u32));
    }

    pub fn save_styles(&mut self) {
        save_setting("style", self.command_input.prompt_style.name());
        save_setting("blocks", self.command_input.block_style.name());
        self.resize_next_frame();
    }

    /// Show `name` (see [`wallpaper::load`]) behind the terminal, or `none`.
    pub fn set_background(&mut self, name: &str) -> bool {
        if name.is_empty() {
            return false;
        }
        let name = wallpaper::resolve(name, self.shell_cwd.as_deref());
        if name == "none" {
            self.make_current();
            self.background = None;
        } else if !self.load_background(&name) {
            return false;
        }
        save_setting("background", &name);
        self.remember_background(name);
        self.pending_update.dirty = true;
        true
    }

    fn load_background(&mut self, name: &str) -> bool {
        let picture = match wallpaper::load(name) {
            Ok(picture) => picture,
            Err(err) => {
                log::warn!("Could not load background: {err}");
                return false;
            },
        };
        self.make_current();
        match self.renderer.load_image(picture.width, picture.height, &picture.pixels) {
            Ok(image) => self.background = Some(image),
            Err(err) => log::warn!("Could not draw background: {err}"),
        }
        self.background.is_some()
    }

    pub fn fade_background(&mut self, change: f32) {
        self.background_opacity = (self.background_opacity + change).clamp(0.05, 1.);
        save_setting("background_opacity", &format!("{:.2}", self.background_opacity));
        self.pending_update.dirty = true;
    }

    /// How solid panels are; they let a background picture through.
    fn panel_alpha(&self) -> f32 {
        if self.background.is_some() { 0.8 } else { 1. }
    }

    pub fn toggle_shell_menu(&mut self) {
        self.shell_menu = match self.shell_menu {
            Some(_) => None,
            None => {
                self.anim.start(anim::Motion::Menu);
                Some(shells::ShellMenu { shells: shells::installed(), selected: 0 })
            },
        };
        self.pending_update.dirty = true;
    }

    /// A click while the list is open: the shell under it, if any.
    pub fn shell_menu_click(&self, x: usize, y: usize) -> Option<usize> {
        let anchor = self.tab_geometry().shells?;
        let (_, rows) = self.shell_menu.as_ref()?.areas(anchor, &self.size_info);
        rows.iter().position(|row| row.contains(x as f32, y as f32))
    }

    /// The list of shells, over everything else.
    fn draw_shell_menu(&mut self) {
        let Some(menu) = self.shell_menu.clone() else { return };
        // Hiding the tabs takes the button, and the list, away.
        let Some(anchor) = self.tab_geometry().shells else { return };
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cell_w, cell_h) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let panel = mix(bg, fg, 0.09);
        let (card, rows) = menu.areas(anchor, &size);
        let line = scale.max(1.);

        let mut rects = vec![
            RenderRect::rounded(
                card.x,
                card.y,
                card.width,
                card.height,
                mix(panel, fg, 0.16),
                1.,
                shape::current().px(shape::Field::MenuRadius, scale),
            ),
            RenderRect::rounded(
                card.x + line,
                card.y + line,
                card.width - 2. * line,
                card.height - 2. * line,
                panel,
                1.,
                shape::current().px(shape::Field::MenuRadius, scale) - line,
            ),
        ];
        let mut labels = Vec::new();
        for (i, (path, row)) in menu.shells.iter().zip(rows).enumerate() {
            let back = if i == menu.selected { mix(panel, fg, 0.12) } else { panel };
            if i == menu.selected {
                rects.push(RenderRect::rounded(
                    row.x,
                    row.y,
                    row.width,
                    row.height,
                    back,
                    1.,
                    shape::current().px(shape::Field::MenuRadius, scale) * 0.6,
                ));
            }
            let side = (cell_h * 0.8).floor();
            let at = (row.x + cell_w, row.y + (row.height - side) / 2., side);
            icons::draw(&mut rects, icons::Icon::Terminal, at, ui.accent, back);
            let y = row.y + (row.height - cell_h) / 2.;
            let name = path.rsplit('/').next().unwrap_or(path).to_string();
            let col = name.chars().count() + 2;
            let x = row.x + 2. * cell_w + side;
            labels.push((name, x, y, fg));
            let room = (card.width / cell_w) as usize;
            let path: String = path.chars().take(room.saturating_sub(col + 6)).collect();
            labels.push((path, x + col as f32 * cell_w, y, ui.muted));
        }
        let shown = self.anim.progress(anim::Motion::Menu);
        let lift = (1. - shown) * -8. * scale;
        for rect in &mut rects {
            rect.alpha *= shown;
            rect.y += lift;
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y, color) in labels {
            self.draw_text_at(&text, x, y + lift, mix(panel, color, shown));
        }
        self.renderer.resize(&self.size_info);
    }

    fn tab_geometry(&self) -> tabs::Geometry {
        tabs::Geometry::scrolled(self.tab_layout, self.tabs.len(), &self.size_info, self.first_tab)
    }

    /// Scroll the side bar by `pixels` of wheel movement, when the pointer is
    /// over it; `false` leaves the wheel to the terminal.
    pub fn scroll_tabs(&mut self, x: usize, y: usize, pixels: f64) -> bool {
        if self.scroll_themes(x, y, pixels) {
            return true;
        }
        let over = self.tab_layout == tabs::TabLayout::Side
            && self.tab_geometry().bar.is_some_and(|bar| bar.contains(x as f32, y as f32));
        if !over {
            return false;
        }
        let row = 3.4 * self.size_info.cell_height();
        // A wheel notch is a line, and moves one tab; a touchpad moves freely.
        let line = f64::from(self.size_info.cell_height());
        self.tab_scroll_px +=
            if pixels.abs() == line { row * pixels.signum() as f32 } else { pixels as f32 };
        let steps = (self.tab_scroll_px / row).trunc();
        self.tab_scroll_px -= steps * row;
        let last = self.tabs.len().saturating_sub(tabs::side_capacity(&self.size_info));
        let first = (self.first_tab.min(last) as isize - steps as isize).clamp(0, last as isize);
        if first as usize != self.first_tab {
            self.first_tab = first as usize;
            self.hover_tabs(x, y);
            self.redraw_all();
        }
        true
    }

    /// The wheel over the theme cards moves through them.
    fn scroll_themes(&mut self, x: usize, y: usize, pixels: f64) -> bool {
        use settings_panel::Control;
        let Some(layout) = self.settings_layout() else { return false };
        let found = layout.rows.iter().find_map(|row| match &row.control {
            Control::Themes { names, current, scroll }
                if row.area.contains(x as f32, y as f32) =>
            {
                Some((names.len(), *current, *scroll))
            },
            _ => None,
        });
        let Some((count, current, scroll)) = found else {
            return self.scroll_settings(&layout, x, y, pixels);
        };

        let per_line =
            settings_panel::themes_per_line(layout.column.1, self.size_info.cell_width());
        let (first, lines) = settings_panel::theme_window(count, per_line, current, scroll);
        // A wheel notch moves one line of cards; a touchpad accumulates.
        let line = f64::from(self.size_info.cell_height());
        let row = 2.4 * layout.unit;
        self.tab_scroll_px +=
            if pixels.abs() == line { row * pixels.signum() as f32 } else { pixels as f32 };
        let steps = (self.tab_scroll_px / row).trunc();
        self.tab_scroll_px -= steps * row;
        let next = (first as isize - steps as isize).clamp(0, lines as isize) as usize;
        let (next, _) = settings_panel::theme_window(count, per_line, current, Some(next));
        if let Some(panel) = &mut self.settings {
            panel.theme_scroll = Some(next);
        }
        self.redraw_all();
        true
    }

    /// The wheel over the rest of the page moves its rows.
    fn scroll_settings(
        &mut self,
        layout: &settings_panel::Layout,
        x: usize,
        y: usize,
        pixels: f64,
    ) -> bool {
        if !self.settings_active() || !layout.panel.contains(x as f32, y as f32) {
            return false;
        }
        let line = f64::from(self.size_info.cell_height());
        let row = 3.2 * layout.unit;
        self.tab_scroll_px +=
            if pixels.abs() == line { row * pixels.signum() as f32 } else { pixels as f32 };
        let steps = (self.tab_scroll_px / row).trunc();
        self.tab_scroll_px -= steps * row;
        if let Some(panel) = &mut self.settings {
            let next = layout.first as isize - steps as isize;
            panel.scroll = next.clamp(0, layout.last_first as isize) as usize;
            panel.wheeled = true;
        }
        self.redraw_all();
        true
    }

    /// Scroll the side bar just far enough to show the current tab.
    fn reveal_tab(&mut self) {
        let shown = tabs::side_capacity(&self.size_info);
        let last = self.tabs.len().saturating_sub(shown);
        let lowest = (self.active_tab + 1).saturating_sub(shown);
        self.first_tab = self.first_tab.clamp(lowest, self.active_tab.max(lowest)).min(last);
    }

    /// Labels for the tabs; `active` is the one on screen.
    pub fn set_tabs(
        &mut self,
        mut labels: Vec<String>,
        mut states: Vec<tabs::TabState>,
        mut notes: Vec<tabs::TabNote>,
        mut active: usize,
    ) {
        let state = self.tab_state();
        if let Some(slot) = states.get_mut(active) {
            *slot = state;
        }
        self.tab_states = states;
        if let Some(note) = notes.get_mut(active) {
            note.command = (state == tabs::TabState::Running)
                .then(|| running_command(&self.command_blocks))
                .flatten();
        }
        self.tab_notes = notes;
        let home = std::env::var("HOME").unwrap_or_default();
        if let (Some(label), Some(cwd)) = (labels.get_mut(active), &self.shell_cwd) {
            label.clone_from(cwd);
        }
        for label in &mut labels {
            *label = warp::tilde(label, &home);
        }
        // The settings tab comes after the shells.
        if self.settings.is_some() {
            labels.push("Settings".into());
            self.tab_states.push(Default::default());
            self.tab_notes.push(Default::default());
            if self.settings_shown {
                active = labels.len() - 1;
            }
        }
        if active != self.active_tab && labels.len() == self.tabs.len() {
            self.tab_from = self.active_tab;
            self.anim.start(anim::Motion::Tab);
        }
        let moved = active != self.active_tab || labels.len() != self.tabs.len();
        self.tabs = labels;
        self.active_tab = active;
        if moved {
            self.reveal_tab();
        }
    }

    pub fn ask_close(&mut self, target: CloseTarget, running: usize) {
        self.close_prompt = Some(ClosePrompt { target, running });
        self.shell_menu = None;
        self.anim.start(anim::Motion::Menu);
        self.redraw_all();
    }

    pub fn dismiss_close_prompt(&mut self) {
        if self.close_prompt.take().is_some() {
            self.redraw_all();
        }
    }

    /// The question's card and its two buttons: keep, then close.
    fn close_prompt_areas(&self) -> [tabs::Area; 3] {
        let size = self.size_info;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let width = (48. * cw).min(size.width() - 2. * cw);
        let height = (7.2 * ch).floor();
        let x = ((size.width() - width) / 2.).floor();
        let y = ((size.height() - height) / 2.).floor().max(0.);
        let button = |x, width| tabs::Area { x, y: y + height - 2.6 * ch, width, height: 1.7 * ch };
        let close = 17. * cw;
        let keep = 15. * cw;
        [
            tabs::Area { x, y, width, height },
            button(x + width - close - keep - 3. * cw, keep),
            button(x + width - close - 2. * cw, close),
        ]
    }

    /// The answer a click gives: anywhere but "close" keeps things open.
    pub fn close_prompt_click(&self, x: usize, y: usize) -> Option<tabs::TabRequest> {
        self.close_prompt?;
        let [card, keep, close] = self.close_prompt_areas();
        let (x, y) = (x as f32, y as f32);
        if close.contains(x, y) {
            Some(tabs::TabRequest::ConfirmClose)
        } else if keep.contains(x, y) || !card.contains(x, y) {
            Some(tabs::TabRequest::KeepOpen)
        } else {
            None
        }
    }

    fn draw_close_prompt(&mut self) {
        let Some(prompt) = self.close_prompt else { return };
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let black = crate::display::color::Rgb::new(0, 0, 0);
        let panel = mix(bg, fg, 0.08);
        let [card, keep, close] = self.close_prompt_areas();
        let shown = self.anim.progress(anim::Motion::Menu);
        let drop = (1. - shown) * 12. * scale;

        let (w, h) = (size.width(), size.height());
        let mut rects = vec![RenderRect::rounded(0., 0., w, h, black, 0.5, 0.)];
        let boxed = |rects: &mut Vec<RenderRect>, a: tabs::Area, edge, inside, radius: f32| {
            let line = scale.max(1.);
            rects.push(RenderRect::rounded(a.x, a.y, a.width, a.height, edge, 1., radius));
            rects.push(RenderRect::rounded(
                a.x + line,
                a.y + line,
                a.width - 2. * line,
                a.height - 2. * line,
                inside,
                1.,
                radius - line,
            ));
        };
        boxed(&mut rects, card, mix(panel, fg, 0.14), panel, 14. * scale);
        boxed(&mut rects, keep, mix(panel, fg, 0.22), mix(panel, fg, 0.06), 8. * scale);
        boxed(&mut rects, close, ui.error, mix(panel, ui.error, 0.75), 8. * scale);
        for rect in &mut rects {
            rect.alpha *= shown;
            rect.y += drop;
        }
        self.renderer.draw_rects(&size, &metrics, rects);

        let title = match prompt.target {
            CloseTarget::Tab(_) => "Close this tab?".to_string(),
            CloseTarget::Window => "Close the window?".to_string(),
        };
        let body = match prompt.running {
            1 => "A command is still running and will stop.".to_string(),
            n => format!("{n} tabs are still running commands."),
        };
        let room = ((card.width - 4. * cw) / cw).max(0.) as usize;
        let body: String = body.chars().take(room).collect();
        let centred = |area: tabs::Area, text: &str| {
            area.x + (area.width - text.chars().count() as f32 * cw) / 2.
        };
        let middle = |area: tabs::Area| area.y + (area.height - ch) / 2.;
        let white = crate::display::color::Rgb::new(255, 255, 255);
        let texts = [
            (title.as_str(), card.x + 2. * cw, card.y + ch, fg),
            (body.as_str(), card.x + 2. * cw, card.y + 2.4 * ch, ui.muted),
            ("Keep  Esc", centred(keep, "Keep  Esc"), middle(keep), fg),
            ("Close  Enter", centred(close, "Close  Enter"), middle(close), white),
        ];
        for (text, x, y, color) in texts {
            self.draw_text_at(text, x, y + drop, mix(panel, color, shown));
        }
        self.renderer.resize(&self.size_info);
    }

    /// What the shell on screen is doing.
    pub fn tab_state(&self) -> tabs::TabState {
        tab_state(self.shell_integration_seen, self.shell_at_prompt, self.last_exit_code)
    }

    /// The tab request for a click at a window position.
    pub fn tab_bar_hit(&self, x: usize, y: usize) -> Option<Option<tabs::TabRequest>> {
        self.tab_geometry().hit(x as f32, y as f32)
    }

    /// Drawn over everything, with its own text origin.
    fn draw_tab_bar(&mut self) {
        // A bar which is coming or going is drawn off to the side.
        let motion = self.anim.progress(anim::Motion::Bar);
        let slide = self.bar_slide.filter(|_| motion < 1.);
        let leaving = slide.and_then(|slide| slide.leaving);
        let (layout, size) = leaving.unwrap_or((self.tab_layout, self.size_info));
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cell_w, cell_h) = (size.cell_width(), size.cell_height());
        let geometry = tabs::Geometry::scrolled(layout, self.tabs.len(), &size, self.first_tab);
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let back = mix(bg, crate::display::color::Rgb::new(0, 0, 0), 0.12);
        let alpha = self.panel_alpha();
        let side = layout == tabs::TabLayout::Side;
        let line = scale.max(1.);
        let icon_side = (cell_h * 0.8).floor();

        let mut rects = Vec::new();
        let fill = |rects: &mut Vec<RenderRect>, a: tabs::Area, color, alpha, radius| {
            rects.push(RenderRect::rounded(a.x, a.y, a.width, a.height, color, alpha, radius));
        };
        if let Some(bar) = geometry.bar {
            fill(&mut rects, bar, back, alpha, 0.);
            let edge = if side {
                tabs::Area { x: bar.width - line, width: line, ..bar }
            } else {
                tabs::Area { y: bar.height - line, height: line, ..bar }
            };
            fill(&mut rects, edge, mix(bg, fg, 0.16), 1., 0.);
        }
        // Every tab is a rounded card; the current one is raised.
        let pills: Vec<tabs::Area> = geometry
            .tabs
            .iter()
            .map(|tab| {
                let (dx, dy) = if side { (8., 3.5) } else { (3., 4.5) };
                tabs::Area {
                    x: tab.x + dx * scale,
                    y: tab.y + dy * scale,
                    width: tab.width - 2. * dx * scale,
                    height: tab.height - 2. * dy * scale,
                }
            })
            .collect();
        let radius = shape::current().px(shape::Field::TabRadius, scale);
        let active_fill = mix(back, fg, 0.11);
        let idle_fill = mix(back, fg, 0.035);
        for (i, &pill) in pills.iter().enumerate() {
            if i != self.active_tab && geometry.tabs[i].height > 0. {
                fill(&mut rects, pill, idle_fill, alpha, radius);
            }
        }
        // The highlight glides from the tab which was current before.
        let in_view = |i: usize| geometry.tabs.get(i).is_some_and(|tab| tab.height > 0.);
        if let Some(&to) = pills.get(self.active_tab).filter(|_| in_view(self.active_tab)) {
            let from = pills.get(self.tab_from).filter(|_| in_view(self.tab_from));
            let from = from.copied().unwrap_or(to);
            let t = self.anim.progress(anim::Motion::Tab);
            let card = tabs::Area {
                x: anim::lerp(from.x, to.x, t),
                y: anim::lerp(from.y, to.y, t),
                width: anim::lerp(from.width, to.width, t),
                height: to.height,
            };
            if side {
                fill(&mut rects, card, mix(back, ui.accent, 0.55), 1., radius);
                let inner = tabs::Area {
                    x: card.x + line,
                    y: card.y + line,
                    width: card.width - 2. * line,
                    height: card.height - 2. * line,
                };
                fill(&mut rects, inner, active_fill, 1., radius - line);
                let mark = tabs::Area {
                    x: card.x + 5. * scale,
                    y: card.y + card.height * 0.25,
                    width: 3. * scale,
                    height: card.height * 0.5,
                };
                fill(&mut rects, mark, ui.accent, 1., 1.5 * scale);
            } else {
                fill(&mut rects, card, active_fill, 1., shape::current().px(shape::Field::TabRadius, scale));
                let under = (2.5 * scale).max(2.);
                let mark = tabs::Area {
                    x: card.x + card.width * 0.32,
                    y: card.y + card.height - under,
                    width: card.width * 0.36,
                    height: under,
                };
                fill(&mut rects, mark, ui.accent, 1., under / 2.);
            }
        }

        if let Some((track, thumb)) = geometry.scrollbar {
            let round = thumb.width / 2.;
            fill(&mut rects, track, mix(back, fg, 0.06), 1., round);
            fill(&mut rects, thumb, mix(back, fg, 0.3), 1., round);
        }

        // Icons.
        let centred = |a: tabs::Area| {
            (a.x + (a.width - icon_side) / 2., a.y + (a.height - icon_side) / 2., icon_side)
        };
        let buttons = [
            (geometry.new_tab, icons::Icon::Plus),
            (geometry.switch_side, icons::Icon::Sidebar),
            (geometry.settings, icons::Icon::Gear),
            (
                Some(geometry.toggle).filter(|_| self.hovered_corner || !self.corner_leaves()),
                if geometry.bar.is_some() { icons::Icon::Hide } else { icons::Icon::Show },
            ),
        ];
        // Words drawn beside the side bar's buttons.
        let mut captions = Vec::new();
        if let (true, Some(new_tab), Some(settings)) =
            (side, geometry.new_tab, geometry.settings)
        {
            let edge = mix(back, fg, 0.14);
            for button in [new_tab, settings] {
                fill(&mut rects, button, edge, 1., shape::current().px(shape::Field::TabRadius, scale));
                let inner = tabs::Area {
                    x: button.x + line,
                    y: button.y + line,
                    width: button.width - 2. * line,
                    height: button.height - 2. * line,
                };
                fill(&mut rects, inner, mix(back, fg, 0.05), 1., shape::current().px(shape::Field::TabRadius, scale) - line);
            }
            let y = new_tab.y + (new_tab.height - cell_h) / 2.;
            let wide = new_tab.width >= 12. * cell_w;
            let x = new_tab.x + (new_tab.width - if wide { 10. * cell_w } else { icon_side }) / 2.;
            let at = (x, new_tab.y + (new_tab.height - icon_side) / 2., icon_side);
            icons::draw(&mut rects, icons::Icon::Plus, at, ui.accent, mix(back, fg, 0.05));
            if wide {
                captions.push(("New tab".to_string(), x + 3. * cell_w, y, fg));
            }
            let heading = format!("TABS  {}", self.tabs.len());
            let room = geometry.switch_side.map_or(0., |a| a.x);
            if room > (heading.len() + 2) as f32 * cell_w {
                let y = (tabs::bar_height(cell_h) - cell_h) / 2.;
                captions.push((heading, 2. * cell_w, y, ui.muted));
            }
        }
        for (area, icon) in buttons {
            // The side bar's "New tab" button is drawn above.
            if let Some(area) = area.filter(|&a| !(side && Some(a) == geometry.new_tab)) {
                if geometry.bar.is_none() {
                    fill(&mut rects, area, mix(bg, fg, 0.12), 0.9, 4. * scale);
                }
                icons::draw(&mut rects, icon, centred(area), ui.muted, back);
            }
        }
        // A round close button which lights up under the pointer.
        for (i, &area) in geometry.close.iter().enumerate() {
            if area.height <= 0. {
                continue;
            }
            let hovered = self.hovered_close == Some(i);
            let current = i == self.active_tab;
            let under = if current { active_fill } else { idle_fill };
            let disc = (1.15 * cell_h).floor().min(area.height);
            let (cx, cy) = (area.x + area.width / 2., area.y + area.height / 2.);
            let fill_color = if hovered {
                mix(under, ui.error, 0.85)
            } else if current {
                mix(under, fg, 0.1)
            } else {
                under
            };
            let at = tabs::Area { x: cx - disc / 2., y: cy - disc / 2., width: disc, height: disc };
            fill(&mut rects, at, fill_color, 1., disc / 2.);
            let mark = (disc * 0.62).floor();
            let color = if hovered {
                crate::display::color::Rgb::new(255, 255, 255)
            } else if current {
                fg
            } else {
                ui.muted
            };
            let at = (cx - mark / 2., cy - mark / 2., mark);
            icons::draw(&mut rects, icons::Icon::Close, at, color, fill_color);
        }

        // Where each tab's icon and label go.
        let settings_tab = self.settings.as_ref().map(|_| self.tabs.len().saturating_sub(1));
        let mut labels = Vec::new();
        for (i, (label, tab)) in self.tabs.iter().zip(&geometry.tabs).enumerate() {
            if tab.height <= 0. {
                continue;
            }
            if side {
                let state = self.tab_states.get(i).copied().unwrap_or_default();
                let color = match state {
                    tabs::TabState::Idle => ui.muted,
                    tabs::TabState::Running => ui.accent,
                    tabs::TabState::Succeeded => ui.success,
                    tabs::TabState::Failed => ui.error,
                };
                let pill = pills[i];
                let active = i == self.active_tab;
                let under = if active { active_fill } else { idle_fill };
                let tile = (1.9 * cell_h).min(pill.height - 8. * scale);
                let tile_x = pill.x + 12. * scale;
                let tile_y = pill.y + (pill.height - tile) / 2.;
                let tile_back = mix(under, color, 0.18);
                let at = tabs::Area { x: tile_x, y: tile_y, width: tile, height: tile };
                fill(&mut rects, at, tile_back, 1., shape::current().px(shape::Field::TabRadius, scale));
                let icon = (tile * 0.55).floor();
                let at = (tile_x + (tile - icon) / 2., tile_y + (tile - icon) / 2., icon);
                let note = self.tab_notes.get(i).cloned().unwrap_or_default();
                if state == tabs::TabState::Running {
                    icons::spinner(&mut rects, at, color, tile_back, self.turn());
                } else {
                    let kind = if settings_tab == Some(i) {
                        icons::Icon::Gear
                    } else {
                        icons::Icon::Terminal
                    };
                    icons::draw(&mut rects, kind, at, color, tile_back);
                }
                if note.unseen {
                    unseen_dot(&mut rects, (tile_x + tile, tile_y), scale, color, under);
                }

                let start = tile_x + tile + 1.2 * cell_w;
                let right = pill.x + pill.width - cell_w;
                let fit = |text: &str, end: f32| -> String {
                    let room = ((end - start) / cell_w).max(1.) as usize;
                    let len = text.chars().count();
                    if len > room && room > 1 {
                        std::iter::once('…').chain(text.chars().skip(len + 1 - room)).collect()
                    } else {
                        text.chars().take(room).collect()
                    }
                };
                let folder = label.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(label);
                let title = note.command.as_deref().map(|c| {
                    design::fit(c, ((right - start) / cell_w).max(1.) as usize)
                });
                let name = title.as_deref().unwrap_or(folder);
                let label: &str =
                    if settings_tab == Some(i) { "Options" } else { label.as_str() };
                let shade = if active { fg } else { mix(under, fg, 0.7) };
                let close_room = if geometry.close.is_empty() { 0. } else { 2. * cell_w };
                let two_lines = pill.height >= 2. * cell_h;
                if !two_lines {
                    let y = pill.y + (pill.height - cell_h) / 2.;
                    labels.push((fit(name, right - close_room), start, y, shade));
                    continue;
                }
                let middle = pill.y + pill.height / 2.;
                labels.push((fit(name, right - close_room), start, middle - cell_h, shade));
                // Second line: a state dot, the path, and the key which jumps here.
                let dot = (0.4 * cell_h).floor();
                let dot_area = tabs::Area {
                    x: start,
                    y: middle + 0.55 * cell_h - dot / 2.,
                    width: dot,
                    height: dot,
                };
                fill(&mut rects, dot_area, color, 1., dot / 2.);
                let key = (i < 9).then(|| {
                    let prefix = if cfg!(target_os = "macos") { "⌘" } else { "Alt " };
                    format!("{prefix}{}", i + 1)
                });
                let key_wide = key.as_ref().map_or(0., |k| k.chars().count() as f32 * cell_w);
                let detail_x = start + dot + 0.6 * cell_w;
                let len = label.chars().count();
                // The path matters more than the key hint.
                let beside = ((right - key_wide - cell_w - detail_x) / cell_w).max(0.) as usize;
                let key = key.filter(|_| len <= beside);
                let room = match key {
                    Some(_) => beside,
                    None => ((right - detail_x) / cell_w).max(0.) as usize,
                };
                let detail: String = if len > room && room > 1 {
                    std::iter::once('…').chain(label.chars().skip(len + 1 - room)).collect()
                } else {
                    label.chars().take(room).collect()
                };
                let dim = mix(under, ui.muted, 0.75);
                labels.push((detail, detail_x, middle + 0.05 * cell_h, dim));
                if let Some(key) = key {
                    labels.push((key, right - key_wide, middle + 0.05 * cell_h, dim));
                }
                continue;
            }
            let close = geometry.close.get(i).map_or(cell_w, |a| a.width);
            let room = ((tab.width - close - 5. * cell_w) / cell_w).max(1.) as usize;
            let note = self.tab_notes.get(i).cloned().unwrap_or_default();
            // The command while one runs; else the folder, keeping its end.
            let text = match &note.command {
                Some(command) => design::fit(command, room),
                None => design::fit_end(label, room),
            };
            let state = self.tab_states.get(i).copied().unwrap_or_default();
            let color = match state {
                tabs::TabState::Running => ui.accent,
                tabs::TabState::Failed => ui.error,
                tabs::TabState::Succeeded if note.unseen => ui.success,
                tabs::TabState::Idle | tabs::TabState::Succeeded => ui.muted,
            };
            let text_w = design::width(&text) as f32 * cell_w;
            let start = (tab.x + (tab.width - text_w) / 2. + cell_w).max(tab.x + 4. * cell_w);
            let icon_x = start - 2.8 * cell_w;
            let icon_at = (icon_x, tab.y + (tab.height - icon_side) / 2., icon_side);
            let tile_back =
                if i == self.active_tab { active_fill } else { idle_fill };
            let text_y = tab.y + (tab.height - cell_h) / 2.;
            if state == tabs::TabState::Running {
                icons::spinner(&mut rects, icon_at, color, tile_back, self.turn());
            } else {
                let kind = if settings_tab == Some(i) {
                    icons::Icon::Gear
                } else {
                    icons::Icon::Terminal
                };
                icons::draw(&mut rects, kind, icon_at, color, tile_back);
            }
            if note.unseen {
                unseen_dot(&mut rects, (icon_x + icon_side, icon_at.1), scale, color, tile_back);
            }
            let shade = if i == self.active_tab { fg } else { ui.muted };
            labels.push((text, start, text_y, shade));
        }
        labels.append(&mut captions);
        if let Some(area) = geometry.shells {
            let small = (0.6 * cell_h).floor();
            let at =
                (area.x + (area.width - small) / 2., area.y + (area.height - small) / 2., small);
            let color = if self.shell_menu.is_some() { ui.accent } else { ui.muted };
            icons::draw(&mut rects, icons::Icon::Show, at, color, back);
        }
        let (mut dx, mut dy) = (0., 0.);
        if slide.is_some() {
            let hidden = if leaving.is_some() { motion } else { 1. - motion };
            match geometry.bar {
                Some(bar) if side => dx = -hidden * bar.width,
                Some(bar) => dy = -hidden * bar.height,
                None => (),
            }
        }
        for rect in &mut rects {
            rect.x += dx;
            rect.y += dy;
        }
        self.renderer.draw_rects(&size, &metrics, rects);

        // Text sits on grid cells, so move the grid under each label.
        for (text, x, y, color) in labels {
            self.draw_text_at(&text, x + dx, y + dy, color);
        }
        self.renderer.resize(&self.size_info);
    }

    pub fn begin_command_block(&mut self, command: String) {
        if command.trim().is_empty() {
            return;
        }
        self.command_input.next = None;
        self.command_blocks.push(CommandBlock {
            command,
            cwd: self.shell_cwd.clone(),
            started: std::time::Instant::now(),
            duration: None,
            exit_code: None,
            running: true,
        });
        self.anim.start(anim::Motion::Rise);
        if self.command_blocks.len() > 100 {
            self.command_blocks.remove(0);
        }
    }

    pub fn finish_command_block(&mut self, exit_code: Option<i32>) {
        if let Some(block) = self.command_blocks.iter_mut().rev().find(|b| b.running) {
            block.running = false;
            block.exit_code = exit_code;
            block.duration = Some(block.started.elapsed());
            if exit_code.is_none_or(|code| code == 0) {
                if let Some(folder) = &block.cwd {
                    history::worked(folder, &block.command);
                }
            }
            self.command_input.plan_next(&block.command, exit_code);
        }
        self.branch_cache = None;
        self.anim.start(anim::Motion::Block);
        self.anim.start(anim::Motion::Rise);
    }

    /// Look at the branch again, as another program may have switched it.
    pub fn forget_branch(&mut self) {
        self.branch_cache = None;
        self.runtime_cache = None;
    }

    pub fn git_branch(&mut self) -> Option<String> {
        let cwd = self.shell_cwd.clone()?;
        if let Some((cached_cwd, branch)) = &self.branch_cache {
            if cached_cwd == &cwd {
                return branch.clone();
            }
        }
        let branch = alacritty_terminal::term::blocks::git_branch(&cwd);
        self.branch_cache = Some((cwd, branch.clone()));
        branch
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
                let damage = self.damage_tracker.shape_frame_damage(self.size_info.into());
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
            (self.size_info.cell_width(), self.size_info.cell_height());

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

        let (mut width, mut height) = (self.size_info.width(), self.size_info.height());
        if let Some(dimensions) = pending_update.dimensions() {
            width = dimensions.width as f32;
            height = dimensions.height as f32;
        }

        apply_block_spacing(cell_height, self.window.scale_factor as f32);
        let padding = grid_padding(config, self.window.scale_factor as f32);

        let mut new_size = SizeInfo::for_window(
            width,
            height,
            cell_width,
            cell_height,
            padding.0,
            padding.1,
            config.window.dynamic_padding,
        );
        reserve_tabs(&mut new_size, self.tab_layout, self.tab_columns);

        // Update number of column/lines in the viewport.
        let search_active = search_state.history_index.is_some();
        let message_bar_lines = message_buffer.message().map_or(0, |m| m.text(&new_size).len());
        let popup_reserve = 0; // Popup draws over the grid.
        let hidden = self.wants_input_hidden();
        if hidden != mem::replace(&mut self.input_hidden, hidden) {
            self.input_inset = (0, 0);
            self.popup_menu = None;
            self.damage_tracker.frame().mark_fully_damaged();
            self.damage_tracker.next_frame().mark_fully_damaged();
        }
        let command_visible = self.command_input.active
            && !hidden
            && !terminal.mode().contains(TermMode::ALT_SCREEN)
            && !terminal.mode().contains(TermMode::VI);
        let search_lines = SEARCH_ROWS * usize::from(search_active)
            + if command_visible && !search_active { input_layout(
                self.command_input.prompt_style,
                0,
                self.input_lines(&new_size),
                self.prompt_above(),
            )
            .rows + popup_reserve } else { 0 };
        new_size.reserve_lines(message_bar_lines + search_lines);

        // Update resize increments.
        if config.window.resize_increments {
            self.window.set_resize_increments(PhysicalSize::new(cell_width, cell_height));
        }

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
            let width = NonZeroU32::new(self.size_info.width() as u32).unwrap();
            let height = NonZeroU32::new(self.size_info.height() as u32).unwrap();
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

    /// Draw the screen.
    ///
    /// A reference to Term whose state is being drawn must be provided.
    ///
    /// This call may block if vsync is enabled.
    pub fn draw<T: EventListener>(
        &mut self,
        mut terminal: MutexGuard<'_, Term<T>>,
        scheduler: &mut Scheduler,
        message_buffer: &MessageBuffer,
        config: &UiConfig,
        search_state: &mut SearchState,
    ) {
        self.anim.tick(Instant::now());
        self.blend_theme();

        // A changed gap or padding applies to the blocks already on screen.
        terminal.sync_block_spacing();

        self.spots.clear();
        self.input_card = None;
        self.popup_menu = None;
        if terminal.is_focused != self.focused {
            self.focused = terminal.is_focused;
            self.anim.start(anim::Motion::Focus);
        }

        // Collect renderable content before the terminal is dropped.
        let mut content = RenderableContent::new(config, self, &terminal, search_state);
        let mut grid_cells = Vec::new();
        for cell in &mut content {
            grid_cells.push(cell);
        }
        let blank_screen = grid_cells.iter().all(|cell| cell.character == ' ');
        let selection_range = content.selection_range();
        let foreground_color = content.color(NamedColor::Foreground as usize);
        let background_color = content.color(NamedColor::Background as usize);
        let display_offset = content.display_offset();
        let cursor = content.cursor();

        let cursor_point = terminal.grid().cursor.point;
        let total_lines = terminal.grid().total_lines();
        let mut block_spans = if self.command_input.active
            && self.command_input.block_style != BlockStyle::None
            && !terminal.mode().intersects(TermMode::ALT_SCREEN | TermMode::VI)
        {
            terminal.blocks_in_view()
        } else {
            Vec::new()
        };
        // The running block holds the cursor, also while its line is still empty.
        if self.input_hidden {
            let cursor_row = cursor_point.line.0 + display_offset as i32;
            if let Some(span) = block_spans.last_mut().filter(|span| span.exit.is_none()) {
                span.end = span.end.max(cursor_row.min(self.size_info.screen_lines() as i32 - 1));
            }
        }
        // The input repeats the time shown on the last block.
        self.last_took = block_spans
            .iter()
            .rev()
            .find(|span| span.exit.is_some())
            .and_then(|span| span.header.as_ref()?.millis);
        let metrics = self.glyph_cache.font_metrics();
        let size_info = self.size_info;

        let vi_mode = terminal.mode().contains(TermMode::VI);
        let alt_screen = terminal.mode().contains(TermMode::ALT_SCREEN);
        // Recompute reserved lines when alt-screen/vi toggles so full-screen
        // programs get the whole window (and the card space returns after).
        if alt_screen != self.last_alt_screen || vi_mode != self.last_vi_mode {
            self.last_alt_screen = alt_screen;
            self.last_vi_mode = vi_mode;
            self.pending_update
                .set_dimensions(PhysicalSize::new(size_info.width() as u32, size_info.height() as u32));
        }
        let vi_cursor_point = if vi_mode { Some(terminal.vi_mode_cursor.point) } else { None };

        // Add damage from the terminal.
        match terminal.damage() {
            TermDamage::Full => self.damage_tracker.frame().mark_fully_damaged(),
            TermDamage::Partial(damaged_lines) => {
                for damage in damaged_lines {
                    self.damage_tracker.frame().damage_line(damage);
                }
            },
        }
        terminal.reset_damage();

        // Drop terminal as early as possible to free lock.
        drop(terminal);

        // Invalidate highlighted hints if grid has changed.
        self.validate_hint_highlights(display_offset);

        // Add damage from alacritty's UI elements overlapping terminal.

        let requires_full_damage = self.visual_bell.intensity() != 0.
            || self.hint_state.active()
            || self.command_input.active
            || search_state.regex().is_some();
        if requires_full_damage {
            self.damage_tracker.frame().mark_fully_damaged();
            self.damage_tracker.next_frame().mark_fully_damaged();
        }

        let vi_cursor_viewport_point =
            vi_cursor_point.and_then(|cursor| term::point_to_viewport(display_offset, cursor));
        self.damage_tracker.damage_vi_cursor(vi_cursor_viewport_point);
        self.damage_tracker.damage_selection(selection_range, display_offset);

        // Make sure this window's OpenGL context is active.
        self.make_current();

        self.renderer.clear(background_color, config.window_opacity());
        if let Some(image) = &self.background {
            image.draw(size_info.width(), size_info.height(), self.background_opacity);
            self.renderer.set_viewport(&size_info);
        }
        let mut lines = RenderLines::new();

        let program_running = self.shell_integration_seen && !self.shell_at_prompt;
        let scale = self.window.scale_factor as f32;
        // Output of a command which starts or ends rises into place.
        let mut grid_size = size_info;
        if !alt_screen && !vi_mode {
            let below = 1. - self.anim.progress(anim::Motion::Rise);
            grid_size.padding_top += (below * 0.6 * size_info.cell_height()).round();
        }
        let fills = block_rects(
            &block_spans,
            self.command_input.block_style,
            &grid_size,
            scale,
            program_running.then(|| self.pulse()),
            background_color,
            foreground_color,
            self.ui(),
            self.panel_alpha(),
            self.selected_block,
            shape::current()
                .padding_rows(size_info.cell_height(), self.window.scale_factor as f32),
        );
        self.renderer.draw_rects(&size_info, &metrics, fills);
        // A finished block lights up and settles.
        let glow = 1. - self.anim.progress(anim::Motion::Block);
        if glow > 0. {
            if let Some(span) = block_spans.iter().rev().find(|span| span.exit.is_some()) {
                let ui = self.ui();
                let color = match span.exit {
                    Some(0) => ui.success,
                    exit if design::failed(exit) => ui.error,
                    _ => ui.muted,
                };
                let cell_h = size_info.cell_height();
                let first = span.header.as_ref().map_or(span.start, |header| header.line);
                let top = size_info.padding_y() + (first as f32 - 0.25) * cell_h;
                let bottom = (size_info.padding_y() + (span.end as f32 + 1.25) * cell_h)
                    .min(size_info.padding_y() + size_info.screen_lines() as f32 * cell_h);
                let margin = shape::current().px(shape::Field::Margin, scale);
                let x = size_info.sidebar() + margin;
                let width = size_info.width() - size_info.sidebar() - 2. * margin;
                let rect = RenderRect::rounded(
                    x,
                    top,
                    width,
                    bottom - top,
                    color,
                    0.16 * glow,
                    shape::current().px(shape::Field::BlockRadius, scale),
                );
                self.renderer.draw_rects(&size_info, &metrics, vec![rect]);
            }
        }

        // Optimize loop hint comparator.
        let has_highlighted_hint =
            self.highlighted_hint.is_some() || self.vi_highlighted_hint.is_some();

        // Draw grid.
        {
            let _sampler = self.meter.sampler();

            // Ensure macOS hasn't reset our viewport.
            #[cfg(target_os = "macos")]
            self.renderer.set_viewport(&size_info);

            let glyph_cache = &mut self.glyph_cache;
            let highlighted_hint = &self.highlighted_hint;
            let vi_highlighted_hint = &self.vi_highlighted_hint;
            let damage_tracker = &mut self.damage_tracker;

            let cells = grid_cells.into_iter().map(|mut cell| {
                // Underline hints hovered by mouse or vi mode cursor.
                if has_highlighted_hint {
                    let point = term::viewport_to_point(display_offset, cell.point);
                    let hyperlink = cell.extra.as_ref().and_then(|extra| extra.hyperlink.as_ref());

                    let should_highlight = |hint: &Option<HintMatch>| {
                        hint.as_ref().is_some_and(|hint| hint.should_highlight(point, hyperlink))
                    };
                    if should_highlight(highlighted_hint) || should_highlight(vi_highlighted_hint) {
                        damage_tracker.frame().damage_point(cell.point);
                        cell.flags.insert(Flags::UNDERLINE);
                    }
                }

                // Update underline/strikeout.
                lines.update(&cell);

                cell
            });
            self.renderer.resize(&grid_size);
            self.renderer.draw_cells(&grid_size, glyph_cache, cells);
            self.renderer.resize(&size_info);
        }

        let mut rects = lines.rects(&metrics, &grid_size);

        if let Some(vi_cursor_point) = vi_cursor_point {
            // Indicate vi mode by showing the cursor's position in the top right corner.
            let line = (-vi_cursor_point.line.0 + size_info.bottommost_line().0) as usize;
            let obstructed_column = Some(vi_cursor_point)
                .filter(|point| point.line == -(display_offset as i32))
                .map(|point| point.column);
            self.draw_line_indicator(config, total_lines, obstructed_column, line);
        }

        // Block labels stay while a command or a search has the input's place.
        let searching = search_state.regex().is_some();
        if self.command_input.active
            && !alt_screen
            && !vi_mode
            && self.command_input.block_style != BlockStyle::None
        {
            self.draw_block_labels(&block_spans, &grid_size, searching);
        }

        // Draw cursor.
        rects.extend(cursor.rects(&grid_size, config.cursor.thickness()));

        // Push visual bell after url/underline/strikeout rects.
        let visual_bell_intensity = self.visual_bell.intensity();
        if visual_bell_intensity != 0. {
            let visual_bell_rect = RenderRect::new(
                0.,
                0.,
                size_info.width(),
                size_info.height(),
                config.bell.color,
                visual_bell_intensity as f32,
            );
            rects.push(visual_bell_rect);
        }

        // Handle IME positioning and search bar rendering.
        let ime_position = match search_state.regex() {
            Some(regex) => {
                let search_label = match search_state.direction() {
                    Direction::Right => FORWARD_SEARCH_LABEL,
                    Direction::Left => BACKWARD_SEARCH_LABEL,
                };

                // How far back the match is, where there is anything above.
                let position = match display_offset {
                    0 => String::new(),
                    1 => "1 line up".into(),
                    lines => format!("{lines} lines up"),
                };
                let regex = regex.clone();
                let found = search_state.focused_match().is_some();
                let typing = self.ime.preedit().is_none();
                self.draw_search_bar(search_label, &regex, found, &position, typing);

                let columns = size_info.columns().saturating_sub(1);
                let column = Column((design::width(&regex) + 2).min(columns));
                Some(Point::new(size_info.screen_lines(), column))
            },
            None => {
                let mut command_ime_point = None;
                if self.command_input.active && !self.input_hidden && !alt_screen && !vi_mode {
                    let scale = self.window.scale_factor as f32;
                    let fg = foreground_color;
                    let panel = mix(background_color, fg, 0.07);
                    let panel_sel = mix(background_color, fg, 0.14);
                    let border = mix(background_color, fg, 0.20);
                    let theme::UiColors { accent, success, error, muted } =
                        self.ui();
                    // The input field sits below the card: darker, or white on light themes.
                    let bg = background_color;
                    let light = u16::from(bg.r) + u16::from(bg.g) + u16::from(bg.b) > 3 * 128;
                    let dark = if light {
                        mix(bg, crate::display::color::Rgb::new(0xff, 0xff, 0xff), 0.7)
                    } else {
                        mix(bg, crate::display::color::Rgb::new(0, 0, 0), 0.25)
                    };
                    let running = self.shell_integration_seen && !self.shell_at_prompt;
                    let popup_n = if self.command_input.popup_open && !self.command_input.palette_open {
                        self.command_input.popup.len().min(popup::most_rows())
                    } else {
                        0
                    };
                    let layout = input_layout(
                        self.command_input.prompt_style,
                        popup_n,
                        self.input_lines(&self.size_info),
                        self.prompt_above(),
                    );
                    if layout.rows != self.command_footer_lines {
                        // The grid must make room for a taller or shorter input.
                        self.pending_update.set_dimensions(PhysicalSize::new(
                            size_info.width() as u32,
                            size_info.height() as u32,
                        ));
                    }
                    self.command_footer_lines = layout.rows;
                    self.command_popup_rows = layout.popup_rows;
                    let cell_w = size_info.cell_width();
                    let cell_h = size_info.cell_height();
                    let total_lines =
                        ((size_info.height() - size_info.padding_y() - size_info.padding_bottom()) / cell_h) as usize;
                    let base_line = total_lines
                        .saturating_sub(self.command_footer_lines + self.command_popup_rows);
                    // Floating command box with a margin on every side.
                    let margin = shape::current().px(shape::Field::Margin, scale);
                    let bar_line = base_line + layout.popup_rows;

                    // Context chips are measured before rects are created.
                    let cwd_label = self
                        .shell_cwd
                        .as_ref()
                        .map(|p| {
                            let home = std::env::var("HOME").unwrap_or_default();
                            if !home.is_empty() && p.starts_with(&home) {
                                format!("~{}", &p[home.len()..])
                            } else {
                                p.clone()
                            }
                        })
                        .unwrap_or_else(|| "~".to_string());
                    let user_label = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
                    let branch = self.git_branch();
                    let style_now = self.command_input.prompt_style;
                    // Only this style names it, and a folder rarely changes its kind.
                    let runtime = match (style_now, self.shell_cwd.clone()) {
                        (PromptStyle::Lean, Some(cwd)) => {
                            if self.runtime_cache.as_ref().is_none_or(|(dir, _)| *dir != cwd) {
                                let runtime = runtime_segment(&cwd);
                                self.runtime_cache = Some((cwd, runtime));
                            }
                            self.runtime_cache.as_ref().and_then(|(_, runtime)| runtime.clone())
                        },
                        _ => None,
                    };
                    let status = if running {
                        let elapsed = self.command_blocks.iter().rev().find(|b| b.running)
                            .map(|b| b.started.elapsed().as_secs()).unwrap_or(0);
                        let frames = ["⠋","⠙","⠹","⠸","⠼","⠴","⠦","⠧","⠇","⠏"];
                        Some((format!("{} {elapsed}s", frames[(elapsed as usize) % frames.len()]), muted))
                    } else if let Some(block) = self.command_blocks.last() {
                        block.exit_code.map(|code| {
                            let secs = block.duration.map(|d| d.as_secs_f32()).unwrap_or(0.);
                            if code == 0 { (format!("✔ {secs:.1}s"), success) }
                            else if code == design::STOPPED { (format!("■ {secs:.1}s"), muted) }
                            else { (format!("✘ {code} {secs:.1}s"), error) }
                        })
                    } else { None };
                    let style = self.command_input.prompt_style;
                    // Draw the input in its own area: centred, and halfway up
                    // the window while there is nothing above it yet.
                    let empty = block_spans.is_empty() && blank_screen;
                    let inset = self.input_area(empty, running, layout.rows);
                    if inset != self.input_inset {
                        self.input_inset = inset;
                        self.damage_tracker.frame().mark_fully_damaged();
                        self.damage_tracker.next_frame().mark_fully_damaged();
                    }
                    // A new empty tab writes its greeting.
                    if inset.1 > 0 && !self.welcome_shown {
                        self.anim.start(anim::Motion::Welcome);
                    }
                    self.welcome_shown = inset.1 > 0;
                    let window_size = size_info;
                    self.menu_ceiling = window_size.padding_y();
                    self.input_shift = 0.;
                    let size_info = self.input_size();
                    let cols = size_info.columns();
                    let inset_px = inset.0 as f32 * cell_w;
                    let card_x = size_info.sidebar() + margin;
                    let card_w_px =
                        size_info.width() - inset_px - size_info.sidebar() - 2. * margin;
                    let row_y = |line: usize| size_info.padding_y() + line as f32 * cell_h;
                    // The card starts just under the output and, when docked,
                    // ends a margin above the window's edge. Its text is
                    // centred between the two.
                    let lines = self.input_lines(&size_info) as f32;
                    let above = layout.input_row - layout.chip_row;
                    let content = if style == PromptStyle::Warp {
                        (lines + above as f32 + self.prompt_air()) * cell_h
                    } else {
                        (above as f32 + lines + 0.5) * cell_h
                    };
                    let card_top = row_y(bar_line) + (0.3 * cell_h).max(6. * scale);
                    let card_bottom = if inset.1 == 0 {
                        size_info.height() - margin
                    } else {
                        let padding = shape::current().get(shape::Field::InputPadding) as f32;
                        card_top + content + (1.4 + 2. * padding) * cell_h
                    };
                    let text_top = card_top + (card_bottom - card_top - content) / 2.;
                    let drawn_top = if style == PromptStyle::Warp {
                        // The first row of text, after the line above it.
                        row_y(bar_line) - self.prompt_air() * cell_h
                    } else {
                        row_y(bar_line + layout.chip_row)
                    };
                    self.input_shift = (text_top - drawn_top).round();
                    self.input_card = Some(tabs::Area {
                        x: card_x,
                        y: card_top,
                        width: card_w_px,
                        height: card_bottom - card_top,
                    });
                    let (card_top, card_bottom) = self.grown((card_top, card_bottom), inset);
                    if inset.1 > 0 {
                        self.draw_welcome(card_top, card_bottom);
                    }
                    let size_info = self.input_size();
                    let row_y = |line: usize| size_info.padding_y() + line as f32 * cell_h;
                    self.size_info = size_info;
                    self.renderer.resize(&size_info);
                    if style == PromptStyle::Warp {
                        let show_prompt = !self.shell_prompt;
                        let point = self.draw_warp_input(
                            base_line,
                            show_prompt.then_some((cwd_label.as_str(), branch.as_deref())),
                            running,
                            popup_n,
                            (card_top, card_bottom),
                        );
                        command_ime_point = Some(point);
                        if !self.cursor_hidden && self.caret_in_view && !running {
                            let color = self.ui().accent;
                            rects.push(self.caret(point, &size_info, color));
                        }
                    } else {
                        let mut chips: Vec<(String, crate::display::color::Rgb)> = Vec::new();
                        // A prompt drawn by the shell already shows where we are.
                        let own = self.own_prompt(cols).filter(|_| !self.shell_prompt);
                        if own.is_some() {
                            // Its lines are drawn below, each on its own row.
                        } else if !self.shell_prompt || running {
                            match style {
                                // Drawn by `draw_warp_input`.
                                PromptStyle::Warp => {},
                                PromptStyle::Lean => {
                                    chips.push((format!("  {cwd_label}  "), fg));
                                    if let Some(b) = &branch { chips.push((format!("  on  {b}  "), accent)); }
                                    if let Some(r) = &runtime { chips.push((format!("  {r}  "), muted)); }
                                    if std::env::var_os("SSH_CONNECTION").is_some() {
                                        chips.push(("  ssh  ".to_string(), error));
                                    }
                                },
                                PromptStyle::Powerline => {
                                    chips.push((format!("  {user_label}  "), fg));
                                    chips.push((format!("  {cwd_label}  "), accent));
                                    if let Some(b) = &branch { chips.push((format!("   {b} ±  "), success)); }
                                },
                                PromptStyle::Arrow => {
                                    let base = cwd_label.rsplit('/').next().unwrap_or(&cwd_label);
                                    chips.push((format!("  {base}  "), fg));
                                    if let Some(b) = &branch { chips.push((format!("  git:({b})  "), accent)); }
                                },
                                PromptStyle::Boxed => {
                                    chips.push((format!("╭─ {cwd_label} ─"), fg));
                                    if let Some(b) = &branch { chips.push((format!("─  {b} ─"), accent)); }
                                },
                                PromptStyle::Connected => {
                                    chips.push((format!("╭─ {cwd_label}  "), fg));
                                    if let Some(b) = &branch { chips.push((format!("  {b}  "), accent)); }
                                },
                                PromptStyle::Shell => {
                                    chips.push((format!("  {cwd_label}  "), muted));
                                },
                            }
                        }
                        if let Some((label, color)) = status.filter(|_| own.is_none()) {
                            chips.push((format!("  {label}  "), color));
                        }

                        // Chips sit on cell columns so their fill matches the text.
                        let mut placed: Vec<(usize, String, crate::display::color::Rgb)> = Vec::new();
                        let gap = usize::from(style != PromptStyle::Powerline);
                        let mut next_col = 0;
                        for (label, color) in &chips {
                            let text: String = label.trim().chars().take(34).collect();
                            let label = format!(" {text} ");
                            let len = label.chars().count();
                            if next_col + len > cols {
                                break;
                            }
                            placed.push((next_col, label, *color));
                            next_col += len + gap;
                        }

                        let mut card_rects = Vec::new();
                        let add_card = |rects: &mut Vec<RenderRect>, y: f32, h: f32, radius: f32| {
                            rects.push(RenderRect::rounded(card_x, y, card_w_px, h, border, 1., radius));
                            rects.push(RenderRect::rounded(
                                card_x + scale,
                                y + scale,
                                card_w_px - 2. * scale,
                                h - 2. * scale,
                                panel,
                                1.,
                                radius - scale,
                            ));
                        };
                        let card_h = card_bottom - card_top;
                        add_card(&mut card_rects, card_top, card_h, shape::current().px(shape::Field::InputRadius, scale));
                        let pills = matches!(style, PromptStyle::Lean | PromptStyle::Shell | PromptStyle::Powerline);
                        if pills {
                            for (i, (col, label, _)) in placed.iter().enumerate() {
                                let fill = if style == PromptStyle::Powerline && i % 2 == 1 {
                                    border
                                } else {
                                    panel_sel
                                };
                                card_rects.push(RenderRect::rounded(
                                    size_info.padding_x() + *col as f32 * cell_w,
                                    row_y(bar_line + layout.chip_row) - 2. * scale,
                                    label.chars().count() as f32 * cell_w,
                                    cell_h + 4. * scale,
                                    fill,
                                    1.,
                                    if style == PromptStyle::Powerline { 0. } else { 6. * scale },
                                ));
                            }
                        }
                        // Input field: two cells tall with the text centred.
                        let field_y = row_y(bar_line + layout.input_row) - 0.5 * cell_h;
                        // The extra padding surrounds the field, not its text.
                        let padding = layout.chip_row - 1;
                        let context = layout.input_row - layout.chip_row - 1;
                        let field_h = (layout.rows - 2 - context - 2 * padding) as f32 * cell_h;
                        let field_x = card_x + 8. * scale;
                        let field_w = card_w_px - 16. * scale;
                        card_rects.push(RenderRect::rounded(
                            field_x,
                            field_y,
                            field_w,
                            field_h,
                            if running { border } else { mix(panel, accent, 0.65) },
                            1.,
                            shape::current().px(shape::Field::InputRadius, scale) * 0.7,
                        ));
                        card_rects.push(RenderRect::rounded(
                            field_x + scale,
                            field_y + scale,
                            field_w - 2. * scale,
                            field_h - 2. * scale,
                            dark,
                            1.,
                            (shape::current().px(shape::Field::InputRadius, scale) * 0.7 - scale).max(0.),
                        ));
                        let text_col = INPUT_TEXT_COL;
                        self.command_input.text_col = text_col;
                        let mut labels = Vec::new();
                        if let Some(own) = &own {
                            let lines: Vec<_> = own.above.iter().chain([&own.inline]).collect();
                            // The lines nearest to the command, when not all have room.
                            let skip = lines.len().saturating_sub(context);
                            for (row, line) in lines.into_iter().skip(skip).enumerate() {
                                let y = row_y(bar_line + layout.chip_row + row);
                                self.prompt_line(&mut card_rects, &mut labels, line, y, panel);
                            }
                        }
                        self.renderer.draw_rects(&size_info, &metrics, card_rects);
                        for (text, x, y, color) in &labels {
                            self.draw_text_at(text, *x, *y, *color);
                        }
                        self.renderer.resize(&self.size_info);

                        let mut offset = layout.popup_rows;

                        // Context chip labels.
                        offset += layout.chip_row;
                        for (col, label, color) in &placed {
                            self.draw_bar_at_col(label, offset, *col, *color, panel_sel);
                        }
                        offset += layout.input_row - layout.chip_row;

                        self.draw_bar_at_col(
                            self.command_input.prompt_style.symbol(),
                            offset,
                            2,
                            if running { muted } else { accent },
                            dark,
                        );
                        let visible_cols = cols.saturating_sub(text_col + 3).max(8);
                        let point = self.draw_editor(
                            base_line,
                            offset,
                            text_col,
                            visible_cols,
                            running,
                            dark,
                        );
                        if popup_n > 0 {
                            self.draw_menu(base_line, popup_n, point.column.0);
                        }
                        command_ime_point = Some(point);
                        if !self.cursor_hidden && self.caret_in_view && !running {
                            rects.push(self.caret(point, &size_info, accent));
                        }
                    }
                    self.size_info = window_size;
                    self.renderer.resize(&window_size);
                }
                if command_ime_point.is_some() {
                    // Back to the whole window after a centred input.
                    let (columns, lines) = self.input_inset;
                    command_ime_point.map(|point| {
                        Point::new(point.line.saturating_sub(lines), point.column + columns)
                    })
                } else {
                    let num_lines = self.size_info.screen_lines();
                    match vi_cursor_viewport_point {
                        None => term::point_to_viewport(display_offset, cursor_point)
                            .filter(|point| point.line < num_lines),
                        point => point,
                    }
                }
            },
        };

        // Handle IME.
        if self.ime.is_enabled() {
            if let Some(point) = ime_position {
                let (fg, bg) = if search_state.regex().is_some() {
                    (config.colors.footer_bar_foreground(), config.colors.footer_bar_background())
                } else {
                    (foreground_color, background_color)
                };

                self.draw_ime_preview(point, fg, bg, &mut rects, config);
            }
        }

        if let Some(message) = message_buffer.message() {
            let search_offset = SEARCH_ROWS * usize::from(search_state.regex().is_some());
            let text = message.text(&size_info);

            // Create a new rectangle for the background.
            let start_line = size_info.screen_lines() + search_offset;
            let y = size_info.cell_height().mul_add(start_line as f32, size_info.padding_y());

            let bg = match message.ty() {
                MessageType::Error => config.colors.normal.red,
                MessageType::Warning => config.colors.normal.yellow,
            };

            let x = 0;
            let width = size_info.width() as i32;
            let height = (size_info.height() - y) as i32;
            let message_bar_rect =
                RenderRect::new(x as f32, y, width as f32, height as f32, bg, 1.);

            // Push message_bar in the end, so it'll be above all other content.
            rects.push(message_bar_rect);

            // Always damage message bar, since it could have messages of the same size in it.
            self.damage_tracker.frame().add_viewport_rect(&size_info, x, y as i32, width, height);

            // Draw rectangles.
            self.renderer.draw_rects(&size_info, &metrics, rects);

            // Relay messages to the user.
            let glyph_cache = &mut self.glyph_cache;
            let fg = config.colors.primary.background;
            for (i, message_text) in text.iter().enumerate() {
                let point = Point::new(start_line + i, Column(0));
                self.renderer.draw_string(
                    point,
                    fg,
                    bg,
                    message_text.chars(),
                    &size_info,
                    glyph_cache,
                );
            }
        } else {
            // Draw rectangles.
            self.renderer.draw_rects(&size_info, &metrics, rects);
        }

        if self.settings_active() {
            self.draw_settings();
        }
        self.draw_tab_bar();
        self.draw_menu_leaving();
        self.draw_palette();
        self.draw_shell_menu();
        self.draw_close_prompt();

        self.draw_render_timer(config);

        // Draw hyperlink uri preview.
        if has_highlighted_hint {
            let cursor_point = vi_cursor_point.or(Some(cursor_point));
            self.draw_hyperlink_preview(config, cursor_point, display_offset);
        }

        // Notify winit that we're about to present.
        self.window.pre_present_notify();

        // Highlight damage for debugging.
        if self.damage_tracker.debug {
            let damage = self.damage_tracker.shape_frame_damage(self.size_info.into());
            let mut rects = Vec::with_capacity(damage.len());
            self.highlight_damage(&mut rects);
            self.renderer.draw_rects(&self.size_info, &metrics, rects);
        }

        // Clearing debug highlights from the previous frame requires full redraw.
        self.swap_buffers();

        if matches!(self.raw_window_handle, RawWindowHandle::Xcb(_) | RawWindowHandle::Xlib(_)) {
            // On X11 `swap_buffers` does not block for vsync. However the next OpenGl command
            // will block to synchronize (this is `glClear` in Alacritty), which causes a
            // permanent one frame delay.
            self.renderer.finish();
        }

        // XXX: Request the new frame after swapping buffers, so the
        // time to finish OpenGL operations is accounted for in the timeout.
        if !matches!(self.raw_window_handle, RawWindowHandle::Wayland(_)) {
            self.request_frame(scheduler);
        }

        self.damage_tracker.swap_damage();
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

    /// Update the mouse/vi mode cursor hint highlighting.
    ///
    /// This will return whether the highlighted hints changed.
    pub fn update_highlighted_hints<T>(
        &mut self,
        term: &Term<T>,
        config: &UiConfig,
        mouse: &Mouse,
        modifiers: ModifiersState,
    ) -> bool {
        // Update vi mode cursor hint.
        let vi_highlighted_hint = if term.mode().contains(TermMode::VI) {
            let mods = ModifiersState::all();
            let point = term.vi_mode_cursor.point;
            hint::highlighted_at(term, config, point, mods)
        } else {
            None
        };
        let mut dirty = vi_highlighted_hint != self.vi_highlighted_hint;
        self.vi_highlighted_hint = vi_highlighted_hint;
        self.vi_highlighted_hint_age = 0;

        // Force full redraw if the vi mode highlight was cleared.
        if dirty {
            self.damage_tracker.frame().mark_fully_damaged();
        }

        // Abort if mouse highlighting conditions are not met.
        if !self.window.mouse_visible()
            || !mouse.inside_text_area
            || !term.selection.as_ref().is_none_or(Selection::is_empty)
        {
            if self.highlighted_hint.take().is_some() {
                self.damage_tracker.frame().mark_fully_damaged();
                dirty = true;
            }
            return dirty;
        }

        // Find highlighted hint at mouse position.
        let point = mouse.point(&self.size_info, term.grid().display_offset());
        let highlighted_hint = hint::highlighted_at(term, config, point, modifiers);

        // Update cursor shape.
        if highlighted_hint.is_some() {
            // If mouse changed the line, we should update the hyperlink preview, since the
            // highlighted hint could be disrupted by the old preview.
            dirty = self.hint_mouse_point.is_some_and(|p| p.line != point.line);
            self.hint_mouse_point = Some(point);
            self.window.set_mouse_cursor(CursorIcon::Pointer);
        } else if self.highlighted_hint.is_some() {
            self.hint_mouse_point = None;
            if term.mode().intersects(TermMode::MOUSE_MODE) && !term.mode().contains(TermMode::VI) {
                self.window.set_mouse_cursor(CursorIcon::Default);
            } else {
                self.window.set_mouse_cursor(CursorIcon::Text);
            }
        }

        let mouse_highlight_dirty = self.highlighted_hint != highlighted_hint;
        dirty |= mouse_highlight_dirty;
        self.highlighted_hint = highlighted_hint;
        self.highlighted_hint_age = 0;

        // Force full redraw if the mouse cursor highlight was changed.
        if mouse_highlight_dirty {
            self.damage_tracker.frame().mark_fully_damaged();
        }

        dirty
    }

    #[inline(never)]
    fn draw_ime_preview(
        &mut self,
        point: Point<usize>,
        fg: Rgb,
        bg: Rgb,
        rects: &mut Vec<RenderRect>,
        config: &UiConfig,
    ) {
        let preedit = match self.ime.preedit() {
            Some(preedit) => preedit,
            None => {
                // In case we don't have preedit, just set the popup point.
                self.window.update_ime_position(point, &self.size_info);
                return;
            },
        };

        let num_cols = self.size_info.columns();

        // Get the visible preedit.
        let visible_text: String = match (preedit.cursor_byte_offset, preedit.cursor_end_offset) {
            (Some(byte_offset), Some(end_offset)) if end_offset.0 > num_cols => StrShortener::new(
                &preedit.text[byte_offset.0..],
                num_cols,
                ShortenDirection::Right,
                Some(SHORTENER),
            ),
            _ => {
                StrShortener::new(&preedit.text, num_cols, ShortenDirection::Left, Some(SHORTENER))
            },
        }
        .collect();

        let visible_len = visible_text.chars().count();

        let end = cmp::min(point.column.0 + visible_len, num_cols);
        let start = end.saturating_sub(visible_len);

        let start = Point::new(point.line, Column(start));
        let end = Point::new(point.line, Column(end - 1));

        let glyph_cache = &mut self.glyph_cache;
        let metrics = glyph_cache.font_metrics();

        self.renderer.draw_string(
            start,
            fg,
            bg,
            visible_text.chars(),
            &self.size_info,
            glyph_cache,
        );

        // Damage preedit inside the terminal viewport.
        if point.line < self.size_info.screen_lines() {
            let damage = LineDamageBounds::new(start.line, 0, num_cols);
            self.damage_tracker.frame().damage_line(damage);
            self.damage_tracker.next_frame().damage_line(damage);
        }

        // Add underline for preedit text.
        let underline = RenderLine { start, end, color: fg };
        rects.extend(underline.rects(Flags::UNDERLINE, &metrics, &self.size_info));

        let ime_popup_point = match preedit.cursor_end_offset {
            Some(cursor_end_offset) => {
                // Use hollow block when multiple characters are changed at once.
                let (shape, width) = if let Some(width) =
                    NonZeroU32::new((cursor_end_offset.0 - cursor_end_offset.1) as u32)
                {
                    (CursorShape::HollowBlock, width)
                } else {
                    (CursorShape::Beam, NonZeroU32::new(1).unwrap())
                };

                let cursor_column = Column(
                    (end.column.0 as isize - cursor_end_offset.0 as isize + 1).max(0) as usize,
                );
                let cursor_point = Point::new(point.line, cursor_column);
                let cursor = RenderableCursor::new(cursor_point, shape, fg, width);
                rects.extend(cursor.rects(&self.size_info, config.cursor.thickness()));
                cursor_point
            },
            _ => end,
        };

        self.window.update_ime_position(ime_popup_point, &self.size_info);
    }

    /// Draw preview for the currently highlighted `Hyperlink`.
    #[inline(never)]
    fn draw_hyperlink_preview(
        &mut self,
        config: &UiConfig,
        cursor_point: Option<Point>,
        display_offset: usize,
    ) {
        let num_cols = self.size_info.columns();
        let uris: Vec<_> = self
            .highlighted_hint
            .iter()
            .chain(&self.vi_highlighted_hint)
            .filter_map(|hint| hint.hyperlink().map(|hyperlink| hyperlink.uri()))
            .map(|uri| StrShortener::new(uri, num_cols, ShortenDirection::Right, Some(SHORTENER)))
            .collect();

        if uris.is_empty() {
            return;
        }

        // The maximum amount of protected lines including the ones we'll show preview on.
        let max_protected_lines = uris.len() * 2;

        // Lines we shouldn't show preview on, because it'll obscure the highlighted hint.
        let mut protected_lines = Vec::with_capacity(max_protected_lines);
        if self.size_info.screen_lines() > max_protected_lines {
            // Prefer to show preview even when it'll likely obscure the highlighted hint, when
            // there's no place left for it.
            protected_lines.push(self.hint_mouse_point.map(|point| point.line));
            protected_lines.push(cursor_point.map(|point| point.line));
        }

        // Find the line in viewport we can draw preview on without obscuring protected lines.
        let viewport_bottom = self.size_info.bottommost_line() - Line(display_offset as i32);
        let viewport_top = viewport_bottom - (self.size_info.screen_lines() - 1);
        let uri_lines = (viewport_top.0..=viewport_bottom.0)
            .rev()
            .map(|line| Some(Line(line)))
            .filter_map(|line| {
                if protected_lines.contains(&line) {
                    None
                } else {
                    protected_lines.push(line);
                    line
                }
            })
            .take(uris.len())
            .flat_map(|line| term::point_to_viewport(display_offset, Point::new(line, Column(0))));

        let fg = config.colors.footer_bar_foreground();
        let bg = config.colors.footer_bar_background();
        for (uri, point) in uris.into_iter().zip(uri_lines) {
            // Damage the uri preview.
            let damage = LineDamageBounds::new(point.line, point.column.0, num_cols);
            self.damage_tracker.frame().damage_line(damage);

            // Damage the uri preview for the next frame as well.
            self.damage_tracker.next_frame().damage_line(damage);

            self.renderer.draw_string(point, fg, bg, uri, &self.size_info, &mut self.glyph_cache);
        }
    }

    /// Flat, full-width input with a coloured prompt and a floating
    /// suggestion menu. Returns the cursor position.
    /// One line of the shell's own prompt, in its colours.
    fn prompt_line(
        &self,
        rects: &mut Vec<RenderRect>,
        labels: &mut Vec<(String, f32, f32, crate::display::color::Rgb)>,
        spans: &[shell_prompt::Span],
        y: f32,
        panel: crate::display::color::Rgb,
    ) {
        let size = self.size_info;
        let (cols, cell_w) = (size.columns(), size.cell_width());
        let paint = |paint| match paint {
            shell_prompt::Paint::Index(index) => self.colors[usize::from(index)],
            shell_prompt::Paint::Rgb(rgb) => rgb,
        };
        let mut col = 0;
        for span in spans {
            let mut used = col;
            let text: String = span
                .text
                .chars()
                .take_while(|c| {
                    used += unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
                    used <= cols
                })
                .collect();
            let wide = used.min(cols) - col;
            let x = size.padding_x() + col as f32 * cell_w;
            let mut color = span.style.fg.map_or(self.colors[NamedColor::Foreground], paint);
            let mut back = span.style.bg.map(paint);
            if span.style.reverse {
                (color, back) = (back.unwrap_or(panel), Some(color));
            }
            if let Some(back) = back {
                let width = wide as f32 * cell_w;
                rects.push(RenderRect::rounded(x, y, width, size.cell_height(), back, 1., 0.));
            }
            labels.push((text, x, y, color));
            col += wide;
        }
    }

    fn draw_warp_input(
        &mut self,
        base_line: usize,
        prompt: Option<(&str, Option<&str>)>,
        running: bool,
        popup_n: usize,
        // Top and bottom of the card.
        card: (f32, f32),
    ) -> Point<usize> {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let cell_h = size.cell_height();
        let cols = size.columns();
        let layout = input_layout(
            PromptStyle::Warp,
            popup_n,
            self.input_lines(&self.size_info),
            self.prompt_above(),
        );
        let row_y = |line: usize| size.padding_y() + line as f32 * cell_h;

        let colors = self.colors;
        let bg = colors[NamedColor::Background];
        let fg = colors[NamedColor::Foreground];
        let green = colors[NamedColor::Green];
        let magenta = colors[NamedColor::Magenta];
        self.menu_floor = card.0;

        let mut rects = Vec::new();
        let left = size.sidebar();
        let inset_px = self.input_inset.0 as f32 * size.cell_width();
        let width = size.width() - inset_px - left;
        let alpha = self.panel_alpha();
        // A floating card around the prompt and the command.
        let line = scale.max(1.);
        let margin = shape::current().px(shape::Field::Margin, scale);
        let (card_x, card_w) = (left + margin, width - 2. * margin);
        // Centred or docked it is the same card.
        let (card_y, card_h) = (card.0, card.1 - card.0);
        let panel = mix(bg, fg, 0.045);
        let ui = self.ui();
        // Bright while the window has the keyboard, red after a failure.
        let lit = {
            let t = self.anim.progress(anim::Motion::Focus);
            if self.focused { t } else { 1. - t }
        };
        let failed = self.command_input.text.is_empty()
            && design::failed(self.last_exit_code);
        let hue = if failed { ui.error } else { ui.accent };
        let edge = if running {
            mix(bg, fg, 0.16)
        } else {
            mix(mix(bg, fg, 0.18), mix(bg, hue, 0.6), lit)
        };
        let radius = shape::current().px(shape::Field::InputRadius, scale);
        let ring = 3. * scale;
        {
            if !running {
                rects.push(RenderRect::rounded(
                    card_x - ring,
                    card_y - ring,
                    card_w + 2. * ring,
                    card_h + 2. * ring,
                    mix(bg, hue, 0.15),
                    alpha * lit,
                    radius + ring,
                ));
            }
            rects.push(RenderRect::rounded(card_x, card_y, card_w, card_h, edge, 1., radius));
            rects.push(RenderRect::rounded(
                card_x + line,
                card_y + line,
                card_w - 2. * line,
                card_h - 2. * line,
                panel,
                1.,
                radius - line,
            ));
        }

        // Where we are, the way the shell would say it.
        let chip_line = layout.popup_rows + layout.chip_row;
        let mut labels = Vec::new();
        // The user's own prompt takes the place of ours.
        let own = match (prompt, self.shell_ps.as_deref()) {
            (Some(_), Some(_)) => self.own_prompt(cols),
            _ => None,
        };
        let text_col = own.as_ref().map_or(0, |own| shell_prompt::width(&own.inline));
        self.command_input.text_col = text_col;
        let mut pieces = Vec::new();
        if let Some(own) = &own {
            // The lines nearest to the command, when not all have room.
            let skip = own.above.len().saturating_sub(layout.input_row);
            for (row, line) in own.above.iter().skip(skip).enumerate() {
                pieces.push((line.as_slice(), row_y(base_line + chip_line + row)));
            }
            let y = row_y(base_line + layout.popup_rows + layout.input_row);
            pieces.push((own.inline.as_slice(), y));
        }
        for (spans, y) in pieces {
            self.prompt_line(&mut rects, &mut labels, spans, y, panel);
        }
        if let Some((cwd, branch)) = prompt.filter(|_| own.is_none()) {
            let cell_w = size.cell_width();
            // Lifted a little, to leave air above the command.
            let y = row_y(base_line + chip_line) - self.prompt_air() * cell_h;
            let yellow = colors[NamedColor::Yellow];
            let mut parts = vec![(cwd.to_string(), magenta)];
            if let Some(branch) = branch {
                parts.push((" git:(".into(), green));
                parts.push((branch.to_string(), yellow));
                parts.push((")".into(), green));
            }
            let mut col = 0;
            for (text, color) in parts {
                let text: String = text.chars().take(cols.saturating_sub(col)).collect();
                let len = text.chars().count();
                labels.push((text, size.padding_x() + col as f32 * cell_w, y, color));
                col += len;
            }
        }
        // At the right: the branch and how the last command went.
        if !running {
            let y = row_y(base_line + layout.popup_rows + layout.input_row);
            let mut right = size.width() - size.padding_right();
            // The bar of a long command keeps the edge to itself.
            if self.command_input.line_count() > self.input_lines(&size) {
                let edge = size.width() - inset_px - margin;
                right = right.min(edge - 14. * scale - 0.8 * size.cell_width());
            }
            let shown = own.as_ref().map(|own| shell_prompt::visible(own, cols));
            let place = prompt.zip(shown.as_deref()).map(|((_, branch), shown)| (branch, shown));
            self.input_chips(&mut rects, &mut labels, place, text_col, (right, y), panel);
        }
        self.renderer.draw_rects(&size, &metrics, rects);

        for (text, x, y, color) in &labels {
            self.draw_text_at(text, *x, *y, *color);
        }
        self.renderer.resize(&self.size_info);

        let offset = layout.popup_rows + layout.input_row;
        let visible_cols = cols.saturating_sub(text_col + 1).max(8);
        let point =
            self.draw_editor(base_line, offset, text_col, visible_cols, running, panel);

        if popup_n > 0 {
            self.draw_menu(base_line, popup_n, point.column.0);
        }

        point
    }

    /// Note which letters are new since the last frame.
    fn note_typing(&mut self, text: &str) {
        if text == self.typed_text {
            let now = self.anim.now();
            let anim = &self.anim;
            self.typed_new.retain(|(_, _, at)| anim.since(*at, anim::Motion::Type) < 1. && *at <= now);
            return;
        }
        match inserted(&self.typed_text, text) {
            Some((at, count)) => {
                for new in &mut self.typed_new {
                    if new.0 >= at {
                        new.0 += count;
                    }
                }
                self.typed_new.push((at, count, self.anim.now()));
                self.anim.start(anim::Motion::Type);
            },
            None => self.typed_new.clear(),
        }
        self.typed_text = text.to_string();
    }

    /// The command being typed: syntax colours, flag tags, selection and
    /// suggestion, one row per line. Returns the cursor position.
    #[allow(clippy::too_many_arguments)]
    fn draw_editor(
        &mut self,
        base_line: usize,
        offset: usize,
        text_col: usize,
        visible_cols: usize,
        running: bool,
        bg: crate::display::color::Rgb,
    ) -> Point<usize> {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cell_w, cell_h) = (size.cell_width(), size.cell_height());
        let first_row = base_line + offset;
        let row_y = |line: usize| size.padding_y() + (first_row + line) as f32 * cell_h;

        let fg = self.colors[NamedColor::Foreground];
        let green = self.colors[NamedColor::Green];
        let yellow = self.colors[NamedColor::Yellow];
        let pale_blue = self.colors[NamedColor::BrightBlue];
        let ui = self.ui();

        // Typing keeps the cursor in view; the wheel may leave it behind.
        let shown = self.input_lines(&size);
        self.input_columns = visible_cols;
        let ci = &mut self.command_input;
        let (cursor_line, _) = ci.line_col(ci.cursor);
        let cursor_col = design::width(&ci.line_before_cursor());
        let held = ci.view_held.is_some_and(|held| held == (ci.cursor, ci.text.len()));
        let shown = shown.min(ci.line_count());
        ci.view_line = ci.view_line.min(ci.line_count() - shown);
        if !held {
            ci.view_held = None;
            ci.view_start = ci.view_start.min(cursor_col);
            if cursor_col >= ci.view_start + visible_cols {
                ci.view_start = cursor_col + 1 - visible_cols;
            }
            ci.view_line = ci.view_line.min(cursor_line);
            if cursor_line >= ci.view_line + shown {
                ci.view_line = cursor_line + 1 - shown;
            }
        }
        let count = ci.line_count();
        let in_view = (ci.view_line..ci.view_line + shown).contains(&cursor_line)
            && (ci.view_start..=ci.view_start + visible_cols).contains(&cursor_col);
        let (view, view_line) = (ci.view_start, ci.view_line);
        let text = ci.text.clone();
        let selection = ci.selection_range();
        let ghost = ci.suggestion().unwrap_or_default();
        let hint = ci.next_hint();
        let shell = ci.shell.clone();
        let caret_index = ci.cursor;
        self.note_typing(&text);
        self.caret_in_view = in_view;
        // It fades in once; while typing goes on it only changes its words.
        let line = if ghost.is_empty() { String::new() } else { format!("{text}{ghost}") };
        if line != self.ghost_line {
            if !line.is_empty() && self.ghost_line.is_empty() {
                self.anim.start(anim::Motion::Ghost);
            }
            self.ghost_line = line;
        }
        let ghost_color = mix(bg, fg, 0.38 * self.anim.progress(anim::Motion::Ghost));

        let cursor = Point::new(
            first_row + cursor_line.saturating_sub(view_line).min(shown - 1),
            Column((text_col + cursor_col.saturating_sub(view)).min(size.columns().saturating_sub(1))),
        );
        if text.is_empty() && !ghost.is_empty() && !running {
            let shown = design::fit(&ghost.replace('\n', " ↵ "), visible_cols);
            let end = design::width(&shown);
            self.draw_bar_at_col(&shown, offset, text_col, ghost_color, bg);
            if end + design::width(hint) <= visible_cols {
                let color = mix(bg, ui.accent, 0.75 * self.anim.progress(anim::Motion::Ghost));
                self.draw_bar_at_col(hint, offset, text_col + end, color, bg);
            }
            return cursor;
        }
        if text.is_empty() {
            let hint = if running { "Running — keys go to the program" } else { "Type a command…" };
            self.draw_bar_at_col(hint, offset, text_col, ui.muted, bg);
            return cursor;
        }

        // Characters `from..to` of a line which are inside the view.
        let clip = |line: &[char], from: usize, to: usize| -> Option<(usize, String)> {
            let wide = |c: &char| unicode_width::UnicodeWidthChar::width(*c).unwrap_or(0);
            let mut column: usize = line[..from.min(line.len())].iter().map(wide).sum();
            let mut part: Option<(usize, String)> = None;
            for c in &line[from.min(line.len())..to.min(line.len())] {
                if column >= view && column + wide(c) <= view + visible_cols {
                    part.get_or_insert((column - view, String::new())).1.push(*c);
                }
                column += wide(c);
            }
            part
        };
        let col_x = |col: usize| size.padding_x() + (text_col + col) as f32 * cell_w;

        let lines: Vec<&str> = text.split('\n').collect();
        let mut rects = Vec::new();
        let mut words: Vec<(usize, usize, String, crate::display::color::Rgb)> = Vec::new();
        let mut appearing: Vec<(usize, usize, String, crate::display::color::Rgb, f32)> = Vec::new();
        let fresh: Vec<(usize, usize, f32)> = self
            .typed_new
            .iter()
            .map(|&(at, count, when)| (at, at + count, self.anim.since(when, anim::Motion::Type)))
            .filter(|new| new.2 < 1.)
            .collect();
        let mut start = 0;
        for (i, line) in lines.iter().enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let line_start = start;
            start += chars.len() + 1;
            if i < view_line || i >= view_line + shown {
                continue;
            }
            let row = i - view_line;
            for (from, len, kind) in warp::highlight(line) {
                let Some((col, part)) = clip(&chars, from, from + len) else { continue };
                // Flags stand out as filled tags.
                if kind == warp::Kind::Flag {
                    let x = col_x(col) - 0.35 * cell_w;
                    let w = (design::width(&part) as f32 + 0.7) * cell_w;
                    let y = row_y(row);
                    let fill = mix(bg, ui.accent, 0.4);
                    rects.push(RenderRect::rounded(x, y, w, cell_h, fill, 1., 4. * scale));
                }
                let color = match kind {
                    // A name the shell does not know turns red once it is done.
                    warp::Kind::Command if !shell.commands.is_empty() => {
                        let name: String = chars[from..from + len].iter().collect();
                        let open = caret_index == line_start + from + len;
                        match known_command(&name, &shell) {
                            true => green,
                            false if open => fg,
                            false => ui.error,
                        }
                    },
                    warp::Kind::Command => green,
                    warp::Kind::Subcommand => pale_blue,
                    warp::Kind::Text => yellow,
                    warp::Kind::Operator => ui.accent,
                    warp::Kind::Flag | warp::Kind::Arg => fg,
                };
                // Letters typed just now are drawn apart, as they fade in.
                let new = |i: usize| {
                    let i = line_start + i;
                    fresh.iter().rev().find(|(a, b, _)| (*a..*b).contains(&i)).map(|new| new.2)
                };
                if fresh.is_empty() || (from..from + len).all(|i| new(i).is_none()) {
                    words.push((row, col, part, color));
                    continue;
                }
                let mut at = from;
                while at < from + len {
                    let strength = new(at);
                    let end = (at..from + len).find(|&i| new(i) != strength).unwrap_or(from + len);
                    if let Some((col, part)) = clip(&chars, at, end) {
                        match strength {
                            Some(t) => appearing.push((row, col, part, color, t)),
                            None => words.push((row, col, part, color)),
                        }
                    }
                    at = end;
                }
            }
            if let Some((a, b)) = selection {
                let from = a.saturating_sub(line_start);
                let to = b.saturating_sub(line_start);
                if let Some((col, part)) = clip(&chars, from, to) {
                    rects.push(RenderRect::rounded(
                        col_x(col),
                        row_y(row),
                        design::width(&part) as f32 * cell_w,
                        cell_h,
                        mix(bg, ui.accent, 0.35),
                        1.,
                        2. * scale,
                    ));
                }
            }
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (row, col, part, color) in words {
            self.draw_bar_at_col(&part, offset + row, text_col + col, color, bg);
        }
        if !appearing.is_empty() {
            for (row, col, part, color, t) in appearing {
                let rise = ((1. - t) * 3. * scale).round();
                let shade = mix(bg, color, 0.35 + 0.65 * t);
                self.draw_text_at(&part, col_x(col), row_y(row) + rise, shade);
            }
            self.renderer.resize(&size);
        }

        // Marks at the edges say that a long line goes on.
        for (row, line) in lines.iter().skip(view_line).take(shown).enumerate() {
            let wide = design::width(line);
            if view > 0 && text_col > 0 && wide > 0 {
                self.draw_bar_at_col("‹", offset + row, text_col - 1, ui.accent, bg);
            }
            if wide > view + visible_cols {
                let at = (text_col + visible_cols).min(size.columns().saturating_sub(1));
                self.draw_bar_at_col("›", offset + row, at, ui.accent, bg);
            }
        }
        // How much there is, and which part of it is shown.
        if let Some(card) = self.input_card.filter(|_| count > shown) {
            let (top, tall) = (row_y(0), shown as f32 * cell_h);
            let wide = (4. * scale).max(3.);
            let track = tabs::Area { x: card.x + card.width - wide - 5. * scale, y: top, width: wide, height: tall };
            let thumb = (tall * shown as f32 / count as f32).max(14. * scale).min(tall);
            let along = view_line as f32 / (count - shown) as f32;
            let thumb = tabs::Area { y: top + (tall - thumb) * along, height: thumb, ..track };
            let mut rects = Vec::new();
            design::fill(&mut rects, track, mix(bg, fg, 0.07), wide / 2.);
            design::fill(&mut rects, thumb, mix(bg, fg, 0.35), wide / 2.);
            self.renderer.draw_rects(&size, &metrics, rects);
        }

        // The suggestion follows the last line.
        let last = lines.len() - 1;
        if last >= view_line && last < view_line + shown {
            let wide = design::width(lines[last]);
            let ghost = if wide < view { "" } else { ghost.as_str() };
            let end = wide.saturating_sub(view);
            let first = ghost.split('\n').next().unwrap_or_default();
            let ghost = design::fit(first, visible_cols.saturating_sub(end));
            let color = ghost_color;
            self.draw_bar_at_col(&ghost, offset + last - view_line, text_col + end, color, bg);
        }

        cursor
    }

    fn draw_bar_at_col(
        &mut self,
        text: &str,
        line_offset: usize,
        col: usize,
        fg: crate::display::color::Rgb,
        bg: crate::display::color::Rgb,
    ) {
        let num_cols = self.size_info.columns();
        let _ = num_cols;
        // Anchor to window bottom regardless of grid reservation, so the
        // bar can never slide below the visible area.
        let total_lines = ((self.size_info.height()
            - self.size_info.padding_y()
            - self.size_info.padding_bottom())
            / self.size_info.cell_height()) as usize;
        let base = total_lines.saturating_sub(self.command_footer_lines + self.command_popup_rows);
        let point = Point::new(base + line_offset, Column(col));
        self.renderer.draw_string_alpha(
            point,
            fg,
            bg,
            0.0,
            design::cells(text),
            &self.size_info,
            &mut self.glyph_cache,
        );
    }

    /// Draw render timer.
    #[inline(never)]
    fn draw_render_timer(&mut self, config: &UiConfig) {
        if !config.debug.render_timer {
            return;
        }

        let timing = format!("{:.3} usec", self.meter.average());
        let point = Point::new(self.size_info.screen_lines().saturating_sub(2), Column(0));
        let fg = config.colors.primary.background;
        let bg = config.colors.normal.red;

        // Damage render timer for current and next frame.
        let damage = LineDamageBounds::new(point.line, point.column.0, timing.len());
        self.damage_tracker.frame().damage_line(damage);
        self.damage_tracker.next_frame().damage_line(damage);

        let glyph_cache = &mut self.glyph_cache;
        self.renderer.draw_string(point, fg, bg, timing.chars(), &self.size_info, glyph_cache);
    }

    /// Draw an indicator for the position of a line in history.
    #[inline(never)]
    fn draw_line_indicator(
        &mut self,
        config: &UiConfig,
        total_lines: usize,
        obstructed_column: Option<Column>,
        line: usize,
    ) {
        let columns = self.size_info.columns();
        let text = format!("[{}/{}]", line, total_lines - 1);
        let column = Column(self.size_info.columns().saturating_sub(text.len()));
        let point = Point::new(0, column);

        // Damage the line indicator for current and next frame.
        let damage = LineDamageBounds::new(point.line, point.column.0, columns - 1);
        self.damage_tracker.frame().damage_line(damage);
        self.damage_tracker.next_frame().damage_line(damage);

        let colors = &config.colors;
        let fg = colors.line_indicator.foreground.unwrap_or(colors.primary.background);
        let bg = colors.line_indicator.background.unwrap_or(colors.primary.foreground);

        // Do not render anything if it would obscure the vi mode cursor.
        if obstructed_column.is_none_or(|obstructed_column| obstructed_column < column) {
            let glyph_cache = &mut self.glyph_cache;
            self.renderer.draw_string(point, fg, bg, text.chars(), &self.size_info, glyph_cache);
        }
    }

    /// Highlight damaged rects.
    ///
    /// This function is for debug purposes only.
    fn highlight_damage(&self, render_rects: &mut Vec<RenderRect>) {
        for damage_rect in &self.damage_tracker.shape_frame_damage(self.size_info.into()) {
            let x = damage_rect.x as f32;
            let height = damage_rect.height as f32;
            let width = damage_rect.width as f32;
            let y = damage_y_to_viewport_y(&self.size_info, damage_rect) as f32;
            let render_rect = RenderRect::new(x, y, width, height, DAMAGE_RECT_COLOR, 0.5);

            render_rects.push(render_rect);
        }
    }

    /// Check whether a hint highlight needs to be cleared.
    fn validate_hint_highlights(&mut self, display_offset: usize) {
        let frame = self.damage_tracker.frame();
        let hints = [
            (&mut self.highlighted_hint, &mut self.highlighted_hint_age, true),
            (&mut self.vi_highlighted_hint, &mut self.vi_highlighted_hint_age, false),
        ];

        let num_lines = self.size_info.screen_lines();
        for (hint, hint_age, reset_mouse) in hints {
            let (start, end) = match hint {
                Some(hint) => (*hint.bounds().start(), *hint.bounds().end()),
                None => continue,
            };

            // Ignore hints that were created this frame.
            *hint_age += 1;
            if *hint_age == 1 {
                continue;
            }

            // Convert hint bounds to viewport coordinates.
            let start = term::point_to_viewport(display_offset, start)
                .filter(|point| point.line < num_lines)
                .unwrap_or_default();
            let end = term::point_to_viewport(display_offset, end)
                .filter(|point| point.line < num_lines)
                .unwrap_or_else(|| Point::new(num_lines - 1, self.size_info.last_column()));

            // Clear invalidated hints.
            if frame.intersects(start, end) {
                if reset_mouse {
                    self.window.set_mouse_cursor(CursorIcon::Default);
                }
                frame.mark_fully_damaged();
                *hint = None;
            }
        }
    }

    /// Request a new frame for a window on Wayland.
    fn request_frame(&mut self, scheduler: &mut Scheduler) {
        // Mark that we've used a frame.
        self.window.has_frame = false;

        // Get the display vblank interval.
        let monitor_vblank_interval = 1_000_000.
            / self
                .window
                .current_monitor()
                .and_then(|monitor| monitor.refresh_rate_millihertz())
                .unwrap_or(60_000) as f64;

        // Now convert it to micro seconds.
        let monitor_vblank_interval =
            Duration::from_micros((1000. * monitor_vblank_interval) as u64);

        let swap_timeout = self.frame_timer.compute_timeout(monitor_vblank_interval);

        let window_id = self.window.id();
        let timer_id = TimerId::new(Topic::Frame, window_id);
        let event = Event::new(EventType::Frame, window_id);

        scheduler.schedule(event, swap_timeout, false, timer_id);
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

/// Calculate the cell dimensions based on font metrics.
///
/// This will return a tuple of the cell width and height.
#[inline]
fn compute_cell_size(config: &UiConfig, metrics: &crossfont::Metrics) -> (f32, f32) {
    let offset_x = f64::from(config.font.offset.x);
    let offset_y = f64::from(config.font.offset.y);
    (
        (metrics.average_advance + offset_x).floor().max(1.) as f32,
        (metrics.line_height + offset_y).floor().max(1.) as f32,
    )
}

/// Calculate the size of the window given padding, terminal dimensions and cell size.
fn window_size(
    config: &UiConfig,
    dimensions: Dimensions,
    cell_width: f32,
    cell_height: f32,
    scale_factor: f32,
) -> PhysicalSize<u32> {
    let padding = grid_padding(config, scale_factor);

    let grid_width = cell_width * dimensions.columns.max(MIN_COLUMNS) as f32;
    let grid_height = cell_height * dimensions.lines.max(MIN_SCREEN_LINES) as f32;

    let width = (padding.0).mul_add(2., grid_width).floor();
    let height = (padding.1).mul_add(2., grid_height).floor();

    PhysicalSize::new(width as u32, height as u32)
}

#[cfg(test)]
mod completion_tests {
    use super::{CommandInput, PromptStyle, completion_candidates, completion_candidates_in, input_layout, popup_start};

    #[test]
    fn several_lines_move_and_edit_by_line() {
        let mut input = CommandInput::default();
        input.insert_text("git add .\r\ngit push\x1b");
        assert_eq!(input.text, "git add .\ngit push");
        assert_eq!((input.line_count(), input.line_col(input.cursor)), (2, (1, 8)));
        assert!(input.move_line(true, false));
        assert_eq!(input.line_col(input.cursor), (0, 8));
        assert_eq!((input.line_start(), input.line_end()), (0, 9));
        // At the first line, Up is left to the history.
        assert!(!input.move_line(true, false));
        input.cursor = 3;
        input.delete_to_line_end();
        assert_eq!(input.text, "git\ngit push");
        assert_eq!(input.index_at(1, 99), 12);
    }

    #[test]
    fn menu_opened_by_typing_leaves_enter_to_the_shell() {
        let mut input = CommandInput::default();
        for c in ["g", "i", "t", " ", "s"] {
            input.insert_text(c);
        }
        assert!(input.popup_open && input.tab_accepts());
        assert!(!input.enter_accepts(), "Enter must run what was typed");
        input.popup_step(true);
        assert!(input.enter_accepts());

        // Escape keeps it closed for the rest of the word.
        input.close_popup();
        input.insert_text("t");
        assert!(!input.popup_open);
        input.insert_text(" ");
        input.insert_text("-");
        input.insert_text("x");
        assert!(!input.popup_open || input.tab_accepts());

        // Pasting never opens it.
        input.clear();
        input.insert_text("git s");
        assert!(!input.popup_open);
    }

    #[test]
    fn ui_phase1_layout() {
        assert_eq!(input_layout(PromptStyle::Lean, 0, 1, 1).rows, 5);
        assert_eq!(input_layout(PromptStyle::Lean, 0, 1, 1).popup_rows, 0);
        assert_eq!(input_layout(PromptStyle::Lean, 6, 1, 1).popup_rows, 7);
        assert_eq!(input_layout(PromptStyle::Lean, 6, 1, 1).rows, 5, "popup must not resize the PTY");
    }

    #[test]
    fn completes_scripts_wrappers_and_project_lists() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "run.py", "z.sh"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("Makefile"), "build:\ntest:\n").unwrap();
        let cwd = dir.path().to_str().unwrap();
        let names = |line: &str| {
            completion_candidates_in(line, &[], Some(cwd), &Default::default())
                .into_iter()
                .map(|c| c.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("python3 "), ["src/", "run.py", "Makefile", "a.txt", "z.sh"]);
        assert_eq!(names("bash ")[..2], ["src/", "z.sh"]);
        assert_eq!(names("sudo make te"), ["test"]);
        assert!(names("sudo git che").contains(&"checkout".to_string()));
        assert!(names("ls --all --al").iter().all(|o| o != "--all"));
        assert!(names("echo $HO").contains(&"$HOME".to_string()));
    }

    #[test]
    fn phase0_quoting_palette_and_popup_window() {
        assert_eq!(popup_start(10, 20, 6), 7);
        assert_eq!(popup_start(19, 20, 6), 14);
        let mut ci = CommandInput {
            text: "git st".into(),
            palette_open: true,
            palette_query: "copy".into(),
            ..Default::default()
        };
        ci.refresh_palette();
        assert_eq!(ci.popup.len(), 2);
        assert_eq!(ci.popup[0].0, "Copy last command");
        assert_eq!(ci.text, "git st", "palette typing must not change draft");
        ci.refresh_popup();
        assert_eq!(ci.popup[0].0, "Copy last command", "refresh must not replace palette");
    }

    #[test]
    fn docker_subcommands_with_descriptions() {
        let out = completion_candidates("docker ", &[]);
        assert!(out.iter().any(|(c, _, d)| c == "run" && d.contains("container")));
    }

    #[test]
    fn uname_short_options() {
        let out = completion_candidates("uname -", &[]);
        assert!(out.iter().any(|(c, _, _)| c == "-a"));
    }

    #[test]
    fn selection_delete_and_replace() {
        let mut ci = CommandInput::default();
        ci.insert_text("which docker");
        ci.sel_anchor = Some(0);
        ci.cursor = 5;
        assert_eq!(ci.selected_text().as_deref(), Some("which"));
        ci.backspace();
        assert_eq!(ci.text, " docker");
        ci.sel_anchor = Some(1);
        ci.cursor = 7;
        ci.insert_text("git");
        assert_eq!(ci.text, " git");
    }

    #[test]
    fn history_draft_restored_and_undo() {
        let mut ci = CommandInput { history: vec!["ls".to_string()], ..Default::default() };
        ci.insert_text("draft");
        ci.history_move(true);
        assert_eq!(ci.text, "ls");
        ci.history_move(false);
        assert_eq!(ci.text, "draft");
        ci.undo();
        assert_eq!(ci.text, "");
        ci.redo();
        assert_eq!(ci.text, "draft");
    }

    #[test]
    fn completion_uses_shell_cwd() {
        let dir = std::env::temp_dir().join("nestterm-completion-test");
        std::fs::create_dir_all(dir.join("Downloads")).unwrap();
        let out = completion_candidates_in("cd Dow", &[], dir.to_str(), &Default::default());
        assert!(out.iter().any(|(c, _, _)| c == "Downloads/"));
    }

    #[cfg(unix)]
    #[test]
    fn tab_walks_into_a_build_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("target/release")).unwrap();
        let program = dir.path().join("target/release/my app");
        std::fs::write(&program, "").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

        let cwd = dir.path().to_string_lossy().to_string();
        let mut ci = CommandInput { cwd: Some(cwd), ..Default::default() };
        for c in "./tar".chars() {
            ci.insert_text(&c.to_string());
        }
        ci.accept_popup();
        assert_eq!(ci.text, "./target/");
        assert!(ci.tab_accepts(), "the menu reopens inside the folder");
        ci.accept_popup();
        assert_eq!(ci.text, "./target/release/");
        ci.accept_popup();
        assert_eq!(ci.text, "./target/release/my\\ app ");
    }

    use super::{history_suggestion, recent_folders};

    #[test]
    fn suggests_what_followed_and_skips_missing_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("here")).unwrap();
        let cwd = dir.path().to_str();
        let history: Vec<String> = ["make", "git push", "git pull", "cd here", "cd gone", "make"]
            .map(String::from)
            .into();
        assert_eq!(history_suggestion(&history, &[], "git", cwd, &|_| true).as_deref(), Some(" push"));
        assert_eq!(history_suggestion(&history, &[], "cd ", cwd, &|_| true).as_deref(), Some("here"));
        let there = ["cd /srv/app/".to_string()];
        assert_eq!(history_suggestion(&there, &[], "cd", Some("/srv"), &|_| true).as_deref(), Some(" /srv/app/"));
        assert_eq!(history_suggestion(&there, &[], "cd", Some("/srv/app"), &|_| true), None);
        let found = recent_folders("he", std::path::Path::new("/"), &[dir.path().join("here").display().to_string()], dir.path());
        assert_eq!(found[0].0, "~/here/");
        // Right after `cd `, every folder visited lately is worth showing.
        let visited = [dir.path().join("here").display().to_string()];
        assert_eq!(recent_folders("", std::path::Path::new("/"), &visited, dir.path()).len(), 1);
    }

    #[test]
    fn selects_all_and_expands_abbreviations() {
        let mut input = CommandInput::default();
        std::sync::Arc::make_mut(&mut input.shell).abbreviations =
            vec![("gco".into(), "git checkout".into())];
        for c in ["g", "c", "o", " "] {
            input.type_text(c);
        }
        assert_eq!((input.text.as_str(), input.cursor), ("git checkout ", 13));
        input.undo();
        assert_eq!(input.text, "gco ");
        input.select_all();
        input.type_text("x");
        assert_eq!(input.text, "x");
    }

    #[test]
    fn aliases_and_functions_complete() {
        let shell = super::paths::ShellInfo::parse("A\tgco\tgit checkout\nF\tmkcd\n");
        let kinds = |line| {
            completion_candidates_in(line, &[], None, &shell)
                .into_iter()
                .map(|(c, k, _)| (c, k))
                .collect::<Vec<_>>()
        };
        assert!(kinds("gco").contains(&("gco".into(), "alias")));
        assert!(kinds("mk").contains(&("mkcd".into(), "func")));
    }

    #[test]
    fn folders_only_after_cd() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("alpha")).unwrap();
        std::fs::write(dir.path().join("file"), "").unwrap();
        let out = completion_candidates_in("cd ", &[], dir.path().to_str(), &Default::default());
        assert_eq!(out.into_iter().map(|e| e.0).collect::<Vec<_>>(), ["alpha/"]);
    }

    #[test]
    fn typing_after_an_empty_selection_keeps_every_character() {
        let mut ci = CommandInput { sel_anchor: Some(0), ..Default::default() };
        ci.insert_text("c");
        ci.insert_text("l");
        assert_eq!(ci.text, "cl");
    }

    #[test]
    fn no_execution_for_unknown() {
        let out = completion_candidates("python3 wipe.py --", &[]);
        assert!(out.iter().all(|(c, _, _)| c == "--help" || c == "--version"));
    }
}

#[cfg(test)]
mod pairing_tests {
    use super::*;

    fn typed(keys: &str) -> CommandInput {
        let mut input = CommandInput::default();
        for c in keys.chars() {
            input.type_text(&c.to_string());
        }
        input
    }

    #[test]
    fn brackets_and_quotes_pair_up() {
        let input = typed("echo \"");
        assert_eq!((input.text.as_str(), input.cursor), ("echo \"\"", 6));
        assert_eq!(typed("echo \"a b\"").text, "echo \"a b\"");
        assert_eq!(typed("f ([{x}])").text, "f ([{x}])");
        assert_eq!(typed("don't").text, "don't");
        assert_eq!(typed("echo \\\"").text, "echo \\\"");

        let mut input = typed("echo (");
        input.backspace();
        assert_eq!(input.text, "echo ");

        // Nothing is closed in front of a word.
        let mut input = typed("abc");
        input.cursor = 0;
        input.type_text("(");
        assert_eq!(input.text, "(abc");

        // Pasted text stays as it is.
        let mut input = CommandInput::default();
        input.type_text("x=(");
        assert_eq!(input.text, "x=(");
    }
}

/// Faults found by using the input, each kept from coming back.
#[cfg(test)]
mod regression_tests {
    use super::*;

    fn folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for name in ["Documents", "Downloads", "My Folder/inner"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        for name in ["notes.txt", "main.rs", ".hidden"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        dir
    }

    fn typed(dir: &tempfile::TempDir, keys: &str) -> CommandInput {
        let cwd = Some(dir.path().to_string_lossy().into_owned());
        let mut input = CommandInput { cwd, ..Default::default() };
        for c in keys.chars() {
            input.type_text(&c.to_string());
        }
        input
    }

    #[test]
    fn a_search_without_results_can_be_left() {
        let mut input = CommandInput { palette_open: true, ..Default::default() };
        input.palette_query = "zzqq".into();
        input.refresh_palette();
        assert_eq!((input.popup.len(), input.popup[0].1), (1, "none"));
        assert!(input.popup_open);
        input.close_popup();
        assert!(!input.palette_open && !input.popup_open);
        input.type_text("l");
        assert_eq!(input.text, "l");
    }

    #[test]
    fn the_palette_forgives_missing_letters() {
        let mut input = CommandInput { palette_open: true, ..Default::default() };
        input.palette_query = "blcks".into();
        input.refresh_palette();
        assert!(input.popup[0].0.starts_with("Blocks"), "{:?}", input.popup[0]);
    }

    #[test]
    fn files_follow_a_subcommand_not_other_subcommands() {
        let dir = folder();
        for line in ["git add ", "git commit "] {
            let input = typed(&dir, line);
            let names: Vec<_> = input.popup.iter().map(|e| e.0.as_str()).collect();
            assert!(names.contains(&"notes.txt"), "{line}: {names:?}");
            assert!(!names.contains(&"clone") && !names.contains(&"init"), "{line}: {names:?}");
        }
        assert!(typed(&dir, "git cl").popup.iter().any(|e| e.0 == "clone"));
    }

    #[test]
    fn variables_in_paths_stay_variables() {
        let dir = folder();
        let mut input = typed(&dir, "cd $PWD/Doc");
        input.accept_popup();
        assert_eq!(input.text, "cd $PWD/Documents/");
        let mut input = typed(&dir, "cd $PWD/My");
        input.accept_popup();
        assert_eq!(input.text, "cd $PWD/My\\ Folder/");
        // A file which is really called that is still escaped.
        assert_eq!(paths::escape("$no_such_name/x", None), "\\$no_such_name/x");
    }

    #[test]
    fn completing_inside_a_word_replaces_all_of_it() {
        let dir = folder();
        let mut input = typed(&dir, "git checkout main");
        input.cursor = 8;
        input.follow_caret();
        input.accept_popup();
        assert_eq!((input.text.as_str(), input.cursor), ("git checkout main", 12));
        // Not when the caret is in front of a word.
        let mut input = typed(&dir, "cat  main.rs");
        input.cursor = 4;
        input.follow_caret();
        input.accept_popup();
        assert_eq!(input.text, "cat Documents/ main.rs");
    }

    #[test]
    fn moving_the_caret_drops_the_old_menu() {
        let dir = folder();
        let mut input = typed(&dir, "cat D");
        assert!(input.popup_open);
        input.cursor = 0;
        input.follow_caret();
        assert!(!input.popup_open && input.popup.is_empty());
        input.accept_popup();
        assert_eq!(input.text, "cat D");
    }

    #[test]
    fn right_takes_what_is_shown() {
        let dir = folder();
        let mut input = typed(&dir, "cat ma");
        input.history = vec!["cat main.rs | wc -l".into()];
        input.ghost.take();
        assert_eq!(input.suggestion().as_deref(), Some("in.rs | wc -l"));
        // Picking an entry changes both the grey text and what Right takes.
        input.history.clear();
        let mut input = typed(&dir, "cat D");
        input.popup_step(true);
        assert_eq!(input.suggestion().as_deref(), Some("ownloads/"));
    }

    #[test]
    fn cd_lists_folders_at_once() {
        let dir = folder();
        let input = typed(&dir, "cd ");
        assert!(input.popup_open);
        let names: Vec<_> = input.popup.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(names, ["Documents/", "Downloads/", "My Folder/"]);
        assert!(typed(&dir, "ls && cd ").popup_open);
        assert!(!typed(&dir, "echo cd ").popup_open);
    }

    #[test]
    fn up_finds_commands_which_start_the_same() {
        let history = ["git push", "ls", "git status", "make"].map(String::from).to_vec();
        let mut input = CommandInput { history, ..Default::default() };
        input.insert_text("git");
        input.history_move(true);
        assert_eq!(input.text, "git status");
        input.history_move(true);
        assert_eq!(input.text, "git push");
        input.history_move(true);
        assert_eq!(input.text, "git push", "the oldest stays");
        input.history_move(false);
        input.history_move(false);
        assert_eq!(input.text, "git");
        input.clear();
        input.history_move(true);
        assert_eq!(input.text, "make");
    }

    #[test]
    fn undo_takes_words() {
        let dir = folder();
        let mut input = typed(&dir, "echo hello world");
        input.undo();
        assert_eq!(input.text, "echo hello");
        input.undo();
        input.undo();
        assert_eq!(input.text, "");
        input.redo();
        assert_eq!(input.text, "echo");

        // Erasing an empty pair is one step.
        let mut input = typed(&dir, "f (");
        input.backspace();
        assert_eq!(input.text, "f ");
        input.undo();
        assert_eq!(input.text, "f ()");
        input.undo();
        assert_ne!(input.text, "f ()");
    }

    #[test]
    fn slips_and_pastes() {
        let dir = folder();
        let mut input = typed(&dir, "git chekcout");
        assert_eq!(input.popup[0].0, "checkout");
        input.clear();
        input.paste("ls -la\n");
        assert_eq!(input.text, "ls -la");
        input.delete_part(false);
        assert_eq!(input.text, "ls -");
    }

    fn names(input: &CommandInput) -> Vec<&str> {
        input.popup.iter().map(|entry| entry.0.as_str()).collect()
    }

    fn with_history(dir: &tempfile::TempDir, history: &[&str], keys: &str) -> CommandInput {
        let mut input = typed(dir, "");
        input.history = history.iter().map(|command| command.to_string()).collect();
        for c in keys.chars() {
            input.type_text(&c.to_string());
        }
        input
    }

    #[test]
    fn what_is_used_most_comes_first() {
        let dir = folder();
        let history = ["git status", "git stash", "git status", "git status", "git show x"];
        assert_eq!(names(&with_history(&dir, &history, "git st"))[..2], ["status", "stash"]);
        let history = ["ssh web.example.com", "ssh db", "ssh db", "ls"];
        let input = with_history(&dir, &history, "ssh d");
        assert_eq!((input.popup[0].0.as_str(), input.popup[0].1), ("db", "used"));
    }

    #[test]
    fn plain_names_come_before_longer_ones() {
        let dir = folder();
        let mut input = typed(&dir, "");
        input.shell = std::sync::Arc::new(paths::ShellInfo {
            commands: ["docker-proxy", "docker", "dockerd"].map(String::from).to_vec(),
            ..Default::default()
        });
        for c in "docke".chars() {
            input.type_text(&c.to_string());
        }
        assert_eq!(names(&input), ["docker", "dockerd", "docker-proxy"]);
        assert_eq!(input.suggestion().as_deref(), Some("r"));
    }

    #[test]
    fn earlier_words_are_offered_only_where_they_belong() {
        let dir = folder();
        let history = ["kubectl get pods", "kubectl delete podling", "kubectl get gone.txt"];
        let input = with_history(&dir, &history, "kubectl get po");
        assert_eq!(names(&input), ["pods"]);
        // Files of another folder and pieces of quoted text are not.
        let history = ["cat elsewhere.txt", "git commit -m 'elsewhere we go'"];
        assert!(names(&with_history(&dir, &history, "cat else")).is_empty());
        assert!(names(&with_history(&dir, &history, "git commit else")).is_empty());
    }

    #[test]
    fn what_is_on_the_line_is_not_pushed_again() {
        let dir = folder();
        let input = typed(&dir, "cat main.rs ");
        let all = names(&input);
        assert_eq!(all.last(), Some(&"main.rs"), "{all:?}");
    }

    #[test]
    fn small_windows_keep_room_for_text() {
        for width in (1..1500).step_by(7) {
            let mut size = SizeInfo::for_window(width as f32, 90., 9., 18., 200., 100., false);
            assert!(size.columns() >= LEAST_COLUMNS);
            if width >= 180 {
                assert!(size.columns() >= 20 && size.padding_x() * 2. <= width as f32);
            }
            size.reserve_left(400.);
            assert!(size.columns() >= LEAST_COLUMNS);
        }
    }

    #[test]
    fn the_input_always_fits_the_window() {
        for style in [PromptStyle::Warp, PromptStyle::Boxed] {
            for above in 0..=MAX_PROMPT_LINES {
                for rows in 0..80 {
                    for lines in [0, 1, 2, 8, 30, 5000] {
                        let shown = lines_shown(rows, style, above, lines);
                        assert!((1..=MAX_INPUT_LINES).contains(&shown) && shown <= lines.max(1));
                        let tall = input_layout(style, 0, shown, above).rows;
                        // One line stays, whatever the window's size.
                        assert!(shown == 1 || tall + MIN_SCREEN_LINES <= rows, "{rows} {lines}");
                    }
                }
            }
        }
        assert_eq!(lines_shown(40, PromptStyle::Warp, 0, 30), MAX_INPUT_LINES);
    }

    #[test]
    fn slips_are_corrected() {
        let dir = folder();
        let cwd = dir.path().to_string_lossy().into_owned();
        let shell = paths::ShellInfo {
            commands: ["git", "gtk", "cargo", "ls"].map(String::from).to_vec(),
            ..Default::default()
        };
        let history = ["git status".to_string()];
        let fix = |line: &str, code| correction(line, code, &history, Some(&cwd), &shell);
        assert_eq!(fix("gti status -s", 127).as_deref(), Some("git status -s"));
        assert_eq!(fix("git chekcout main", 1).as_deref(), Some("git checkout main"));
        assert_eq!(fix("cd Docuemnts", 1).as_deref(), Some("cd Documents"));
        assert_eq!(fix("cargo buidl", 101).as_deref(), Some("cargo build"));
        // Real failures are left alone.
        for (line, code) in [("git push", 1), ("ls nothing", 2), ("zzzz", 127), ("gti a | ls", 127)] {
            assert_eq!(fix(line, code), None, "{line}");
        }
    }

    #[test]
    fn an_empty_input_offers_the_next_command() {
        let history = ["git add .", "git commit", "ls", "git add .", "git commit", "git add ."];
        let mut input =
            CommandInput { history: history.map(String::from).to_vec(), ..Default::default() };
        assert_eq!(input.suggestion(), None);
        input.plan_next("git add .", Some(0));
        assert_eq!(input.suggestion().as_deref(), Some("git commit"));
        input.type_text("g");
        assert_eq!(input.suggestion().as_deref(), Some("it commit"));
        input.plan_next("git chekcout x", Some(design::STOPPED));
        input.clear();
        assert_eq!(input.suggestion(), None);
        input.plan_next("git add .", Some(1));
        input.clear();
        assert_eq!(input.suggestion(), None);
    }

    #[test]
    fn suggestions_prefer_this_folder_and_real_commands() {
        let history = ["make test", "make all", "x"].map(String::from);
        let here = ["make test".to_string()];
        let any = |_: &str| true;
        assert_eq!(history_suggestion(&history, &here, "ma", None, &any).as_deref(), Some("ke test"));
        assert_eq!(history_suggestion(&history, &[], "ma", None, &any).as_deref(), Some("ke all"));
        let history = ["git log", "gitt log"].map(String::from);
        let known = |name: &str| name == "git";
        assert_eq!(history_suggestion(&history, &[], "gi", None, &known).as_deref(), Some("t log"));
    }

    #[test]
    fn new_letters_are_told_from_other_changes() {
        assert_eq!(inserted("", "l"), Some((0, 1)));
        assert_eq!(inserted("gt", "git"), Some((1, 1)));
        assert_eq!(inserted("cd D", "cd Documents/"), Some((4, 9)));
        assert_eq!(inserted("cat", "ca"), None);
        assert_eq!(inserted("abc", "xyzw"), None);
    }

    #[test]
    fn shell_words_and_paths_are_known_commands() {
        let shell = paths::ShellInfo { commands: vec!["ls".into()], ..Default::default() };
        for name in ["ls", "cd", "./x", "A=1", "[", "for", "if"] {
            assert!(known_command(name, &shell), "{name}");
        }
        assert!(!known_command("gti", &shell));
    }

    #[test]
    fn long_names_with_spaces_complete_whole() {
        let dir = folder();
        for end in ["1.pdf", "2.pdf"] {
            let name = format!("Quarterly report for the office 2026 - final version {end}");
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        // Any word of the name finds it, also one from its end.
        for keys in ["cat Qu", "cat final", "cat office"] {
            let mut input = typed(&dir, keys);
            assert_eq!(input.popup.len(), 2, "{keys}");
            input.popup_step(true);
            input.accept_popup();
            let whole = r"cat Quarterly\ report\ for\ the\ office\ 2026\ -\ final\ version\ 2.pdf ";
            assert_eq!(input.text, whole, "{keys}");
        }
    }

    #[test]
    fn files_which_are_gone_are_not_suggested() {
        let dir = folder();
        assert!(with_history(&dir, &["cat nope"], "cat ").popup.iter().all(|e| e.0 != "nope"));
        assert_eq!(with_history(&dir, &["cat nope"], "cat n").suggestion().as_deref(), None);
        let input = with_history(&dir, &["cat -n notes.txt | wc -l", "cat nope"], "cat -");
        assert_eq!(input.suggestion().as_deref(), Some("n notes.txt | wc -l"));
    }
}
