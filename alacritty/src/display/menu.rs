//! Drawing of the suggestion menu and the command palette.

use alacritty_terminal::vte::ansi::NamedColor;

use crate::display::anim::{self, Motion};
use crate::display::color::Rgb;
use crate::display::design::{self, Surfaces, mix};
use crate::display::popup::Popup;
use crate::display::tabs::Area;
use crate::display::{
    Display, complete, icons, input_layout, lookup, palette_shortcut, paths, section, shape,
};
use crate::renderer::rects::RenderRect;

type Text = (String, f32, f32, Rgb);

/// A menu as it was drawn.
#[derive(Debug, Clone, Default)]
pub struct Frame {
    rects: Vec<RenderRect>,
    texts: Vec<Text>,
}

/// Entries of a folder shown beside the menu.
const PREVIEW: usize = 7;

impl Display {
    /// Suggestions above the word being typed, and what is in a picked folder.
    pub(super) fn draw_menu(&mut self, base_line: usize, popup_n: usize, cursor_col: usize) {
        let size = self.size_info;
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let muted = design::readable(ui.muted, look.menu, fg, 4.5);

        let ci = &self.command_input;
        // The menu lists names, so match against the last part of a path.
        let word = paths::last_word(&ci.line_before_cursor()).text;
        let typed = word[word.rfind('/').map_or(0, |i| i + 1)..].to_string();
        let column = cursor_col.saturating_sub(design::width(&typed));
        // Names start right above the word they complete.
        let left = size.padding_x() + (column as f32 - 3.8) * cw;

        let entries = &ci.popup;
        let mut heads = Vec::new();
        for (i, entry) in entries.iter().enumerate() {
            if i == 0 || section(entry.1) != section(entries[i - 1].1) {
                heads.push(i);
            }
        }
        // One kind of thing needs no title, and the first word mixes them all.
        if heads.len() < 2 || paths::last_word(&ci.line_before_cursor()).command {
            heads.clear();
        }
        let shown_name = |entry: &paths::Entry| match entry.1 {
            "file" | "dir" | "exec" => {
                let trimmed = entry.0.strip_suffix('/').unwrap_or(&entry.0);
                entry.0[trimmed.rfind('/').map_or(0, |i| i + 1)..].to_string()
            },
            _ => entry.0.replace('\n', "↵"),
        };
        let names = entries.iter().map(|e| design::width(&shown_name(e))).max().unwrap_or(0);
        let about = entries.iter().map(|e| design::width(&e.2)).max().unwrap_or(0).min(46);
        let gap = if about > 0 { 2 } else { 0 };
        // Long names get the window's width, less what a description needs.
        let room = ((size.width() - size.sidebar()) / cw) as usize;
        let most = if about > 0 { 40 } else { 90 }.min(room.saturating_sub(10)).max(10);
        let names = names.clamp(10, most);
        let mut width = (names + gap + about + 8).clamp(30, 98) as f32 * cw;
        // While one word is typed the menu does not get narrower, so it does
        // not jump about with every letter.
        let begin = paths::last_word(&ci.line_before_cursor()).start;
        if let Some((_, widest)) = self.menu_width.filter(|held| held.0 == begin) {
            width = width.max(widest);
        }
        self.menu_width = Some((begin, width));

        let layout = {
            let lines = self.input_lines(&size);
            input_layout(ci.prompt_style, popup_n, lines, self.prompt_above())
        };
        let line = base_line + layout.popup_rows + layout.input_row;
        // Clear of the input's card, or of the text where there is none.
        let floor = size.padding_y() + line as f32 * ch - 0.55 * ch;
        let warp = ci.prompt_style == super::PromptStyle::Warp;
        let bottom = if warp { self.menu_floor - 6. * scale } else { floor };
        let selected = ci.popup_sel;
        let total = entries.len();
        // The input's own area starts lower than the space above it.
        let mut space = size;
        space.padding_top = self.menu_ceiling;
        let menu = Popup::new(&space, scale, left, bottom, width, total, selected, &heads);
        let items = entries[menu.start..menu.start + menu.rows.len()].to_vec();

        let radius = shape::current().px(shape::Field::MenuRadius, scale);
        let mut frame = Frame::default();
        let card = menu.card;
        let top = self.menu_edge(card.y);
        let drawn = Area { y: top, height: card.y + card.height - top, ..card };
        design::card(&mut frame.rects, drawn, look.menu, look.edge, radius, scale);
        for &(area, i) in &menu.heads {
            let title = section(self.command_input.popup[i].1).to_string();
            let y = area.y + (area.height - ch) / 2.;
            frame.texts.push((title, area.x + 0.6 * cw, y, mix(look.menu, muted, 0.85)));
        }
        self.pick_mark(&mut frame, &menu, look.picked, ui.accent, scale);

        for (i, (row, entry)) in menu.rows.iter().zip(&items).enumerate() {
            let picked = menu.start + i == selected;
            let (name, (_, kind, desc)) = (shown_name(entry), entry);
            let (icon, tint) = self.entry_icon(&name, kind);
            let back = if picked { look.picked } else { look.menu };
            let side = (ch * 0.82).floor();
            let at = (row.x + 1.1 * cw, row.y + (row.height - side) / 2., side);
            let tint = design::readable(tint, back, fg, 3.);
            icons::draw(&mut frame.rects, icon, at, tint, back);

            let x = row.x + 3.2 * cw;
            let y = row.y + (row.height - ch) / 2.;
            let room = ((row.x + row.width - x) / cw).max(0.) as usize;
            let fitted = match *kind {
                "recent" => design::fit_end,
                "file" | "dir" | "exec" => design::fit_middle,
                _ => design::fit,
            };
            // Without a description, the name has the row for itself.
            let name = fitted(&name, if desc.is_empty() { room } else { names.min(room) });
            let color = if picked { fg } else { mix(back, fg, 0.9) };
            frame.texts.push((name.clone(), x, y, color));
            if *kind != "recent" {
                highlight(&mut frame, &name, &typed, (x, y, cw), ui.accent, back, fg);
            }
            if room > names + 4 && !desc.is_empty() {
                let text = design::fit(desc, room - names - 2);
                let color = design::readable(ui.muted, back, fg, 4.5);
                frame.texts.push((text, x + (names + 2) as f32 * cw, y, color));
            }
        }
        scrollbar(&mut frame, &menu, total, mix(look.menu, fg, 0.28), ch);

        if let (Some(strip), Some((_, kind, desc))) = (menu.footer, items.get(selected - menu.start))
        {
            let rule = Area { height: scale.max(1.), ..strip };
            design::fill(&mut frame.rects, rule, mix(look.menu, fg, 0.1), 0.);
            let keys = if width > 56. * cw {
                "Ctrl+H/J or ↑↓ choose  Tab accept"
            } else {
                "Tab accept"
            };
            let keys = format!("{keys}  {}/{total}", selected + 1);
            let y = strip.y + (strip.height - ch) / 2.;
            let wide = design::width(&keys) as f32 * cw;
            let x = strip.x + 0.6 * cw;
            let end = strip.x + strip.width - wide - 0.4 * cw;
            let about = if desc.is_empty() { complete::kind_label(kind) } else { desc.as_str() };
            let about = design::fit(about, ((end - x) / cw - 2.).max(0.) as usize);
            frame.texts.push((about, x, y, muted));
            frame.texts.push((keys, end.max(strip.x), y, mix(look.menu, muted, 0.8)));
        }

        // A picked folder shows what is inside.
        let folder = items.get(selected - menu.start).filter(|e| matches!(e.1, "dir" | "recent"));
        if let Some((folder, ..)) = folder {
            let wide = 26. * cw;
            // On the other side when a wide menu leaves no room.
            let gap = 6. * scale;
            let after = card.x + card.width + gap;
            let before = card.x - gap - wide;
            let x = if after + wide >= size.width() - cw && before > size.sidebar() + cw {
                before
            } else {
                after
            };
            let cwd = self.command_input.cwd.clone().unwrap_or_else(|| "/".into());
            let path = paths::resolve(folder, std::path::Path::new(&cwd));
            let fits = x + wide < size.width() - cw;
            if let Some(listing) = fits.then(|| lookup::folder(&path, PREVIEW)).flatten() {
                let (names, more) = &*listing;
                let row = (1.35 * ch).floor();
                let lines = names.len() + usize::from(*more > 0 || names.is_empty());
                let height = lines as f32 * row + 12. * scale;
                let side = Area { x, y: card.y + card.height - height, width: wide, height };
                if side.y > self.menu_ceiling {
                    design::card(&mut frame.rects, side, look.menu, look.edge, radius, scale);
                    let mut y = side.y + 6. * scale;
                    for (name, is_folder) in names {
                        let kind = if *is_folder { "dir" } else { "file" };
                        let (icon, tint) = self.entry_icon(name, kind);
                        let small = (0.7 * ch).floor();
                        let at = (x + cw, y + (row - small) / 2., small);
                        icons::draw(&mut frame.rects, icon, at, tint, look.menu);
                        let text = design::fit(name, 21);
                        let at = y + (row - ch) / 2.;
                        frame.texts.push((text, x + 3. * cw, at, mix(look.menu, fg, 0.75)));
                        y += row;
                    }
                    let note = match (names.is_empty(), *more) {
                        (true, _) => Some("Empty".to_string()),
                        (_, 0) => None,
                        (_, more) => Some(format!("and {more} more")),
                    };
                    if let Some(note) = note {
                        let at = y + (row - ch) / 2.;
                        frame.texts.push((note, x + if names.is_empty() { cw } else { 3. * cw }, at, muted));
                    }
                }
            }
        }
        // Rows wait for the card to reach them.
        frame.texts.retain(|(_, _, y, _)| *y >= top);
        self.show_menu(frame, look.menu);
        self.popup_menu = Some(menu);
    }

