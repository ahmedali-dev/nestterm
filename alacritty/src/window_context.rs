//! Terminal window context.

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::mem;
#[cfg(not(windows))]
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glutin::config::Config as GlutinConfig;
use glutin::display::GetGlDisplay;
#[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
use glutin::platform::x11::X11GlConfigExt;
use log::info;
use serde_json as json;
use winit::event::{ElementState, Event as WinitEvent, Modifiers, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::raw_window_handle::HasDisplayHandle;
use winit::window::{CursorIcon, WindowId};

use alacritty_terminal::event::Notify;
use alacritty_terminal::event::Event as TerminalEvent;
use alacritty_terminal::event_loop::{EventLoop as PtyEventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::Direction;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi;

use crate::display::panes::Node;
use crate::display::{CloseTarget, PaneState, history};
use crate::display::settings_panel::{Page, Row};
use crate::display::tabs::TabState;
use crate::cli::{ParsedOptions, WindowOptions};
use crate::clipboard::Clipboard;
use crate::config::UiConfig;
use crate::display::Display;
use crate::display::tabs::{TabNote, TabRequest};
use crate::display::TabView;
use crate::display::window::Window;
use crate::event::{EventType, 
    ActionContext, Event, EventProxy, InlineSearchState, Mouse, SearchState, TouchPurpose,
};
#[cfg(unix)]
use crate::logging::LOG_TARGET_IPC_CONFIG;
use crate::message_bar::MessageBuffer;
use crate::scheduler::{Scheduler, TimerId, Topic};
use crate::{input, renderer, session};

/// Event context for one individual Alacritty window.
pub struct WindowContext {
    pub message_buffer: MessageBuffer,
    pub display: Display,
    pub dirty: bool,
    event_queue: Vec<WinitEvent<Event>>,
    terminal: Arc<FairMutex<Term<EventProxy>>>,
    cursor_blink_timed_out: bool,
    prev_bell_cmd: Option<Instant>,
    modifiers: Modifiers,
    inline_search_state: InlineSearchState,
    search_state: SearchState,
    notifier: Notifier,
    mouse: Mouse,
    touch: TouchPurpose,
    occluded: bool,
    preserve_title: bool,
    #[cfg(not(windows))]
    master_fd: RawFd,
    #[cfg(not(windows))]
    shell_pid: u32,
    window_config: ParsedOptions,
    config: Rc<UiConfig>,
    /// Tabs which are not on screen, in bar order around the active one.
    background: Vec<Session>,
    active_tab: usize,
    tab_id: u64,
    next_tab_id: u64,
    /// Lets background work report to the event loop.
    proxy: Option<EventLoopProxy<Event>>,
    /// The other panes of the tab on screen.
    panes: Panes,
    /// Where the pointer is, and the border between panes it holds.
    pointer: (f32, f32),
    held_border: Option<usize>,
    /// Remembers the tabs for the next start.
    keeper: Option<session::Keeper>,
    /// Whether this window's tabs are worth remembering, still.
    remembered: bool,
}

/// A shell and its terminal.
struct Shell {
    terminal: Arc<FairMutex<Term<EventProxy>>>,
    notifier: Notifier,
    #[cfg(not(windows))]
    master_fd: RawFd,
    #[cfg(not(windows))]
    shell_pid: u32,
}

/// A tab waiting in the background.
struct Session {
    id: u64,
    shell: Shell,
    view: TabView,
    /// A command finished here while another tab was on screen.
    unseen: bool,
    /// Its place on screen.
    pane: PaneState,
    /// The other panes of its tab.
    panes: Panes,
}

/// The panes of a tab besides the one in use.
#[derive(Default)]
struct Panes {
    /// How they share the room; `None` with a single one.
    layout: Option<Node>,
    sleepers: Vec<Session>,
    /// The pane in use has the whole tab.
    zoomed: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.shell.notifier.0.send(Msg::Shutdown);
    }
}

impl WindowContext {
    /// Create initial window context that does bootstrapping the graphics API we're going to use.
    pub fn initial(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let raw_display_handle = event_loop.display_handle().unwrap().as_raw();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Windows has different order of GL platform initialization compared to any other platform;
        // it requires the window first.
        #[cfg(windows)]
        let window = Window::new(event_loop, &config, &identity, &mut options)?;
        #[cfg(windows)]
        let raw_window_handle = Some(window.raw_window_handle());

        #[cfg(not(windows))]
        let raw_window_handle = None;

        let gl_display = renderer::platform::create_gl_display(
            raw_display_handle,
            raw_window_handle,
            config.debug.prefer_egl,
        )?;
        let gl_config = renderer::platform::pick_gl_config(&gl_display, raw_window_handle)?;

        #[cfg(not(windows))]
        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, &gl_config, raw_window_handle)?;

        let display = Display::new(window, gl_context, &config, false)?;

        // A window asked for a command or a folder gets just that.
        let terminal = &options.terminal_options;
        let plain = terminal.command().is_none() && terminal.working_directory.is_none();
        let Some((saved, when)) = plain.then(session::take).flatten() else {
            return Self::new(display, config, options, proxy, "");
        };

        let now = std::time::SystemTime::now();
        let when = history::ago(now.duration_since(when).map_or(0, |since| since.as_secs()));
        let replay = |tab: &session::Tab| match tab.output.as_str() {
            "" => String::new(),
            output => session::replay(output, &when),
        };
        // Folders may have gone in the meantime.
        let folder = |tab: &session::Tab| {
            tab.folder.as_ref().map(PathBuf::from).filter(|folder| folder.is_dir())
        };
        let fixed = config.pty_config().working_directory.is_some();
        let first = &saved.tabs[0];
        options.terminal_options.working_directory = folder(first);
        let mut context = Self::new(display, config, options, proxy.clone(), &replay(first))?;
        context.display.tab_name = first.name.clone();
        for tab in &saved.tabs[1..] {
            context.open_tab(&proxy, None, folder(tab), &replay(tab));
            context.display.tab_name = tab.name.clone();
        }
        // Started in a folder of its own, which is then what is wanted.
        let here = std::env::current_dir().ok().filter(|here| {
            let home = crate::display::home_dir();
            !fixed && *here != home && here.parent().is_some()
        });
        match here {
            Some(here) => {
                let at = saved.tabs.iter().position(|tab| folder(tab).as_ref() == Some(&here));
                match at {
                    Some(at) => context.select_tab(at),
                    None => context.open_tab(&proxy, None, Some(here), ""),
                }
            },
            None => context.select_tab(saved.active),
        }
        Ok(context)
    }

    /// Create additional context with the graphics platform other windows are using.
    pub fn additional(
        gl_config: &GlutinConfig,
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<Event>,
        config: Rc<UiConfig>,
        mut options: WindowOptions,
        config_overrides: ParsedOptions,
    ) -> Result<Self, Box<dyn Error>> {
        let gl_display = gl_config.display();

        let mut identity = config.window.identity.clone();
        options.window_identity.override_identity_config(&mut identity);

        // Check if new window will be opened as a tab.
        // This must be done before `Window::new()`, which unsets `window_tabbing_id`.
        #[cfg(target_os = "macos")]
        let tabbed = options.window_tabbing_id.is_some();
        #[cfg(not(target_os = "macos"))]
        let tabbed = false;

        let window = Window::new(
            event_loop,
            &config,
            &identity,
            &mut options,
            #[cfg(all(feature = "x11", not(any(target_os = "macos", windows))))]
            gl_config.x11_visual(),
        )?;

        // Create context.
        let raw_window_handle = window.raw_window_handle();
        let gl_context =
            renderer::platform::create_gl_context(&gl_display, gl_config, Some(raw_window_handle))?;

        let display = Display::new(window, gl_context, &config, tabbed)?;

        let mut window_context = Self::new(display, config, options, proxy, "")?;

        // Set the config overrides at startup.
        //
        // These are already applied to `config`, so no update is necessary.
        window_context.window_config = config_overrides;

        Ok(window_context)
    }

    /// Create a new terminal window context.
    fn new(
        display: Display,
        config: Rc<UiConfig>,
        options: WindowOptions,
        proxy: EventLoopProxy<Event>,
        before: &str,
    ) -> Result<Self, Box<dyn Error>> {
        let remembered = options.terminal_options.command().is_none();
        let mut pty_config = config.pty_config();
        options.terminal_options.override_pty_config(&mut pty_config);

        let preserve_title = options.window_identity.title.is_some();

        info!(
            "PTY dimensions: {:?} x {:?}",
            display.size_info.screen_lines(),
            display.size_info.columns()
        );

        let own_proxy = Some(proxy.clone());
        let event_proxy = EventProxy::new(proxy, display.window.id(), 0);
        let shell = Self::spawn_shell(&display, &config, &pty_config, event_proxy.clone(), before)?;

        // Start cursor blinking, in case `Focused` isn't sent on startup.
        if config.cursor.style().blinking {
            event_proxy.send_event(TerminalEvent::CursorBlinkingChange.into());
        }

        // Create context for the Alacritty window.
        Ok(WindowContext {
            preserve_title,
            terminal: shell.terminal,
            display,
            #[cfg(not(windows))]
            master_fd: shell.master_fd,
            #[cfg(not(windows))]
            shell_pid: shell.shell_pid,
            config,
            notifier: shell.notifier,
            background: Vec::new(),
            active_tab: 0,
            tab_id: 0,
            next_tab_id: 1,
            proxy: own_proxy,
            panes: Panes::default(),
            pointer: (0., 0.),
            held_border: None,
            keeper: None,
            remembered,
            cursor_blink_timed_out: Default::default(),
            prev_bell_cmd: Default::default(),
            inline_search_state: Default::default(),
            message_buffer: Default::default(),
            window_config: Default::default(),
            search_state: Default::default(),
            event_queue: Default::default(),
            modifiers: Default::default(),
            occluded: Default::default(),
            mouse: Default::default(),
            touch: Default::default(),
            dirty: Default::default(),
        })
    }

    /// Start a shell in a new terminal.
    fn spawn_shell(
        display: &Display,
        config: &UiConfig,
        pty_config: &tty::Options,
        event_proxy: EventProxy,
        before: &str,
    ) -> Result<Shell, Box<dyn Error>> {
        // Create the terminal.
        //
        // This object contains all of the state about what's being displayed. It's
        // wrapped in a clonable mutex since both the I/O loop and display need to
        // access it.
        let mut terminal =
            Term::new(config.term_options(), &display.size_info, event_proxy.clone());
        // Text above whatever the shell prints.
        if !before.is_empty() {
            let mut parser: ansi::Processor = ansi::Processor::new();
            parser.advance(&mut terminal, before.as_bytes());
        }
        let terminal = Arc::new(FairMutex::new(terminal));

        // Create the PTY.
        //
        // The PTY forks a process to run the shell on the slave side of the
        // pseudoterminal. A file descriptor for the master side is retained for
        // reading/writing to the shell.
        let pty = tty::new(pty_config, display.size_info.into(), display.window.id().into())?;

        #[cfg(not(windows))]
        let master_fd = pty.file().as_raw_fd();
        #[cfg(not(windows))]
        let shell_pid = pty.child().id();

        // Create the pseudoterminal I/O loop.
        //
        // PTY I/O is ran on another thread as to not occupy cycles used by the
        // renderer and input processing. Note that access to the terminal state is
        // synchronized since the I/O loop updates the state, and the display
        // consumes it periodically.
        let event_loop = PtyEventLoop::new(
            Arc::clone(&terminal),
            event_proxy.clone(),
            pty,
            pty_config.drain_on_exit,
            config.debug.ref_test,
        )?;

        // The event loop channel allows write requests from the event processor
        // to be sent to the pty loop and ultimately written to the pty.
        let loop_tx = event_loop.channel();

        // Kick off the I/O thread.
        let _io_thread = event_loop.spawn();

        Ok(Shell {
            terminal,
            notifier: Notifier(loop_tx),
            #[cfg(not(windows))]
            master_fd,
            #[cfg(not(windows))]
            shell_pid,
        })
    }

    /// Exchange the shell on screen with a background one.
    fn swap_session(&mut self, session: &mut Session) {
        mem::swap(&mut self.tab_id, &mut session.id);
        mem::swap(&mut self.terminal, &mut session.shell.terminal);
        mem::swap(&mut self.notifier, &mut session.shell.notifier);
        #[cfg(not(windows))]
        {
            mem::swap(&mut self.master_fd, &mut session.shell.master_fd);
            mem::swap(&mut self.shell_pid, &mut session.shell.shell_pid);
        }
        self.display.swap_view(&mut session.view);
        self.display.swap_pane(&mut session.pane);
    }

    /// The same for a tab with all of its panes.
    fn swap_tab(&mut self, session: &mut Session) {
        self.swap_session(session);
        mem::swap(&mut self.panes, &mut session.panes);
        self.held_border = None;
    }

    /// Find a shell which is not in use, among tabs and their panes. Returns
    /// it, and whether it is on screen.
    fn session<'a>(
        background: &'a mut [Session],
        panes: &'a mut Panes,
        id: u64,
    ) -> Option<(&'a mut Session, bool)> {
        if let Some(at) = panes.sleepers.iter().position(|pane| pane.id == id) {
            return Some((&mut panes.sleepers[at], !panes.zoomed));
        }
        for tab in background {
            if tab.id == id {
                return Some((tab, false));
            }
            if let Some(at) = tab.panes.sleepers.iter().position(|pane| pane.id == id) {
                return Some((&mut tab.panes.sleepers[at], false));
            }
        }
        None
    }

    /// Every shell which is not in use.
    fn others(&self) -> impl Iterator<Item = &Session> {
        let tabs = self.background.iter().flat_map(|tab| {
            std::iter::once(tab).chain(tab.panes.sleepers.iter())
        });
        tabs.chain(self.panes.sleepers.iter())
    }

    /// Divide the pane in use and go to the new one.
    fn split(&mut self, proxy: &EventLoopProxy<Event>, down: bool) {
        // Both halves need room for a line and some output.
        let size = self.display.size_info;
        let (wide, high) = (size.width() - size.sidebar(), size.height() - size.top());
        let (cw, ch) = (size.cell_width(), size.cell_height());
        if (down && high < 20. * ch) || (!down && wide < 50. * cw) {
            return;
        }
        #[cfg(not(windows))]
        let folder = tty::foreground_process_path(self.master_fd, self.shell_pid).ok();
        #[cfg(windows)]
        let folder = None;
        let Some(mut session) = self.new_session(proxy, None, folder, "") else { return };
        let (old, new) = (self.tab_id, session.id);
        self.panes.layout.get_or_insert(Node::Pane(old)).split(old, new, down);
        self.panes.zoomed = false;
        let focused = self.terminal.lock().is_focused;
        let name = self.display.tab_name.take();
        self.swap_session(&mut session);
        self.display.tab_name = name;
        session.shell.terminal.lock().is_focused = false;
        self.panes.sleepers.push(session);
        self.show_active(focused);
    }

    /// Go to another pane of this tab.
    fn focus_pane(&mut self, id: u64) {
        let Some(at) = self.panes.sleepers.iter().position(|pane| pane.id == id) else { return };
        let focused = self.terminal.lock().is_focused;
        // A name is for the tab, whichever pane is in use.
        let name = self.display.tab_name.take();
        let mut session = self.panes.sleepers.swap_remove(at);
        session.unseen = false;
        self.swap_session(&mut session);
        self.display.tab_name = name;
        session.shell.terminal.lock().is_focused = false;
        self.panes.sleepers.push(session);
        self.panes.zoomed = false;
        self.show_active(focused);
    }

    /// Close a pane of any tab which has several. Returns `false` if the shell
    /// with this id is all its tab has.
    fn close_pane(&mut self, id: u64) -> bool {
        if id == self.tab_id {
            let Some(heir) = self.panes.layout.as_mut().and_then(|node| node.remove(id)) else {
                return false;
            };
            self.focus_pane(heir);
            self.panes.sleepers.retain(|pane| pane.id != id);
        } else if self.panes.sleepers.iter().any(|pane| pane.id == id) {
            self.panes.layout.as_mut().and_then(|node| node.remove(id));
            self.panes.sleepers.retain(|pane| pane.id != id);
        } else {
            let tab = self.background.iter_mut().find(|tab| {
                tab.id == id || tab.panes.sleepers.iter().any(|pane| pane.id == id)
            });
            let Some(tab) = tab else { return false };
            let Some(heir) = tab.panes.layout.as_mut().and_then(|node| node.remove(id)) else {
                return false;
            };
            if tab.id == id {
                let Some(at) = tab.panes.sleepers.iter().position(|pane| pane.id == heir) else {
                    return false;
                };
                let mut next = tab.panes.sleepers.swap_remove(at);
                next.view.tab_name = tab.view.tab_name.take();
                next.panes = mem::take(&mut tab.panes);
                *tab = next;
            } else {
                tab.panes.sleepers.retain(|pane| pane.id != id);
            }
            if tab.panes.sleepers.is_empty() {
                tab.panes = Panes::default();
            }
        }
        if self.panes.sleepers.is_empty() {
            self.panes = Panes::default();
        }
        self.place_panes();
        self.display.resize_next_frame();
        self.request_redraw();
        true
    }

    /// Tell the display which part of the window every pane has.
    fn place_panes(&mut self) {
        let layout = self.panes.layout.as_ref().filter(|_| !self.panes.zoomed);
        self.display.pane = layout.and_then(|node| node.part(self.tab_id));
        for pane in &mut self.panes.sleepers {
            pane.pane.part = layout.and_then(|node| node.part(pane.id));
        }
        let line = (self.display.window.scale_factor as f32).max(1.).floor();
        let borders = layout.map(Node::borders).unwrap_or_default();
        let dividers = borders.iter().map(|border| {
            let mut area = self.display.part_area(border.part);
            if border.down {
                area.y += (area.height * border.ratio).round();
                area.height = line;
            } else {
                area.x += (area.width * border.ratio).round();
                area.width = line;
            }
            area
        });
        self.display.dividers = dividers.collect();
    }

    /// Resize the panes which are not in use, after the one which is.
    fn fit_panes(&mut self) {
        self.place_panes();
        if self.panes.zoomed {
            return;
        }
        let mut panes = mem::take(&mut self.panes.sleepers);
        for pane in &mut panes {
            self.display.swap_view(&mut pane.view);
            self.display.swap_pane(&mut pane.pane);
            self.display.fit_pane(
                &mut pane.shell.terminal.lock(),
                &mut pane.shell.notifier,
                &MessageBuffer::default(),
                &mut SearchState::default(),
                &self.config,
            );
            self.display.swap_pane(&mut pane.pane);
            self.display.swap_view(&mut pane.view);
        }
        self.panes.sleepers = panes;
        self.display.forget_damage();
    }

    /// Presses between and on panes. Returns whether the event was for them only.
    fn pane_event(&mut self, event: &WindowEvent) -> bool {
        if self.panes.layout.is_none() || self.panes.zoomed || self.display.window_has_menu() {
            return false;
        }
        // The line itself is too fine to catch.
        let grab = 4. * self.display.window.scale_factor as f32;
        let near = |display: &Display, (x, y): (f32, f32)| {
            display.dividers.iter().position(|line| {
                x >= line.x - grab
                    && x <= line.x + line.width + grab
                    && y >= line.y - grab
                    && y <= line.y + line.height + grab
            })
        };
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x as f32, position.y as f32);
                let held = self.held_border;
                let Some(index) = held.or_else(|| {
                    let free = self.mouse.left_button_state == ElementState::Released;
                    near(&self.display, self.pointer).filter(|_| free)
                }) else {
                    return false;
                };
                let down = self.display.dividers.get(index).is_some_and(|a| a.width > a.height);
                let icon = if down { CursorIcon::RowResize } else { CursorIcon::ColResize };
                self.display.window.set_mouse_cursor(icon);
                // The shape of the pointer is chosen anew on leaving.
                self.mouse.inside_text_area = false;
                if held.is_some() {
                    let whole = self.display.whole;
                    let x = (self.pointer.0 - whole.sidebar()) / (whole.width() - whole.sidebar());
                    let y = (self.pointer.1 - whole.top()) / (whole.height() - whole.top());
                    if let Some(node) = &mut self.panes.layout {
                        node.drag(index, x, y);
                    }
                    self.place_panes();
                    self.display.resize_next_frame();
                    self.request_redraw();
                }
                true
            },
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                if *button == MouseButton::Left {
                    self.held_border = near(&self.display, self.pointer);
                    if self.held_border.is_some() {
                        return true;
                    }
                }
                self.focus_under_pointer();
                false
            },
            WindowEvent::MouseInput { state: ElementState::Released, button, .. } => {
                *button == MouseButton::Left && self.held_border.take().is_some()
            },
            WindowEvent::MouseWheel { .. } => {
                self.focus_under_pointer();
                false
            },
            _ => false,
        }
    }

    fn focus_under_pointer(&mut self) {
        let (x, y) = self.pointer;
        let under = self.panes.sleepers.iter().find(|pane| {
            let part = pane.pane.part;
            part.is_some_and(|part| self.display.part_area(part).contains(x, y))
        });
        if let Some(id) = under.map(|pane| pane.id) {
            self.focus_pane(id);
        }
    }

    /// Bring the tab at `index` of the bar on screen.
    fn select_tab(&mut self, index: usize) {
        if index > self.background.len() || index == self.active_tab {
            return;
        }
        let focused = self.terminal.lock().is_focused;
        // `background` holds every tab but the active one, in bar order.
        let slot = if index > self.active_tab { index - 1 } else { index };
        let mut session = self.background.remove(slot);
        session.unseen = false;
        self.swap_tab(&mut session);
        self.background.insert(self.active_tab - usize::from(self.active_tab > index), session);
        self.active_tab = index;
        self.show_active(focused);
    }

    /// Fit the newly shown terminal to the window.
    fn show_active(&mut self, focused: bool) {
        self.terminal.lock().is_focused = focused;
        self.place_panes();
        self.display.forget_damage();
        self.search_state = Default::default();
        self.inline_search_state = Default::default();
        self.mouse.hint_highlight_dirty = true;
        self.display.resize_next_frame();
        self.dirty = true;
    }

    fn new_tab(&mut self, proxy: &EventLoopProxy<Event>, shell: Option<String>) {
        #[cfg(not(windows))]
        let folder = tty::foreground_process_path(self.master_fd, self.shell_pid).ok();
        #[cfg(windows)]
        let folder = None;
        self.open_tab(proxy, shell, folder, "");
    }

    /// A new tab right after the one on screen, with `before` above its prompt.
    fn open_tab(
        &mut self,
        proxy: &EventLoopProxy<Event>,
        shell: Option<String>,
        folder: Option<PathBuf>,
        before: &str,
    ) {
        let Some(mut session) = self.new_session(proxy, shell, folder, before) else { return };
        let focused = self.terminal.lock().is_focused;
        self.swap_tab(&mut session);
        // The previous tab keeps its place; the new one goes right after it.
        self.background.insert(self.active_tab, session);
        self.active_tab += 1;
        self.show_active(focused);
    }

    /// Start a shell which is not on screen yet.
    fn new_session(
        &mut self,
        proxy: &EventLoopProxy<Event>,
        shell: Option<String>,
        folder: Option<PathBuf>,
        before: &str,
    ) -> Option<Session> {
        let mut pty_config = self.config.pty_config();
        if folder.is_some() {
            pty_config.working_directory = folder;
        }
        let cwd = pty_config.working_directory.as_ref().map(|p| p.to_string_lossy().into_owned());
        if let Some(shell) = shell {
            pty_config.shell = Some(tty::Shell::new(shell, Vec::new()));
        }

        let id = self.next_tab_id;
        let event_proxy = EventProxy::new(proxy.clone(), self.display.window.id(), id);
        let shell =
            Self::spawn_shell(&self.display, &self.config, &pty_config, event_proxy, before);
        let shell = match shell {
            Ok(shell) => shell,
            Err(err) => {
                log::error!("Could not start a shell: {err}");
                return None;
            },
        };
        self.next_tab_id += 1;

        let view = TabView::following(&self.display.command_input, cwd);
        let pane = PaneState::new(self.display.size_info);
        Some(Session { id, shell, view, unseen: false, pane, panes: Panes::default() })
    }

    /// Close the tab at `index`; the last one stays.
    fn close_tab(&mut self, index: usize) {
        if self.background.is_empty() || index > self.background.len() {
            return;
        }
        if index == self.active_tab {
            self.select_tab(if index == 0 { 1 } else { index - 1 });
        }
        let slot = if index > self.active_tab { index - 1 } else { index };
        self.background.remove(slot);
        if index < self.active_tab {
            self.active_tab -= 1;
        }
        // Nothing left to ask about if that tab went by itself.
        if let Some(CloseTarget::Tab(id)) = self.display.close_prompt.map(|p| p.target) {
            if self.tab_index(id).is_none() {
                self.display.dismiss_close_prompt();
            }
        }
        self.dirty = true;
    }

    /// Bring the tab at `index` of the bar forward, the settings tab included.
    fn show_tab(&mut self, index: usize) {
        let shells = self.background.len() + 1;
        if index == shells && self.display.settings.is_some() {
            self.display.show_settings();
        } else if index < shells {
            self.display.hide_settings();
            self.select_tab(index);
        }
        self.dirty = true;
    }

    /// Id of the shell tab at `index` of the bar.
    fn tab_id_at(&self, index: usize) -> Option<u64> {
        if index == self.active_tab {
            return Some(self.tab_id);
        }
        let slot = if index > self.active_tab { index - 1 } else { index };
        self.background.get(slot).map(|session| session.id)
    }

    /// Where the shell tab with `id` sits in the bar.
    fn tab_index(&self, id: u64) -> Option<usize> {
        if id == self.tab_id {
            return Some(self.active_tab);
        }
        if self.panes.sleepers.iter().any(|pane| pane.id == id) {
            return Some(self.active_tab);
        }
        let slot = self.background.iter().position(|tab| {
            tab.id == id || tab.panes.sleepers.iter().any(|pane| pane.id == id)
        })?;
        Some(slot + usize::from(slot >= self.active_tab))
    }

    fn running_tabs(&self) -> usize {
        let busy = |state| state == TabState::Running;
        usize::from(busy(self.display.tab_state()))
            + self.others().filter(|session| busy(session.view.state())).count()
    }

    /// Ask first when closing `target` would stop a command; `true` if asked.
    fn held_back(&mut self, target: CloseTarget) -> bool {
        // Asking for the same thing twice is an answer.
        if self.display.close_prompt.is_some_and(|prompt| prompt.target == target) {
            self.display.dismiss_close_prompt();
            return false;
        }
        let busy = |session: &Session| session.view.state() == TabState::Running;
        let running = match target {
            CloseTarget::Window => self.running_tabs(),
            CloseTarget::Pane(_) => usize::from(self.display.tab_state() == TabState::Running),
            CloseTarget::Tab(id) if id == self.tab_id => {
                let others = self.panes.sleepers.iter().filter(|pane| busy(pane));
                usize::from(self.display.tab_state() == TabState::Running) + others.count()
            },
            CloseTarget::Tab(id) => {
                let tab = self.background.iter().filter(|tab| tab.id == id);
                let panes = tab.flat_map(|tab| std::iter::once(tab).chain(&tab.panes.sleepers));
                panes.filter(|pane| busy(pane)).count()
            },
        };
        if running == 0 || self.display.window.hold {
            return false;
        }
        self.display.ask_close(target, running);
        self.dirty = true;
        true
    }

    /// The tabs as they are now, in bar order.
    fn saved_tabs(&self, with_output: bool) -> session::Saved {
        let output = |terminal: &FairMutex<Term<EventProxy>>| {
            if !with_output {
                return String::new();
            }
            let terminal = terminal.lock();
            let blocks = terminal.last_blocks(session::BLOCKS).into_iter().filter_map(|id| {
                let command = terminal.block_command(id)?;
                let output = terminal.block_output(id).unwrap_or_default();
                // The same commands are kept out of the history.
                (!command.starts_with(' ')).then(|| session::block_text(&command, &output))
            });
            blocks.collect()
        };
        // Folders on other computers cannot be opened here.
        let here = |folder: &Option<String>| {
            folder.clone().filter(|folder| !crate::display::is_remote(folder))
        };
        let saved = |tab: &Session| session::Tab {
            folder: here(&tab.view.shell_cwd),
            name: tab.view.tab_name.clone(),
            output: output(&tab.shell.terminal),
        };
        let shown = session::Tab {
            folder: here(&self.display.shell_cwd),
            name: self.display.tab_name.clone(),
            output: output(&self.terminal),
        };
        // Other panes come back as tabs after their own.
        let (before, after) = self.background.split_at(self.active_tab);
        let with_panes = |tab: &Session| {
            let mut tabs = vec![saved(tab)];
            tabs.extend(tab.panes.sleepers.iter().map(saved));
            tabs
        };
        let mut tabs: Vec<_> = before.iter().flat_map(with_panes).collect();
        let active = tabs.len();
        tabs.push(shown);
        tabs.extend(self.panes.sleepers.iter().map(saved));
        tabs.extend(after.iter().flat_map(with_panes));
        session::Saved { tabs, active }
    }

    /// Note which tabs are open, in case there is no time for it later.
    fn keep_session(&mut self) {
        if !self.remembered || session::mode() == session::Restore::Off {
            self.keeper = None;
            return;
        }
        if self.keeper.is_none() {
            self.keeper = session::Keeper::new(self.display.window.id().into());
        }
        let saved = self.saved_tabs(false);
        // A new shell has not told its folder yet.
        if let Some(keeper) = self.keeper.as_mut().filter(|_| self.display.shell_cwd.is_some())
        {
            keeper.save(saved);
        }
    }

    /// Save everything for the next start. The window is about to close.
    pub fn end_session(&mut self) {
        if let Some(mut keeper) = self.keeper.take() {
            keeper.save(self.saved_tabs(session::mode() == session::Restore::Output));
        }
        self.remembered = false;
    }

    fn close_window(&mut self) {
        self.end_session();
        self.background.clear();
        self.panes = Panes::default();
        self.active_tab = 0;
        self.display.window.hold = false;
        self.terminal.lock().exit();
    }

    fn apply_tab_request(&mut self, proxy: &EventLoopProxy<Event>) {
        let shells = self.background.len() + 1;
        let count = shells + usize::from(self.display.settings.is_some());
        let current = if self.display.settings_active() { shells } else { self.active_tab };
        let request = match self.display.tab_request.take() {
            // Panes first, then the tab they are in.
            Some(TabRequest::CloseActive)
                if !self.display.settings_active() && self.panes.layout.is_some() =>
            {
                Some(TabRequest::ClosePane)
            },
            Some(TabRequest::Split(_) | TabRequest::Focus(_) | TabRequest::Zoom)
                if self.display.settings_active() =>
            {
                return;
            },
            Some(TabRequest::ClosePane) if self.panes.layout.is_none() => {
                Some(TabRequest::CloseActive)
            },
            // The settings tab sits after the shells.
            Some(TabRequest::Close(index)) if index == shells => {
                self.display.close_settings();
                self.dirty = true;
                return;
            },
            Some(TabRequest::CloseActive) if self.display.settings_active() => {
                self.display.close_settings();
                self.dirty = true;
                return;
            },
            request => request,
        };

        // Closing something busy takes a second step.
        let request = match request {
            Some(TabRequest::KeepOpen) => {
                self.display.dismiss_close_prompt();
                self.dirty = true;
                return;
            },
            Some(TabRequest::ConfirmClose) => {
                match self.display.close_prompt.map(|prompt| prompt.target) {
                    Some(CloseTarget::Window) => Some(TabRequest::CloseWindow),
                    Some(CloseTarget::Tab(id)) => self.tab_index(id).map(TabRequest::Close),
                    Some(CloseTarget::Pane(id)) => {
                        self.display.dismiss_close_prompt();
                        self.close_pane(id);
                        return;
                    },
                    None => None,
                }
            },
            request => request,
        };
        let target = match request {
            Some(TabRequest::CloseWindow) => Some(CloseTarget::Window),
            Some(TabRequest::Close(index)) => self.tab_id_at(index).map(CloseTarget::Tab),
            Some(TabRequest::CloseActive) => Some(CloseTarget::Tab(self.tab_id)),
            Some(TabRequest::ClosePane) => Some(CloseTarget::Pane(self.tab_id)),
            _ => None,
        };
        if target.is_some_and(|target| self.held_back(target)) {
            return;
        }

        match request {
            Some(request @ (TabRequest::ToggleHidden | TabRequest::ToggleSide)) => {
                self.display.apply_tab_layout(request);
                self.dirty = true;
            },
            Some(TabRequest::Settings) => {
                self.display.toggle_settings();
                self.dirty = true;
            },
            Some(TabRequest::Shortcuts) => {
                self.display.toggle_settings_page(Page::Shortcuts);
                self.dirty = true;
            },
            Some(TabRequest::InputPosition) => {
                self.display.set_input_centered(!self.display.input_centered);
                self.dirty = true;
            },
            Some(TabRequest::NextTheme) => {
                self.display.change_setting(Row::Theme, 1, &self.config);
                self.dirty = true;
            },
            Some(TabRequest::New) => {
                self.display.hide_settings();
                self.new_tab(proxy, None);
            },
            Some(TabRequest::ShellMenu) => {
                self.display.toggle_shell_menu();
                self.dirty = true;
            },
            Some(TabRequest::NewWith(index)) => {
                let menu = self.display.shell_menu.take();
                if let Some(shell) = menu.and_then(|menu| menu.shells.into_iter().nth(index)) {
                    self.display.hide_settings();
                    self.new_tab(proxy, Some(shell));
                }
                self.dirty = true;
            },
            Some(TabRequest::Select(index)) => self.show_tab(index),
            Some(TabRequest::Split(down)) => self.split(proxy, down),
            Some(TabRequest::Focus(direction)) => {
                let node = self.panes.layout.as_ref();
                if let Some(id) = node.and_then(|node| node.neighbour(self.tab_id, direction)) {
                    self.focus_pane(id);
                }
            },
            Some(TabRequest::Zoom) if self.panes.layout.is_some() => {
                self.panes.zoomed = !self.panes.zoomed;
                let focused = self.terminal.lock().is_focused;
                self.show_active(focused);
            },
            Some(TabRequest::Zoom) => (),
            Some(TabRequest::ClosePane) => _ = self.close_pane(self.tab_id),
            // The others keep their order around it.
            Some(TabRequest::Move(index)) if !self.display.settings_active() => {
                self.active_tab = index.min(self.background.len());
                self.dirty = true;
            },
            Some(TabRequest::Move(_)) => (),
            Some(TabRequest::Next) => self.show_tab((current + 1) % count),
            Some(TabRequest::Previous) => self.show_tab((current + count - 1) % count),
            Some(TabRequest::Close(index)) if shells > 1 => self.close_tab(index),
            Some(TabRequest::CloseActive) if shells > 1 => self.close_tab(self.active_tab),
            // Closing the only tab closes the window.
            Some(TabRequest::Close(_) | TabRequest::CloseActive | TabRequest::CloseWindow) => {
                self.close_window();
            },
            // Answered above.
            Some(TabRequest::ConfirmClose | TabRequest::KeepOpen) | None => (),
        }
    }

    /// Deal with shell events which the on-screen handlers must not see.
    /// Returns `false` for events of the active tab to be handled as usual.
    pub fn handle_tab_event(&mut self, tab: u64, event: &EventType) -> bool {
        let terminal_event = match event {
            EventType::Terminal(event) => Some(event),
            _ => None,
        };
        if tab == self.tab_id {
            // An exiting shell closes its pane, or its tab while others remain.
            if matches!(terminal_event, Some(TerminalEvent::Exit))
                && !self.display.window.hold
                && self.close_pane(tab)
            {
                return true;
            }
            if matches!(terminal_event, Some(TerminalEvent::Exit))
                && !self.background.is_empty()
                && !self.display.window.hold
            {
                self.close_tab(self.active_tab);
                self.request_redraw();
                return true;
            }
            return false;
        }

        // Events of closed tabs are dropped.
        if matches!(terminal_event, Some(TerminalEvent::Exit)) {
            if !self.close_pane(tab) {
                if let Some(index) = self.tab_index(tab) {
                    self.close_tab(index);
                    self.request_redraw();
                }
            }
            return true;
        }
        let found = Self::session(&mut self.background, &mut self.panes, tab);
        let Some((session, visible)) = found else { return true };
        match terminal_event {
            Some(TerminalEvent::Wakeup) if visible => self.request_redraw(),
            Some(TerminalEvent::ShellMark(mark)) => {
                let ended = mark.starts_with("133;D") && session.view.running().is_some();
                session.unseen |= ended && !visible;
                self.display.swap_view(&mut session.view);
                self.display.out_of_sight = !visible;
                self.display.apply_shell_mark(mark);
                self.display.out_of_sight = false;
                self.display.swap_view(&mut session.view);
                if visible {
                    self.display.resize_next_frame();
                }
                self.request_redraw();
            },
            Some(TerminalEvent::PtyWrite(text)) => {
                session.shell.notifier.notify(text.clone().into_bytes());
            },
            Some(TerminalEvent::ColorRequest(index, format)) => {
                let text = format(self.display.colors[*index].0);
                session.shell.notifier.notify(text.into_bytes());
            },
            Some(TerminalEvent::TextAreaSizeRequest(format)) => {
                let text = format(session.pane.size_info.into());
                session.shell.notifier.notify(text.into_bytes());
            },
            _ => (),
        }
        true
    }

    fn request_redraw(&mut self) {
        self.dirty = true;
        if self.display.window.has_frame {
            self.display.window.request_redraw();
        }
    }

    /// Take the dock's colours after they changed.
    pub fn match_dock(&mut self) {
        self.display.match_dock(&self.config);
        self.dirty = true;
        if self.display.window.has_frame {
            self.display.window.request_redraw();
        }
    }

    /// Update the terminal window to the latest config.
    pub fn update_config(&mut self, new_config: Rc<UiConfig>) {
        let old_config = mem::replace(&mut self.config, new_config);

        // Apply ipc config if there are overrides.
        self.config = self.window_config.override_config_rc(self.config.clone());

        self.display.update_config(&self.config);
        self.terminal.lock().set_options(self.config.term_options());
        for session in self.others() {
            session.shell.terminal.lock().set_options(self.config.term_options());
        }

        // Reload cursor if its thickness has changed.
        if (old_config.cursor.thickness() - self.config.cursor.thickness()).abs() > f32::EPSILON {
            self.display.pending_update.set_cursor_dirty();
        }

        if old_config.font != self.config.font {
            let scale_factor = self.display.window.scale_factor as f32;
            // Do not update font size if it has been changed at runtime.
            if self.display.font_size == old_config.font.size().scale(scale_factor) {
                self.display.font_size = self.config.font.size().scale(scale_factor);
            }

            let font = self.config.font.clone().with_size(self.display.font_size);
            self.display.pending_update.set_font(font);
        }

        // Always reload the theme to account for auto-theme switching.
        self.display.window.set_theme(self.config.window.theme());

        // Update display if either padding options or resize increments were changed.
        let window_config = &old_config.window;
        if window_config.padding(1.) != self.config.window.padding(1.)
            || window_config.dynamic_padding != self.config.window.dynamic_padding
            || window_config.resize_increments != self.config.window.resize_increments
        {
            self.display.pending_update.dirty = true;
        }

        // Update title on config reload according to the following table.
        //
        // │cli │ dynamic_title │ current_title == old_config ││ set_title │
        // │ Y  │       _       │              _              ││     N     │
        // │ N  │       Y       │              Y              ││     Y     │
        // │ N  │       Y       │              N              ││     N     │
        // │ N  │       N       │              _              ││     Y     │
        if !self.preserve_title
            && (!self.config.window.dynamic_title
                || self.display.window.title() == old_config.window.identity.title)
        {
            self.display.window.set_title(self.config.window.identity.title.clone());
        }

        let opaque = self.display.opacity(&self.config) >= 1.;

        // Disable shadows for transparent windows on macOS.
        #[cfg(target_os = "macos")]
        self.display.window.set_has_shadow(opaque);

        #[cfg(target_os = "macos")]
        self.display.window.set_option_as_alt(self.config.window.option_as_alt());

        // Change opacity and blur state.
        self.display.window.set_transparent(!opaque);
        self.display.window.set_blur(self.config.window.blur);

        // Update hint keys.
        self.display.hint_state.update_alphabet(self.config.hints.alphabet());

        // Update cursor blinking.
        let event = Event::new(TerminalEvent::CursorBlinkingChange.into(), None);
        self.event_queue.push(event.into());

        self.dirty = true;
    }

    /// Get reference to the window's configuration.
    #[cfg(unix)]
    pub fn config(&self) -> &UiConfig {
        &self.config
    }

    /// Clear the window config overrides.
    #[cfg(unix)]
    pub fn reset_window_config(&mut self, config: Rc<UiConfig>) {
        // Clear previous window errors.
        self.message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.clear();

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Add new window config overrides.
    #[cfg(unix)]
    pub fn add_window_config(&mut self, config: Rc<UiConfig>, options: &ParsedOptions) {
        // Clear previous window errors.
        self.message_buffer.remove_target(LOG_TARGET_IPC_CONFIG);

        self.window_config.extend_from_slice(options);

        // Reload current config to pull new IPC config.
        self.update_config(config);
    }

    /// Draw the window.
    pub fn draw(&mut self, scheduler: &mut Scheduler) {
        self.display.window.requested_redraw = false;

        if self.occluded {
            return;
        }

        self.dirty = false;

        // Force the display to process any pending display update.
        self.display.process_renderer_update();

        // Request immediate re-draw if visual bell animation is not finished yet.
        if !self.display.visual_bell.completed() {
            // We can get an OS redraw which bypasses alacritty's frame throttling, thus
            // marking the window as dirty when we don't have frame yet.
            if self.display.window.has_frame {
                self.display.window.request_redraw();
            } else {
                self.dirty = true;
            }
        }

        if mem::take(&mut self.display.ask_system) {
            if let Some(theme) = self.display.window.system_theme() {
                self.display.follow_system(theme == winit::window::Theme::Light, &self.config);
            } else if let Some(proxy) = &self.proxy {
                crate::display::system::ask(proxy);
            }
        }

        // Every tab is named after its shell's directory.
        let mut labels: Vec<String> = self
            .background
            .iter()
            .map(|s| {
                let name = s.view.tab_name.as_ref().or(s.view.shell_cwd.as_ref());
                name.cloned().unwrap_or_else(|| "~".into())
            })
            .collect();
        labels.insert(self.active_tab, "~".into());
        let mut states: Vec<_> = self.background.iter().map(|s| s.view.state()).collect();
        states.insert(self.active_tab, Default::default());
        let mut notes: Vec<_> = self
            .background
            .iter()
            .map(|s| TabNote {
                command: s.view.running(),
                unseen: s.unseen || s.panes.sleepers.iter().any(|pane| pane.unseen),
            })
            .collect();
        notes.insert(self.active_tab, Default::default());
        self.display.set_tabs(labels, states, notes, self.active_tab);

        // Redraw the window.
        let terminal = self.terminal.lock();
        self.display.draw_pane(
            terminal,
            &self.message_buffer,
            &self.config,
            &mut self.search_state,
            true,
        );
        let mut running = false;
        for pane in self.panes.sleepers.iter_mut().filter(|_| !self.panes.zoomed) {
            running |= pane.view.state() == TabState::Running;
            self.display.swap_view(&mut pane.view);
            self.display.swap_pane(&mut pane.pane);
            self.display.refresh_input_visibility();
            self.display.draw_pane(
                pane.shell.terminal.lock(),
                &MessageBuffer::default(),
                &self.config,
                &mut SearchState::default(),
                false,
            );
            self.display.swap_pane(&mut pane.pane);
            self.display.swap_view(&mut pane.view);
        }
        self.display.finish_frame(scheduler, &self.config);
        #[cfg(all(feature = "screen-reader", not(any(target_os = "macos", windows))))]
        {
            let terminal = &self.terminal;
            crate::display::window::Window::speak(&mut self.display, || {
                let terminal = terminal.lock();
                let newest = terminal.last_blocks(1).pop();
                let output = newest.and_then(|id| terminal.block_output(id)).unwrap_or_default();
                // The end matters most.
                let skip = output.chars().count().saturating_sub(4000);
                output.chars().skip(skip).collect()
            });
        }

        self.keep_session();

        // Keep drawing while something is in motion, and no longer.
        if self.display.anim.running() {
            self.dirty = true;
            if self.display.window.has_frame {
                self.display.window.request_redraw();
            }
        }
        // Spinners and clocks need far fewer frames than that.
        let timer = TimerId::new(Topic::Pulse, self.display.window.id());
        let tick = self.display.next_tick().or(running.then(|| Duration::from_millis(500)));
        if let Some(every) = tick.filter(|_| !scheduler.scheduled(timer)) {
            let event = Event::new(EventType::Pulse, self.display.window.id());
            scheduler.schedule(event, every, false, timer);
        }
    }

    /// Process events for this terminal window.
    pub fn handle_event(
        &mut self,
        #[cfg(target_os = "macos")] event_loop: &ActiveEventLoop,
        event_proxy: &EventLoopProxy<Event>,
        clipboard: &mut Clipboard,
        scheduler: &mut Scheduler,
        event: WinitEvent<Event>,
    ) {
        match event {
            WinitEvent::AboutToWait
            | WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. } => {
                // Skip further event handling with no staged updates.
                if self.event_queue.is_empty() {
                    return;
                }

                // Continue to process all pending events.
            },
            WinitEvent::WindowEvent { ref event, .. } if self.pane_event(event) => return,
            event => {
                self.event_queue.push(event);
                return;
            },
        }

        // The window's close button asks once while commands are running.
        let closing = |event: &WinitEvent<Event>| {
            matches!(event, WinitEvent::WindowEvent { event: WindowEvent::CloseRequested, .. })
        };
        if self.event_queue.iter().any(closing) && self.held_back(CloseTarget::Window) {
            self.event_queue.retain(|event| !closing(event));
            self.display.window.request_redraw();
        }

        // Closing the window takes its background tabs with it.
        if self.event_queue.iter().any(|event| {
            matches!(event, WinitEvent::WindowEvent { event: WindowEvent::CloseRequested, .. })
        }) {
            self.end_session();
            self.background.clear();
            self.panes = Panes::default();
            self.active_tab = 0;
        }

        // A clone lets the tab code below borrow the window while this is held.
        let active_terminal = Arc::clone(&self.terminal);
        let mut terminal = active_terminal.lock();

        let old_is_searching = self.search_state.history_index.is_some();

        let context = ActionContext {
            cursor_blink_timed_out: &mut self.cursor_blink_timed_out,
            prev_bell_cmd: &mut self.prev_bell_cmd,
            message_buffer: &mut self.message_buffer,
            inline_search_state: &mut self.inline_search_state,
            search_state: &mut self.search_state,
            modifiers: &mut self.modifiers,
            notifier: &mut self.notifier,
            display: &mut self.display,
            mouse: &mut self.mouse,
            touch: &mut self.touch,
            dirty: &mut self.dirty,
            occluded: &mut self.occluded,
            terminal: &mut terminal,
            #[cfg(not(windows))]
            master_fd: self.master_fd,
            #[cfg(not(windows))]
            shell_pid: self.shell_pid,
            preserve_title: self.preserve_title,
            config: &self.config,
            event_proxy,
            #[cfg(target_os = "macos")]
            event_loop,
            clipboard,
            scheduler,
        };
        let mut processor = input::Processor::new(context);

        for event in self.event_queue.drain(..) {
            processor.handle_event(event);
        }

        // Process DisplayUpdate events.
        let updated = self.display.pending_update.dirty;
        if updated {
            Self::submit_display_update(
                &mut terminal,
                &mut self.display,
                &mut self.notifier,
                &self.message_buffer,
                &mut self.search_state,
                old_is_searching,
                &self.config,
            );
            self.dirty = true;
        }

        if self.dirty || self.mouse.hint_highlight_dirty {
            self.dirty |= self.display.update_highlighted_hints(
                &terminal,
                &self.config,
                &self.mouse,
                self.modifiers.state(),
            );
            self.mouse.hint_highlight_dirty = false;
        }

        drop(terminal);
        if updated && self.panes.layout.is_some() {
            self.fit_panes();
        }
        if self.display.tab_request.is_some() {
            self.apply_tab_request(event_proxy);
        }

        // Don't call `request_redraw` when event is `RedrawRequested` since the `dirty` flag
        // represents the current frame, but redraw is for the next frame.
        if self.dirty
            && self.display.window.has_frame
            && !self.occluded
            && !matches!(event, WinitEvent::WindowEvent { event: WindowEvent::RedrawRequested, .. })
        {
            self.display.window.request_redraw();
        }
    }

    /// ID of this terminal context.
    pub fn id(&self) -> WindowId {
        self.display.window.id()
    }

    /// Write the ref test results to the disk.
    pub fn write_ref_test_results(&self) {
        // Dump grid state.
        let mut grid = self.terminal.lock().grid().clone();
        grid.initialize_all();
        grid.truncate();

        let serialized_grid = json::to_string(&grid).expect("serialize grid");

        let size_info = &self.display.size_info;
        let size = TermSize::new(size_info.columns(), size_info.screen_lines());
        let serialized_size = json::to_string(&size).expect("serialize size");

        let serialized_config = format!("{{\"history_size\":{}}}", grid.history_size());

        File::create("./grid.json")
            .and_then(|mut f| f.write_all(serialized_grid.as_bytes()))
            .expect("write grid.json");

        File::create("./size.json")
            .and_then(|mut f| f.write_all(serialized_size.as_bytes()))
            .expect("write size.json");

        File::create("./config.json")
            .and_then(|mut f| f.write_all(serialized_config.as_bytes()))
            .expect("write config.json");
    }

    /// Submit the pending changes to the `Display`.
    fn submit_display_update(
        terminal: &mut Term<EventProxy>,
        display: &mut Display,
        notifier: &mut Notifier,
        message_buffer: &MessageBuffer,
        search_state: &mut SearchState,
        old_is_searching: bool,
        config: &UiConfig,
    ) {
        // Compute cursor positions before resize.
        let num_lines = terminal.screen_lines();
        let cursor_at_bottom = terminal.grid().cursor.point.line + 1 == num_lines;
        let origin_at_bottom = if terminal.mode().contains(TermMode::VI) {
            terminal.vi_mode_cursor.point.line == num_lines - 1
        } else {
            search_state.direction == Direction::Left
        };

        display.handle_update(terminal, notifier, message_buffer, search_state, config);

        let new_is_searching = search_state.history_index.is_some();
        if !old_is_searching && new_is_searching {
            // Scroll on search start to make sure origin is visible with minimal viewport motion.
            let display_offset = terminal.grid().display_offset();
            if display_offset == 0 && cursor_at_bottom && !origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(1));
            } else if display_offset != 0 && origin_at_bottom {
                terminal.scroll_display(Scroll::Delta(-1));
            }
        }
    }
}

impl Drop for WindowContext {
    fn drop(&mut self) {
        // Shutdown the terminal's PTY.
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}
