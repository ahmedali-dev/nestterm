//! The settings tab: what its rows do, and how it is drawn.

use super::*;
use crate::session;

/// The switch behind a row of the settings.
pub(super) fn switch_of(row: settings_panel::Row) -> Option<&'static learn::Switch> {
    use settings_panel::Row;
    Some(match row {
        Row::AutoMenu => &learn::AUTO_MENU,
        Row::ShellHistory => &learn::SHELL_HISTORY,
        Row::AskHelp => &learn::ASK_HELP,
        Row::Ghost => &learn::GHOST,
        Row::HiddenFiles => &learn::HIDDEN_FILES,
        Row::FollowSystem => &learn::FOLLOW_SYSTEM,
        Row::MatchDock => &learn::MATCH_DOCK,
        Row::Notify => &learn::NOTIFY,
        Row::HideSecrets => &learn::HIDE_SECRETS,
        _ => return None,
    })
}

/// The entry `step` places from `current`, wrapping round.
pub(super) fn cycle<T: Clone + PartialEq>(all: &[T], current: &T, step: i32) -> T {
    let at = all.iter().position(|v| v == current).unwrap_or(0) as i32;
    all[(at + step).rem_euclid(all.len() as i32) as usize].clone()
}

pub(super) fn title(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

impl Display {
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

    /// The part of the window the settings page covers.
    pub(super) fn settings_area(&self) -> tabs::Area {
        let size = self.whole;
        let (x, y) = match self.tab_layout {
            tabs::TabLayout::Top => (0., tabs::bar_height(size.cell_height())),
            tabs::TabLayout::Side => (size.sidebar(), 0.),
            tabs::TabLayout::Hidden => (0., 0.),
        };
        tabs::Area { x, y, width: size.width() - x, height: size.height() - y }
    }

    pub(super) fn remember_background(&mut self, name: String) {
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
            Effect::Slide(row, place) => self.slide_setting(row, place),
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
    fn slide_setting(&mut self, row: settings_panel::Row, place: u32) {
        use settings_panel::Row;
        match row {
            Row::Number(field) => {
                let value = field.at_place(place);
                if value != shape::current().get(field) {
                    self.set_shape(field, value);
                }
            },
            Row::Strength => {
                let wanted = (place as f32 / 50.).round() * 0.05;
                if (wanted - self.background_opacity).abs() > 0.01 {
                    self.fade_background(wanted - self.background_opacity);
                }
            },
            _ => (),
        }
    }

    /// Follow the pointer while a track is held. Returns whether one is.
    pub fn drag_setting(&mut self, x: usize, pressed: bool) -> bool {
        let layout = self.settings_active().then(|| self.settings_layout()).flatten();
        let Some(panel) = &mut self.settings else { return false };
        if !pressed {
            panel.sliding = None;
        }
        let Some(layout) = layout.filter(|_| panel.sliding.is_some()) else { return false };
        if let settings_panel::Effect::Slide(row, place) = panel.slide(&layout, x as f32) {
            self.slide_setting(row, place);
        }
        true
    }

    /// Open the settings file (0) or the terminal's own (1) in an editor.
    pub fn open_settings_file(&mut self, which: usize, config: &UiConfig) {
        let path = match which {
            0 => alacritty_terminal::settings::directory().map(|dir| dir.join("settings")),
            _ => config.config_paths.first().cloned(),
        };
        let message = match path.filter(|path| path.is_file()) {
            Some(path) => {
                system::open(&path);
                format!("Opened {}", path.display())
            },
            None if which == 0 => "Nothing has been changed yet, so there is no file".into(),
            None => "You have no nestterm.toml; the defaults are used".into(),
        };
        self.say(message);
    }

    pub(super) fn apply_text(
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
    pub(super) fn say(&mut self, message: String) {
        if let Some(panel) = &mut self.settings {
            panel.message = Some(message);
        }
    }

    /// Switch to a theme which was just written, or report why it was not.
    pub(super) fn use_theme(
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
    pub(super) fn theme_button(&mut self, index: usize, config: &UiConfig) {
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

    pub(super) fn set_shape(&mut self, field: shape::Field, value: u32) {
        shape::set(field, value);
        // Margins, paddings and the input's height all move the grid.
        self.resize_next_frame();
    }

    /// Take the value at `index` among what a row offers.
    pub(super) fn set_choice(&mut self, row: settings_panel::Row, index: usize, config: &UiConfig) {
        use settings_panel::{Control, Row};
        if row == Row::Density {
            if let Some((_, values)) = shape::DENSITIES.get(index) {
                for (field, value) in shape::DENSITY_FIELDS.into_iter().zip(*values) {
                    self.set_shape(field, value);
                }
            }
        } else if row == Row::ThemeActions {
            self.theme_button(index, config);
        } else if row == Row::Files {
            self.open_settings_file(index, config);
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

    pub(super) fn setting_control(&self, row: settings_panel::Row) -> settings_panel::Control {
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
            Row::Number(field) => {
                let value = shape::current().get(field);
                Control::Slider { value: field.show(value), at: field.place(value) }
            },
            Row::Strength => Control::Slider {
                value: self.setting_value(row),
                at: (self.background_opacity * 1000.) as u32,
            },
            Row::Restore => Control::Choices {
                options: vec!["Nothing".into(), "Tabs".into(), "Tabs and output".into()],
                current: session::mode() as usize,
            },
            Row::Files => {
                Control::Buttons(vec!["NestTerm settings".into(), "Terminal config".into()])
            },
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

    pub(super) fn settings_layout(&self) -> Option<settings_panel::Layout> {
        self.settings_layout_at(true)
    }

    /// `follow` brings the chosen row into view; the wheel may leave it.
    pub(super) fn settings_layout_at(&self, follow: bool) -> Option<settings_panel::Layout> {
        let panel = self.settings.as_ref()?;
        let mut section = "";
        let headed = panel.query.is_empty();
        let entries = panel
            .rows()
            .into_iter()
            .map(|row| settings_panel::Entry {
                heading: (headed && std::mem::replace(&mut section, row.section()) != row.section())
                    .then(|| row.section()),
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
        let size = &self.whole;
        let mut layout =
            settings_panel::Layout::new(size, area, page, entries, panel.scroll, follow);
        // The button which brings hidden tabs back has the corner.
        if self.tab_layout == tabs::TabLayout::Hidden {
            layout.close.x -= self.tab_geometry().toggle.width;
        }
        Some(layout)
    }

    /// Whether a setting is not what it was at first.
    pub(super) fn setting_changed(&self, row: settings_panel::Row) -> bool {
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
            Row::Restore => session::mode() != session::Restore::Tabs,
            Row::Animations => self.anim.speed != anim::Speed::Normal,
            Row::Background => self.background_name != "none",
            Row::Strength => (self.background_opacity - 0.35).abs() > 0.01,
            Row::Density => shape::density() != Some(1),
            _ => false,
        }
    }

    pub(super) fn reset_setting(&mut self, row: settings_panel::Row, config: &UiConfig) {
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
            Row::Density | Row::Restore => self.set_choice(row, 1, config),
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
                let size = self.whole;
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
            Row::Restore => {
                let modes = session::Restore::ALL.map(|mode| mode.1);
                let mode = cycle(&modes, &session::mode(), step);
                session::set_mode(mode);
                if mode == session::Restore::Output {
                    self.say("Output is saved on this computer, readable only by you".into());
                }
            },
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
            | Row::Notify
            | Row::HideSecrets
            | Row::FollowSystem
            | Row::MatchDock => {
                let Some(switch) = switch_of(row) else { return };
                switch.set(!switch.get());
                match row {
                    Row::ShellHistory => self.command_input.history = loaded_history(),
                    Row::AskHelp => forget_options(),
                    Row::MatchDock => self.match_dock(config),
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
            | Row::Files
            | Row::ThemeName
            | Row::Colors
            | Row::ThemeImport => (),
        }
    }

    pub(super) fn setting_value(&self, row: settings_panel::Row) -> String {
        use settings_panel::Row;
        match row {
            Row::InputStyle => title(self.command_input.prompt_style.name()),
            Row::SidebarWidth => {
                let size = self.whole;
                let width = tabs::side_width(size.cell_width(), size.width(), self.tab_columns);
                format!("{} columns", (width / size.cell_width()).round())
            },
            Row::Strength => format!("{:.0}%", self.background_opacity * 100.),
            Row::Prompt => "Set by NESTTERM_PROMPT".into(),
            _ => String::new(),
        }
    }

    /// The settings tab's page.
    pub(super) fn draw_settings(&mut self) {
        use settings_panel::{Control, Page};
        let Some(layout) = self.settings_layout() else { return };
        let Some(panel) = &self.settings else { return };
        let (page, selected) = (panel.page, panel.selected);
        let (editing, message) = (panel.editing.clone(), panel.message.clone());
        let (item, confirm_delete) = (panel.item, panel.confirm_delete);
        let (searching, query) = (panel.searching, panel.query.clone());
        let size = self.whole;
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
            if let Some((text, y)) = entry.heading {
                texts.push((text.into(), entry.area.x + 0.5 * cw, y, ui.accent));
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
                Control::Stepper(value) | Control::Slider { value, .. } => {
                    let Some(&part) = entry.parts.last() else { continue };
                    if let (Control::Slider { at, .. }, Some(&track)) =
                        (&entry.control, entry.parts.first().filter(|track| track.width > 0.))
                    {
                        let thick = (4. * scale).floor();
                        let y = track.y + (track.height - thick) / 2.;
                        let bar = tabs::Area { y, height: thick, ..track };
                        fill(&mut rects, bar, mix(surface, fg, 0.18), thick / 2.);
                        let done = track.width * *at as f32 / 1000.;
                        let filled = tabs::Area { width: done, ..bar };
                        fill(&mut rects, filled, ui.accent, thick / 2.);
                        let side = (0.8 * ch).floor();
                        let knob = tabs::Area {
                            x: track.x + done - side / 2.,
                            y: track.y + (track.height - side) / 2.,
                            width: side,
                            height: side,
                        };
                        boxed(&mut rects, knob, ui.accent, surface, side / 2.);
                    }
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
                    // Text which is hard to read is said to be so.
                    let found = design::contrast(fg, bg);
                    if found < 4.5 {
                        let note = format!("Text is hard to read on this background ({found:.1} of 4.5)");
                        let left = entry.label.0 + 10. * cw;
                        let note = fit(&note, a.x + a.width - left - cw);
                        let wide = design::width(&note) as f32 * cw;
                        texts.push((note, a.x + a.width - wide - 1.5 * cw, entry.label.1, ui.error));
                    }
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
        self.renderer.resize(&self.whole);
    }

    /// Text at a pixel position. The caller restores the renderer's size.
    /// How blocks or the input look with the sizes chosen now.
    pub(super) fn draw_sample(
        &self,
        page: settings_panel::Page,
        area: tabs::Area,
        rects: &mut Vec<RenderRect>,
        texts: &mut Vec<(String, f32, f32, crate::display::color::Rgb)>,
    ) {
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (self.whole.cell_width(), self.whole.cell_height());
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
            // The space under it, as far as the sample has room.
            let room = ((area.height - height) / 2. - 6. * scale).max(0.);
            let lift = shape.px(shape::Field::InputBottom, scale).min(room);
            let card = tabs::Area {
                x: area.x + margin.max(6. * scale),
                y: area.y + (area.height - height) / 2. - lift,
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
        let mut size = self.whole;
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

    /// The wheel over the theme cards moves through them.
    pub(super) fn scroll_themes(&mut self, x: usize, y: usize, pixels: f64) -> bool {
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
            settings_panel::themes_per_line(layout.column.1, self.whole.cell_width());
        let (first, lines) = settings_panel::theme_window(count, per_line, current, scroll);
        // A wheel notch moves one line of cards; a touchpad accumulates.
        let line = f64::from(self.whole.cell_height());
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
    pub(super) fn scroll_settings(
        &mut self,
        layout: &settings_panel::Layout,
        x: usize,
        y: usize,
        pixels: f64,
    ) -> bool {
        if !self.settings_active() || !layout.panel.contains(x as f32, y as f32) {
            return false;
        }
        let line = f64::from(self.whole.cell_height());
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

    pub(super) fn load_background(&mut self, name: &str) -> bool {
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
}