    /// Top of the menu's card, on its way from where it was.
    fn menu_edge(&mut self, top: f32) -> f32 {
        let [mut from, to] = self.menu_top.unwrap_or([top, top]);
        if to != top {
            from = anim::lerp(from, to, self.anim.progress(Motion::Fit));
            self.anim.start(Motion::Fit);
        }
        self.menu_top = Some([from, top]);
        anim::lerp(from, top, self.anim.progress(Motion::Fit))
    }

    /// The palette and the history search, over everything else.
    pub(super) fn draw_palette(&mut self) {
        if !self.command_input.palette_open {
            return;
        }
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let muted = design::readable(ui.muted, look.menu, fg, 4.5);

        // Everything behind steps back.
        let dim = 0.35 * self.anim.progress(Motion::Menu);
        let all = RenderRect::new(0., 0., size.width(), size.height(), design::BLACK, dim);
        self.renderer.draw_rects(&size, &metrics, vec![all]);

        let ci = &self.command_input;
        let (total, selected) = (ci.popup.len(), ci.popup_sel);
        let menu = Popup::palette(&size, scale, total, selected);
        let items = ci.popup[menu.start..menu.start + menu.rows.len()].to_vec();
        let (history, asking) = (ci.history_search, ci.asking);
        let query = ci.palette_query.clone();
        let radius = shape::current().px(shape::Field::MenuRadius, scale) + 2. * scale;
        let mut frame = Frame::default();
        design::card(&mut frame.rects, menu.card, look.menu, look.edge, radius, scale);

        if let Some(line) = menu.search {
            let side = (1.05 * ch).floor();
            let at = (line.x + 1.8 * cw, line.y + (line.height - side) / 2., side);
            let icon = if history { icons::Icon::History } else { icons::Icon::Search };
            icons::draw(&mut frame.rects, icon, at, ui.accent, look.menu);
            let x = line.x + 4.6 * cw;
            let y = line.y + (line.height - ch) / 2.;
            let room = ((line.width - 7. * cw) / cw) as usize;
            let shown = design::fit_end(&query, room);
            let caret = Area {
                x: x + design::width(&shown) as f32 * cw,
                y: y + scale,
                width: (2. * scale).max(2.),
                height: ch - 2. * scale,
            };
            if !self.cursor_hidden {
                design::fill(&mut frame.rects, caret, ui.accent, scale);
            }
            if query.is_empty() {
                let hint = match asking {
                    Some(ask) => ask.hint(),
                    None if history => "Search earlier commands",
                    None => "Search actions, themes and settings",
                };
                frame.texts.push((design::fit(hint, room), x + 0.4 * cw, y, muted));
            } else {
                frame.texts.push((shown, x, y, fg));
            }
            let rule = Area {
                x: line.x + scale,
                y: line.y + line.height,
                width: line.width - 2. * scale,
                height: scale.max(1.),
            };
            design::fill(&mut frame.rects, rule, mix(look.menu, fg, 0.12), 0.);
        }
        let real = items.first().is_some_and(|entry| entry.1 != "none");
        if real {
            self.pick_mark(&mut frame, &menu, look.picked, ui.accent, scale);
        } else {
            self.pick_path = None;
        }
        for (i, (row, (name, kind, desc))) in menu.rows.iter().zip(&items).enumerate() {
            let picked = real && menu.start + i == selected;
            let back = if picked { look.picked } else { look.menu };
            let y = row.y + (row.height - ch) / 2.;
            if !real {
                frame.texts.push((name.clone(), row.x + 3.8 * cw, y, muted));
                continue;
            }
            let side = (0.95 * ch).floor();
            let at = (row.x + cw, row.y + (row.height - side) / 2., side);
            let tint = if picked { ui.accent } else { mix(back, fg, 0.6) };
            icons::draw(&mut frame.rects, icons::Icon::for_entry(name, kind), at, tint, back);

            // Keys at the right, the description in front of them.
            let mut end = row.x + row.width - 0.6 * cw;
            if let Some(keys) = palette_shortcut(name) {
                let wide = (design::width(&keys) + 2) as f32 * cw;
                let cap = Area { x: end - wide, y: y - 2. * scale, width: wide, height: ch + 4. * scale };
                design::fill(&mut frame.rects, cap, mix(back, fg, 0.1), 5. * scale);
                frame.texts.push((keys, cap.x + cw, y, mix(back, fg, 0.75)));
                end = cap.x - cw;
            }
            let x = row.x + 3.4 * cw;
            let room = ((end - x) / cw).max(0.) as usize;
            let title = design::fit(&name.replace('\n', " ↵ "), room);
            frame.texts.push((title.clone(), x, y, if picked { fg } else { mix(back, fg, 0.9) }));
            highlight(&mut frame, &title, &query, (x, y, cw), ui.accent, back, fg);
            let left = room.saturating_sub(design::width(&title) + 2);
            if left > 6 && !desc.is_empty() {
                let text = design::fit(desc, left);
                let at = end - design::width(&text) as f32 * cw;
                frame.texts.push((text, at, y, design::readable(ui.muted, back, fg, 4.5)));
            }
        }
        scrollbar(&mut frame, &menu, total, mix(look.menu, fg, 0.28), ch);
        if let Some(strip) = menu.footer {
            let y = strip.y + (strip.height - ch) / 2.;
            let keys = if asking.is_some() {
                "Enter accept   Esc cancel"
            } else if history {
                "↑↓ or Ctrl+H/J choose   Enter put in the input   Esc close"
            } else {
                "↑↓ or Ctrl+H/J choose   Enter run   Esc close"
            };
            let dim = mix(look.menu, muted, 0.85);
            let count = if real { format!("{}/{total}", selected + 1) } else { String::new() };
            let end = strip.x + strip.width - (design::width(&count) as f32 + 1.) * cw;
            let room = ((end - strip.x) / cw - 2.).max(0.) as usize;
            frame.texts.push((design::fit(keys, room), strip.x + cw, y, dim));
            frame.texts.push((count, end, y, dim));
        }
        self.show_menu(frame, look.menu);
        self.popup_menu = Some(menu);
    }

