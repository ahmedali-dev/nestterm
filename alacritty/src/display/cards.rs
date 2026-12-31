//! What is drawn around the output and the input: block labels and buttons, the
//! command pinned to the top, the input's chips and the welcome screen. Every
//! clickable place is noted in [`Display::spots`] as it is drawn.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::term::blocks::BlockSpan;
use alacritty_terminal::vte::ansi::NamedColor;

use crate::display::anim::{self, Motion};
use crate::display::color::Rgb;
use crate::display::design::{self, Surfaces, mix};
use crate::display::tabs::{Area, TabLayout};
use crate::display::{Display, SizeInfo, icons, settings_panel, shape, shell_prompt, sources, warp};
use crate::renderer::rects::RenderRect;

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// List branches to switch to.
    Branch,
    /// Put the last command back in the input.
    Again,
    /// Put this command in the input.
    Insert(String),
    /// Show the start of a block.
    Top(u64),
    Tool(u64, Tool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Copy,
    Reuse,
    Bookmark,
    Fold,
}

type Label = (String, f32, f32, Rgb);

/// Shorten the newest different commands to those worth offering again.
fn recent_commands(history: &[String], most: usize) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for command in history.iter().rev() {
        let plain = !command.contains('\n') && command.trim().len() > 3;
        if plain && !command.starts_with("cd ") && !found.contains(command) {
            found.push(command.clone());
            if found.len() == most {
                break;
            }
        }
    }
    found
}

impl Display {
    /// The clickable place under a window position.
    pub fn spot_at(&self, x: usize, y: usize) -> Option<Spot> {
        if self.command_input.palette_open || self.settings_active() {
            return None;
        }
        // An open menu covers what is below it.
        let (x, y) = (x as f32, y as f32);
        if self.popup_menu.as_ref().is_some_and(|menu| menu.card.contains(x, y)) {
            return None;
        }
        self.spots.iter().rev().find(|(area, _)| area.contains(x, y)).map(|(_, spot)| spot.clone())
    }

    /// How far round spinners are, from 0 to 1. Still without animations.
    pub(super) fn turn(&self) -> f32 {
        match self.anim.speed {
            anim::Speed::Off => 0.,
            _ => (self.epoch.elapsed().as_millis() % 800 / 100) as f32 / 8.,
        }
    }

    /// Brightness of the running command's mark, which breathes slowly.
    pub(super) fn pulse(&self) -> f32 {
        if self.anim.speed == anim::Speed::Off {
            return 1.;
        }
        let turn = self.epoch.elapsed().as_secs_f32() * std::f32::consts::PI;
        0.7 + 0.3 * turn.sin()
    }

    /// The input's card on its way to a new height.
    pub(super) fn grown(&mut self, (top, bottom): (f32, f32), inset: (usize, usize)) -> (f32, f32) {
        let same = |path: &([f32; 2], f32)| path.1 == bottom;
        // Moved as a whole, such as by a resize: nothing to follow.
        let Some(([from, to], _)) = self.card_path.filter(|path| same(path) && inset.1 == 0) else {
            self.card_path = Some(([top, top], bottom));
            return (top, bottom);
        };
        let mut from = from;
        if to != top {
            from = anim::lerp(from, to, self.anim.progress(Motion::Grow));
            self.anim.start(Motion::Grow);
        }
        self.card_path = Some(([from, top], bottom));
        (anim::lerp(from, top, self.anim.progress(Motion::Grow)), bottom)
    }

    /// Exit status or running time of a block.
    fn block_status(&self, span: &BlockSpan) -> Option<(String, Rgb)> {
        let ui = self.ui();
        let took = span.header.as_ref().and_then(|header| header.millis).map(warp::duration_label);
        match (span.exit, took) {
            (Some(0), Some(took)) => Some((format!("{took} ✔"), ui.muted)),
            (Some(0), None) => Some(("✔".into(), ui.muted)),
            (Some(design::STOPPED), took) => {
                let took = took.map_or(String::new(), |took| format!("{took} "));
                Some((format!("{took}■ stopped"), self.stopped_color()))
            },
            (Some(code), Some(took)) => Some((format!("{took} ✘ exit {code}"), ui.error)),
            (Some(code), None) => Some((format!("✘ exit {code}"), ui.error)),
            (None, _) if self.shell_integration_seen && !self.shell_at_prompt => {
                let since = self.running_since?;
                let millis = since.elapsed().as_secs() * 1000;
                let time = if millis < 1000 { String::new() } else { warp::clock_label(millis) };
                // The two columns after it are for the spinner.
                Some((format!("{time}  "), ui.accent))
            },
            _ => None,
        }
    }

