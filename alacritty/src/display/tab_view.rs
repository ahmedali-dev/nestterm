//! The tab bar, the list of shells and the question about closing.

use super::*;

/// What a confirmation would close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    /// The tab with this id.
    Tab(u64),
    /// The pane with this id.
    Pane(u64),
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
pub(super) struct BarSlide {
    /// Set while the old bar leaves, with the sizes it was laid out for.
    pub(super) leaving: Option<(tabs::TabLayout, SizeInfo)>,
}

pub(super) fn reserve_tabs(size: &mut SizeInfo, layout: tabs::TabLayout, columns: f32) {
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

/// A dot on a tab's icon: something finished there unseen.
pub(super) fn unseen_dot(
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

impl Display {
    /// Move or hide the tabs, keeping the choice for new windows.
    pub fn set_tab_layout(&mut self, layout: tabs::TabLayout) {
        if layout != tabs::TabLayout::Hidden {
            self.shown_layout = layout;
        }
        if layout != self.tab_layout {
            let leaving = (layout == tabs::TabLayout::Hidden)
                .then_some((self.tab_layout, self.whole));
            self.bar_slide = Some(BarSlide { leaving });
            self.anim.start(anim::Motion::Bar);
        }
        self.tab_layout = layout;
        save_setting("tabs", layout.name());
        self.resize_next_frame();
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
    pub(super) fn corner_leaves(&self) -> bool {
        self.tab_layout == tabs::TabLayout::Hidden && self.last_alt_screen
    }

    /// Whether `x` is on the draggable edge of the side bar.
    pub fn on_tab_edge(&self, x: usize) -> bool {
        let grab = 4. * self.window.scale_factor as f32;
        self.tab_layout == tabs::TabLayout::Side
            && (x as f32 - self.whole.sidebar()).abs() <= grab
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
        let size = self.whole;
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
        let (_, rows) = self.shell_menu.as_ref()?.areas(anchor, &self.whole);
        rows.iter().position(|row| row.contains(x as f32, y as f32))
    }

    /// The list of shells, over everything else.
    pub(super) fn draw_shell_menu(&mut self) {
        let Some(menu) = self.shell_menu.clone() else { return };
        // Hiding the tabs takes the button, and the list, away.
        let Some(anchor) = self.tab_geometry().shells else { return };
        let size = self.whole;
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
        self.renderer.resize(&self.whole);
    }

    pub(super) fn tab_geometry(&self) -> tabs::Geometry {
        tabs::Geometry::scrolled(self.tab_layout, self.tabs.len(), &self.whole, self.first_tab)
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
        let row = 3.4 * self.whole.cell_height();
        // A wheel notch is a line, and moves one tab; a touchpad moves freely.
        let line = f64::from(self.whole.cell_height());
        self.tab_scroll_px +=
            if pixels.abs() == line { row * pixels.signum() as f32 } else { pixels as f32 };
        let steps = (self.tab_scroll_px / row).trunc();
        self.tab_scroll_px -= steps * row;
        let last = self.tabs.len().saturating_sub(tabs::side_capacity(&self.whole));
        let first = (self.first_tab.min(last) as isize - steps as isize).clamp(0, last as isize);
        if first as usize != self.first_tab {
            self.first_tab = first as usize;
            self.hover_tabs(x, y);
            self.redraw_all();
        }
        true
    }

    /// Scroll the side bar just far enough to show the current tab.
    pub(super) fn reveal_tab(&mut self) {
        let shown = tabs::side_capacity(&self.whole);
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
        let name = self.tab_name.as_ref().or(self.shell_cwd.as_ref());
        if let (Some(label), Some(name)) = (labels.get_mut(active), name) {
            label.clone_from(name);
        }
        for label in &mut labels {
            *label = warp::tilde(label, &home);
        }
        if self.command_input.tabs != labels {
            self.command_input.tabs.clone_from(&labels);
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

    /// Whether something lies over the panes and takes the mouse.
    pub fn window_has_menu(&self) -> bool {
        self.settings_active()
            || self.close_prompt.is_some()
            || self.shell_menu.is_some()
            || self.block_menu.is_some()
            || self.command_input.palette_open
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
    pub(super) fn close_prompt_areas(&self) -> [tabs::Area; 3] {
        let size = self.whole;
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

    pub(super) fn draw_close_prompt(&mut self) {
        let Some(prompt) = self.close_prompt else { return };
        let size = self.whole;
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
            CloseTarget::Pane(_) => "Close this pane?".to_string(),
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
        self.renderer.resize(&self.whole);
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
    pub(super) fn draw_tab_bar(&mut self) {
        // A bar which is coming or going is drawn off to the side.
        let motion = self.anim.progress(anim::Motion::Bar);
        let slide = self.bar_slide.filter(|_| motion < 1.);
        let leaving = slide.and_then(|slide| slide.leaving);
        let (layout, size) = leaving.unwrap_or((self.tab_layout, self.whole));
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
                (self.hovered_corner || !self.corner_leaves()).then_some(geometry.toggle),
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
        self.renderer.resize(&self.whole);
    }
}