    /// Put a menu on screen, rising and fading in when it has just opened.
    fn show_menu(&mut self, frame: Frame, surface: Rgb) {
        if !self.menu_was_shown() {
            self.anim.start(Motion::Menu);
        }
        self.menu_drawn = true;
        let shown = self.anim.progress(Motion::Menu);
        let drop = (1. - shown) * 8. * self.window.scale_factor as f32;
        self.paint(&frame, shown, drop, surface);
        self.menu_frame = Some(frame);
    }

    fn menu_was_shown(&self) -> bool {
        self.menu_frame.is_some() && self.menu_drawn
    }

    fn paint(&mut self, frame: &Frame, strength: f32, drop: f32, surface: Rgb) {
        let metrics = self.glyph_cache.font_metrics();
        let mut rects = frame.rects.clone();
        for rect in &mut rects {
            rect.alpha *= strength;
            rect.y += drop;
        }
        let size = self.size_info;
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y, color) in &frame.texts {
            self.draw_text_at(text, *x, *y + drop, mix(surface, *color, strength));
        }
        self.renderer.resize(&self.size_info);
    }

    /// A menu which was open in the last frame and is not in this one.
    pub(super) fn draw_menu_leaving(&mut self) {
        let open = self.popup_menu.is_some() || self.command_input.palette_open;
        if open {
            return;
        }
        self.pick_path = None;
        self.menu_top = None;
        self.menu_width = None;
        let Some(frame) = self.menu_frame.take() else { return };
        if std::mem::take(&mut self.menu_drawn) {
            self.anim.start(Motion::MenuOut);
        }
        let gone = self.anim.progress(Motion::MenuOut);
        // Nothing to fade from once the input itself has gone.
        if gone >= 1. || self.input_hidden {
            return;
        }
        let bg = self.colors[NamedColor::Background];
        // Letters cannot fade, so they go first.
        let texts = if gone < 0.4 { frame.texts.clone() } else { Vec::new() };
        let part = Frame { rects: frame.rects.clone(), texts };
        self.paint(&part, 1. - gone, 0., bg);
        self.menu_frame = Some(frame);
    }

    /// The highlight behind the picked row, on its way from the last one.
    fn pick_mark(&mut self, frame: &mut Frame, menu: &Popup, fill: Rgb, accent: Rgb, scale: f32) {
        let picked = self.command_input.popup_sel.saturating_sub(menu.start);
        let Some(&row) = menu.rows.get(picked) else { return };
        // Another list is another place: gliding there would only distract.
        let ci = &self.command_input;
        let list = (format!("{}{}", ci.popup_line, ci.palette_query), ci.popup.len());
        if list != self.pick_list {
            self.pick_list = list;
            self.pick_path = None;
        }
        let [from, to] = self.pick_path.unwrap_or([row.y, row.y]);
        let mut from = from;
        if to != row.y {
            // Set off from wherever it has got to; long ways are jumped.
            let t = self.anim.progress(Motion::Pick);
            from = anim::lerp(from, to, t);
            if (from - row.y).abs() > 3.5 * row.height {
                from = row.y;
            }
            self.anim.start(Motion::Pick);
        }
        self.pick_path = Some([from, row.y]);
        let y = anim::lerp(from, row.y, self.anim.progress(Motion::Pick));
        let radius = 6. * scale;
        design::fill(&mut frame.rects, Area { y, ..row }, fill, radius);
        let bar = Area {
            x: row.x + 2. * scale,
            y: y + 0.25 * row.height,
            width: 3. * scale,
            height: 0.5 * row.height,
        };
        design::fill(&mut frame.rects, bar, accent, 1.5 * scale);
    }

    /// Icon and colour of an entry; files by what they hold.
    fn entry_icon(&self, name: &str, kind: &str) -> (icons::Icon, Rgb) {
        use icons::Icon;
        let color = |name: NamedColor| self.colors[name];
        let muted = self.ui().muted;
        let icon = match kind {
            "file" => Icon::for_file(name),
            _ => Icon::for_entry(name, kind),
        };
        let tint = match (kind, icon) {
            ("dir" | "recent", _) => color(NamedColor::Blue),
            ("exec", _) => color(NamedColor::Green),
            ("file", Icon::Code) => color(NamedColor::Cyan),
            ("file", Icon::Terminal) => color(NamedColor::Green),
            ("file", Icon::Image) => color(NamedColor::Magenta),
            ("file", Icon::Package) => color(NamedColor::Yellow),
            ("branch", _) => color(NamedColor::Yellow),
            ("option", _) => color(NamedColor::Cyan),
            ("script" | "pkg", _) => color(NamedColor::Magenta),
            _ => muted,
        };
        (icon, tint)
    }
}

/// Colour the letters which matched what was typed.
fn highlight(
    frame: &mut Frame,
    name: &str,
    typed: &str,
    (x, y, cw): (f32, f32, f32),
    accent: Rgb,
    back: Rgb,
    fg: Rgb,
) {
    let color = design::readable(accent, back, fg, 4.);
    for (index, c) in complete::matched(name, typed) {
        let before: String = name.chars().take(index).collect();
        let at = x + design::width(&before) as f32 * cw;
        frame.texts.push((c.to_string(), at, y, color));
    }
}

fn scrollbar(frame: &mut Frame, menu: &Popup, total: usize, color: Rgb, least: f32) {
    let Some(track) = menu.track else { return };
    let shown = menu.rows.len();
    let height = (track.height * shown as f32 / total as f32).max(least).min(track.height);
    let along = menu.start as f32 / (total - shown).max(1) as f32;
    let y = track.y + (track.height - height) * along;
    design::fill(&mut frame.rects, Area { y, height, ..track }, color, track.width / 2.);
}