    /// Between a success and a failure: a command stopped by hand.
    fn stopped_color(&self) -> Rgb {
        mix(self.ui().muted, self.colors[NamedColor::Yellow], 0.6)
    }

    /// Where text in a row at `y` has to end to stay clear of the corner button
    /// which brings hidden tabs back.
    fn clear_of_corner(&self, right: f32, y: f32) -> f32 {
        if self.tab_layout != TabLayout::Hidden {
            return right;
        }
        let button = self.tab_geometry().toggle;
        let gap = 0.6 * self.size_info.cell_width();
        if y < button.y + button.height { right.min(button.x - gap) } else { right }
    }

    /// Folder, branch, time and status of every block, the buttons of the one
    /// under the pointer, and the command of one which starts above the top.
    pub(super) fn draw_block_labels(
        &mut self,
        spans: &[BlockSpan],
        size: &SizeInfo,
        // While searching, a match may be on the top row, so nothing covers it.
        searching: bool,
    ) {
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let cols = size.columns();
        let ui = self.ui();
        let home = std::env::var("HOME").unwrap_or_default();
        let row_y = |line: i32| size.padding_y() + line as f32 * ch;
        let right = size.padding_x() + cols as f32 * cw;
        let on_screen = |line: i32| line >= 0 && line < size.screen_lines() as i32;
        let pinned = !searching && spans.first().is_some_and(|span| pins(span, size));

        let mut labels: Vec<Label> = Vec::new();
        let mut tools = None;
        let mut rects = Vec::new();
        for (index, span) in spans.iter().enumerate() {
            let status = self.block_status(span);
            // Without a row of its own, the status sits beside the command.
            let line = span.header.as_ref().map_or(span.start, |header| header.line);
            if !on_screen(line) || (index == 0 && pinned) {
                continue;
            }
            let y = row_y(line);
            let mut end = self.clear_of_corner(right, y);
            let taken = if span.header.is_none() { span.header_len + 1 } else { 0 };
            if let Some((text, color)) = status {
                let wide = design::width(&text);
                if taken + wide < cols {
                    if span.exit.is_none() {
                        let side = (0.8 * ch).floor();
                        let at = (end - side, y + (ch - side) / 2., side);
                        let back = self.colors[NamedColor::Background];
                        icons::spinner(&mut rects, at, color, back, self.turn());
                    }
                    end -= wide as f32 * cw;
                    labels.push((text, end, y, color));
                    end -= 1.5 * cw;
                }
            }
            if self.hovered_block == Some(span.id) {
                let room = ((end - size.padding_x()) / cw) as usize;
                if room > taken + 14 {
                    let wide = 3.2 * cw;
                    let start = end - 4. * wide;
                    tools = Some((span.clone(), start, y));
                    end = start - cw;
                }
            }
            if let Some(header) = &span.header {
                let room = ((end - size.padding_x()) / cw).max(0.) as usize;
                let cwd = header.cwd.as_deref().map_or(String::new(), |cwd| warp::tilde(cwd, &home));
                let cwd = design::fit_end(&cwd, room);
                let mut x = size.padding_x();
                let used = design::width(&cwd);
                labels.push((cwd, x, y, ui.muted));
                x += (used + 2) as f32 * cw;
                if let Some(branch) = &header.branch {
                    let branch = design::fit(branch, room.saturating_sub(used + 4));
                    if !branch.is_empty() {
                        let color = mix(ui.muted, self.colors[NamedColor::Yellow], 0.5);
                        let side = (0.7 * ch).floor();
                        let at = (x, y + (ch - side) / 2., side);
                        let back = self.colors[NamedColor::Background];
                        icons::draw(&mut rects, icons::Icon::Branch, at, color, back);
                        labels.push((branch, x + 2. * cw, y, color));
                    }
                }
            }
        }
        let metrics = self.glyph_cache.font_metrics();
        self.renderer.draw_rects(&self.size_info, &metrics, rects);
        for (text, x, y, color) in &labels {
            self.draw_text_at(text, *x, *y, *color);
        }
        if let Some((span, x, y)) = tools {
            self.draw_tools(&span, x, y);
        }
        if let Some(span) = spans.first().filter(|_| pinned) {
            self.draw_pinned(&span.clone());
        }
        self.renderer.resize(&self.size_info);
    }

    /// Copy, reuse, bookmark and collapse.
    fn draw_tools(&mut self, span: &BlockSpan, x: f32, y: f32) {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let wide = 3.2 * cw;
        let done = self.copied_block == Some(span.id);
        let all = Area { x, y: y - 4. * scale, width: 4. * wide, height: ch + 8. * scale };
        let mut rects = Vec::new();
        design::outlined(&mut rects, all, look.menu, look.edge, 7. * scale, scale);
        let mut name = None;
        let folds = span.folded.is_some() || (span.exit.is_some() && span.end - span.start > 1);
        for (i, tool) in [Tool::Copy, Tool::Reuse, Tool::Bookmark, Tool::Fold].into_iter().enumerate() {
            let area = Area { x: x + i as f32 * wide, width: wide, ..all };
            let spot = Spot::Tool(span.id, tool);
            let over = self.hovered_spot.as_ref() == Some(&spot);
            let usable = tool != Tool::Fold || folds;
            let mut back = look.menu;
            if over && usable {
                back = look.picked;
                let inner = Area {
                    x: area.x + 2. * scale,
                    y: area.y + 2. * scale,
                    width: area.width - 4. * scale,
                    height: area.height - 4. * scale,
                };
                design::fill(&mut rects, inner, back, 5. * scale);
            }
            let (icon, label) = match tool {
                Tool::Copy if done => (icons::Icon::Copy, "Copied"),
                Tool::Copy => (icons::Icon::Copy, "Copy"),
                Tool::Reuse => (icons::Icon::Rerun, "Use again"),
                Tool::Bookmark if span.bookmarked => (icons::Icon::Bookmark, "Remove bookmark"),
                Tool::Bookmark => (icons::Icon::Bookmark, "Bookmark"),
                Tool::Fold if span.folded.is_some() => (icons::Icon::Show, "Show output"),
                Tool::Fold => (icons::Icon::Hide, "Hide output"),
            };
            let color = match tool {
                Tool::Copy if done => ui.success,
                Tool::Bookmark if span.bookmarked => ui.accent,
                _ if !usable => mix(back, fg, 0.25),
                _ if over => fg,
                _ => mix(back, fg, 0.65),
            };
            let side = (0.8 * ch).floor();
            let at = (area.x + (wide - side) / 2., area.y + (area.height - side) / 2., side);
            icons::draw(&mut rects, icon, at, color, back);
            if usable {
                self.spots.push((area, spot));
            }
            if (over && usable) || (done && tool == Tool::Copy) {
                name = Some((label, if done && tool == Tool::Copy { ui.success } else { fg }));
            }
        }
        // The name of the button, in front of them all.
        if let Some((label, _)) = name {
            let width = (design::width(label) + 2) as f32 * cw;
            let tip = Area { x: x - width - 4. * scale, width, ..all };
            design::outlined(&mut rects, tip, look.menu, look.edge, 7. * scale, scale);
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        if let Some((label, color)) = name {
            let at = x - (design::width(label) + 1) as f32 * cw - 4. * scale;
            self.draw_text_at(label, at, y, color);
        }
    }

    /// The command stays in sight while its output scrolls below.
    fn draw_pinned(&mut self, span: &BlockSpan) {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let margin = shape::current().px(shape::Field::Margin, scale);
        // Its lower edge meets the next row, which stays readable.
        let left = size.sidebar() + margin;
        let top = size.padding_y() - 9. * scale;
        let right = self.clear_of_corner(size.width() - margin, top);
        let text_right = (size.padding_x() + size.columns() as f32 * cw).min(right - cw);
        let area = Area {
            x: left,
            y: top,
            width: right - left,
            height: ch + 9. * scale,
        };
        let spot = Spot::Top(span.id);
        let over = self.hovered_spot.as_ref() == Some(&spot);
        let back = if over { mix(look.menu, ui.accent, 0.12) } else { look.menu };
        let radius = shape::current().px(shape::Field::BlockRadius, scale).min(area.height / 2.);
        let mut rects = Vec::new();
        design::outlined(&mut rects, area, back, look.edge, radius, scale);
        if span.exit.is_none() && self.running_since.is_some() {
            let side = (0.8 * ch).floor();
            let at = (text_right - side, area.y + (area.height - side) / 2., side);
            icons::spinner(&mut rects, at, ui.accent, back, self.turn());
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        self.spots.push((area, spot));

        let y = area.y + (area.height - ch) / 2.;
        let mut end = text_right;
        if let Some((text, color)) = self.block_status(span) {
            end -= design::width(&text) as f32 * cw;
            self.draw_text_at(&text, end, y, design::readable(color, back, fg, 4.));
        }
        self.draw_text_at("↑", size.padding_x(), y, ui.accent);
        let x = size.padding_x() + 2. * cw;
        let room = ((end - x) / cw - 2.).max(0.) as usize;
        let command = span.command.replace('\n', " ↵ ");
        self.draw_text_at(&design::fit(&command, room), x, y, fg);
    }

    /// Small buttons at the right of the input: branch and last result.
    /// They leave as the command comes near, and stay away when the shell's own
    /// prompt, the last part of `place`, says the same.
    pub(super) fn input_chips(
        &mut self,
        rects: &mut Vec<RenderRect>,
        labels: &mut Vec<Label>,
        place: Option<(Option<&str>, &str)>,
        text_col: usize,
        (right, y): (f32, f32),
        panel: Rgb,
    ) {
        let size = self.size_info;
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let ci = &self.command_input;
        let widest = ci.text.split('\n').map(design::width).max().unwrap_or(0);
        let ghost = ci.suggestion().map_or(0, |ghost| design::width(&ghost));
        let offered = if ghost > 0 { ghost + design::width(ci.next_hint()) } else { 16 };
        let taken = if ci.text.is_empty() { offered } else { widest + ghost };
        let limit = size.padding_x() + (text_col + taken + 3) as f32 * cw;

        let mut chips: Vec<(Spot, icons::Icon, String, Rgb)> = Vec::new();
        let last = self.command_blocks.last().and_then(|block| {
            let took = self.last_took.unwrap_or(block.duration?.as_millis() as u64);
            let took = warp::duration_label(took);
            Some((block.exit_code?, took))
        });
        let told = |code| {
            place.is_some_and(|(_, prompt)| match code {
                0 => shell_prompt::tells_time_taken(prompt),
                code => shell_prompt::tells_exit(prompt, code),
            })
        };
        if let Some((code, took)) = last.filter(|(code, _)| !told(*code)) {
            let (text, color) = match code {
                0 => (took, ui.success),
                design::STOPPED => ("stopped".into(), self.stopped_color()),
                code => (format!("exit {code}"), ui.error),
            };
            chips.push((Spot::Again, icons::Icon::Rerun, text, color));
        }
        if let Some((branch, prompt)) = place {
            if let Some(branch) = branch.filter(|branch| !shell_prompt::names(prompt, branch)) {
                let color = self.colors[NamedColor::Yellow];
                chips.push((Spot::Branch, icons::Icon::Branch, design::fit(branch, 22), color));
            }
        }
        let mut end = right + 0.8 * cw;
        for (spot, icon, text, color) in chips {
            let width = (design::width(&text) as f32 + 3.8) * cw;
            if end - width < limit {
                break;
            }
            let over = self.hovered_spot.as_ref() == Some(&spot);
            let back = mix(panel, fg, if over { 0.16 } else { 0.07 });
            let area = Area { x: end - width, y: y - 3. * scale, width, height: ch + 6. * scale };
            design::fill(rects, area, back, area.height / 2.);
            let color = design::readable(color, back, fg, 3.);
            let side = (0.72 * ch).floor();
            let at = (area.x + 0.9 * cw, area.y + (area.height - side) / 2., side);
            icons::draw(rects, icon, at, color, back);
            labels.push((text, area.x + 2.9 * cw, y, mix(back, fg, if over { 1. } else { 0.8 })));
            self.spots.push((area, spot));
            end = area.x - 0.7 * cw;
        }
    }

    /// The search field, in the place of the command input.
    pub(super) fn draw_search_bar(
        &mut self,
        label: &str,
        text: &str,
        found: bool,
        position: &str,
        typing: bool,
    ) {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let margin = shape::current().px(shape::Field::Margin, scale);
        let top = size.padding_y() + (size.screen_lines() as f32 + 0.3) * ch;
        let x = size.sidebar() + margin;
        let area = Area {
            x,
            y: top,
            width: size.width() - x - margin,
            height: (size.height() - margin - top).max(ch),
        };
        let missing = !text.is_empty() && !found;
        let hue = if missing { ui.error } else { ui.accent };
        let radius = shape::current().px(shape::Field::InputRadius, scale).min(area.height / 2.);
        let mut rects = Vec::new();
        design::outlined(&mut rects, area, look.menu, mix(bg, hue, 0.6), radius, scale);
        let y = (area.y + (area.height - ch) / 2.).floor();
        let side = (0.8 * ch).floor();
        let left = size.padding_x();
        icons::draw(
            &mut rects,
            icons::Icon::Search,
            (left, area.y + (area.height - side) / 2., side),
            hue,
            look.menu,
        );

        // The state at the right gives way to the text.
        let start = left + 2.6 * cw;
        let right = size.padding_x() + size.columns() as f32 * cw;
        let note = if missing { "No matches" } else { position };
        let note_x = right - design::width(note) as f32 * cw;
        let noted = note_x - start > 24. * cw;
        let end = if noted { note_x - 2. * cw } else { right };
        let room = ((end - start) / cw - 1.).max(1.) as usize;
        let shown = design::fit_end(text, room);
        if typing {
            let caret = (2. * scale).max(2.).floor();
            let at = start + design::width(&shown) as f32 * cw;
            rects.push(RenderRect::rounded(at, y + scale, caret, ch - 2. * scale, hue, 1., caret / 2.));
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        if text.is_empty() {
            self.draw_text_at(&design::fit(label, room), start + 0.6 * cw, y, ui.muted);
        }
        self.draw_text_at(&shown, start, y, fg);
        if noted {
            self.draw_text_at(note, note_x, y, if missing { ui.error } else { ui.muted });
        }
        self.renderer.resize(&self.size_info);
    }

    /// Greeting around the centred input, and ways to carry on.
    pub(super) fn draw_welcome(&mut self, input_top: f32, input_bottom: f32) {
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let view = size.width() - size.sidebar();
        let middle = size.sidebar() + view / 2.;
        let written = self.anim.progress(Motion::Welcome);

        let mut rects = Vec::new();
        let mut texts: Vec<Label> = Vec::new();
        let title = "What would you like to run?";
        if input_top > size.padding_y() + 6. * ch {
            let side = (2.6 * ch).floor();
            let tile = Area { x: middle - side / 2., y: input_top - 5.2 * ch, width: side, height: side };
            let back = mix(bg, ui.accent, 0.2);
            design::fill(&mut rects, tile, back, 14. * scale);
            let icon = side * 0.8;
            let at = (tile.x + (side - icon) / 2., tile.y + (side - icon) / 2., icon);
            icons::logo(&mut rects, at, [fg, ui.success, ui.accent], back);
            let letters = (title.len() as f32 * written).round() as usize;
            let x = middle - title.len() as f32 * cw / 2.;
            texts.push((title.chars().take(letters).collect(), x, input_top - 1.7 * ch, fg));
        }

        // Folders and commands used lately, side by side where they fit.
        let home = std::env::var("HOME").unwrap_or_default();
        let here = self.shell_cwd.clone().unwrap_or_default();
        let folders: Vec<(String, String)> = sources::visited()
            .iter()
            .rev()
            .filter(|dir| **dir != here && std::path::Path::new(dir).is_dir())
            .take(3)
            .map(|dir| {
                let shown = warp::tilde(dir, &home);
                let command = format!("cd {}", super::paths::escape(&shown, None));
                (shown, command)
            })
            .collect();
        let commands: Vec<(String, String)> = recent_commands(&self.command_input.history, 3)
            .into_iter()
            .map(|command| (command.clone(), command))
            .collect();
        let bottom = size.height() - size.padding_bottom();
        let total = (view - 4. * cw).min(88. * cw);
        let lists = [
            ("Recent folders", icons::Icon::Folder, folders),
            ("Recent commands", icons::Icon::History, commands),
        ];
        let lists: Vec<_> = lists.into_iter().filter(|list| !list.2.is_empty()).collect();
        let stacked = total < 60. * cw;
        let gap = 2. * cw;
        let columns = if stacked { 1 } else { lists.len().max(1) };
        let wide = (total - gap * (columns - 1) as f32) / columns as f32;
        let row = (1.75 * ch).floor();
        let mut y = input_bottom + 1.1 * ch;
        let top = y;
        let mut lowest = y;
        for (i, (heading, icon, entries)) in lists.into_iter().enumerate() {
            let x = middle - total / 2. + if stacked { 0. } else { i as f32 * (wide + gap) };
            if !stacked {
                y = top;
            }
            if y + ch + row > bottom {
                break;
            }
            texts.push((heading.into(), x + cw, y, ui.muted));
            y += 1.5 * ch;
            for (shown, command) in entries {
                if y + row > bottom {
                    break;
                }
                let area = Area { x, y, width: wide, height: row };
                let spot = Spot::Insert(command);
                let over = self.hovered_spot.as_ref() == Some(&spot);
                let back = mix(bg, fg, if over { 0.1 } else { 0.035 });
                let inner = Area { height: row - 3. * scale, ..area };
                design::fill(&mut rects, inner, back, 7. * scale);
                let side = (0.8 * ch).floor();
                let at = (x + cw, y + (inner.height - side) / 2., side);
                let tint = if over { ui.accent } else { ui.muted };
                icons::draw(&mut rects, icon, at, tint, back);
                let room = ((wide - 4.5 * cw) / cw).max(1.) as usize;
                let shown = match icon {
                    icons::Icon::Folder => design::fit_end(&shown, room),
                    _ => design::fit(&shown, room),
                };
                let color = mix(back, fg, if over { 1. } else { 0.85 });
                texts.push((shown, x + 3.2 * cw, y + (inner.height - ch) / 2., color));
                self.spots.push((area, spot));
                y += row;
            }
            y += 0.6 * ch;
            lowest = lowest.max(y);
        }

        // Three keys to start with; the rest are a key away.
        let list = settings_panel::shortcuts();
        let wanted = ["Command palette", "Search earlier commands", "Show these shortcuts"];
        let keys: Vec<_> = wanted
            .iter()
            .filter_map(|what| list.iter().find(|(_, name)| name == what))
            .zip(["Commands", "History", "Shortcuts"])
            .collect();
        let columns = |keys: &str, what: &str| keys.chars().count() + what.len() + 3;
        let all: usize = keys.iter().map(|((k, _), what)| columns(k, what) + 3).sum::<usize>() - 3;
        let y = lowest + 0.7 * ch;
        if y + 1.3 * ch < bottom && all as f32 * cw < view - 2. * cw {
            let mut x = middle - all as f32 * cw / 2.;
            for ((key, _), what) in keys {
                let wide = (key.chars().count() + 2) as f32 * cw;
                let cap = Area { x, y: y - 2. * scale, width: wide, height: ch + 4. * scale };
                design::fill(&mut rects, cap, mix(bg, fg, 0.08), 6. * scale);
                texts.push((key.clone(), x + cw, y, mix(bg, fg, 0.8)));
                texts.push((what.into(), x + wide + cw, y, ui.muted));
                x += (columns(key, what) + 3) as f32 * cw;
            }
        }
        for rect in &mut rects {
            rect.alpha *= written;
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y, color) in texts {
            // The greeting types; the rest fades in behind it.
            let color = if y < input_top { color } else { mix(bg, color, written) };
            self.draw_text_at(&text, x, y, color);
        }
        self.renderer.resize(&self.size_info);
    }
}

/// Whether a block's command has scrolled away while its output is in view.
fn pins(span: &BlockSpan, size: &SizeInfo) -> bool {
    span.start < 0 && !span.command.is_empty() && span.end >= 2 && size.screen_lines() > 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_different_commands_newest_first() {
        let history = ["make", "ls", "cd /tmp", "git log", "make", "a\nb"].map(String::from);
        assert_eq!(recent_commands(&history, 3), ["make", "git log"]);
    }
}
