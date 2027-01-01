//! The search field: a small bar at the top right, over the output.

use super::cards::Spot;
use super::design::Surfaces;
use super::*;

/// Buttons of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindTool {
    Case,
    Regex,
    Block,
    Previous,
    Next,
    Close,
}

/// Which match is shown, and how many there are.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Tally {
    pub at: Option<usize>,
    pub total: usize,
    /// Counting stopped early.
    pub more: bool,
}

impl Tally {
    fn label(self) -> String {
        let more = if self.more { "+" } else { "" };
        match self.at {
            Some(at) => format!("{} of {}{more}", at + 1, self.total),
            None => format!("{}{more}", self.total),
        }
    }
}

/// The expression to search for. Plain text is taken as it is.
pub fn pattern(text: &str, case: bool, regex: bool) -> String {
    let body = if regex {
        text.to_owned()
    } else {
        text.chars().fold(String::new(), |mut body, c| {
            if r"\.+*?()|[]{}^$#&-~".contains(c) {
                body.push('\\');
            }
            body.push(c);
            body
        })
    };
    format!("({}{body})", if case { "?-i:" } else { "?i:" })
}

impl Display {
    /// The bar's place, and the part of it for the text.
    fn find_areas(&self) -> (tabs::Area, tabs::Area) {
        let size = self.size_info;
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let margin = shape::current().px(shape::Field::Margin, scale).max(6. * scale);
        let top = match self.tab_layout {
            tabs::TabLayout::Top => tabs::bar_height(ch),
            _ => 0.,
        } + margin;
        let right = self.clear_of_corner(size.width() - margin, top);
        let width = (62. * cw).min(right - size.sidebar() - margin).floor();
        let bar = tabs::Area { x: right - width, y: top, width, height: (2. * ch).floor() };
        // Icon, text, count, six buttons.
        let start = bar.x + 3.2 * cw;
        let field = tabs::Area { x: start, width: bar.x + width - 19.5 * cw - start, ..bar };
        (bar, field)
    }

    /// Where typing goes, for input methods.
    pub(super) fn find_caret(&self, text: &str) -> Point<usize> {
        let size = self.size_info;
        let (_, field) = self.find_areas();
        let column = ((field.x - size.padding_x()) / size.cell_width()).max(0.) as usize;
        let column = column + design::width(text);
        Point::new(0, Column(column.min(size.columns().saturating_sub(1))))
    }

    pub(super) fn draw_find_bar(&mut self, search: &SearchState, typing: bool) {
        let Some(text) = search.regex().cloned() else { return };
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let (bar, field) = self.find_areas();
        let missing = !text.is_empty() && (search.broken || search.tally.total == 0);
        let hue = if missing { ui.error } else { ui.accent };
        let radius = shape::current().px(shape::Field::MenuRadius, scale).min(bar.height / 2.);
        let mut rects = Vec::new();
        let mut labels = Vec::new();
        design::card(&mut rects, bar, look.menu, mix(look.edge, hue, 0.5), radius, scale);
        let y = (bar.y + (bar.height - ch) / 2.).floor();
        let side = (0.8 * ch).floor();
        let icon_y = bar.y + (bar.height - side) / 2.;
        icons::draw(&mut rects, icons::Icon::Search, (bar.x + cw, icon_y, side), hue, look.menu);

        // The count gives way to the text in a narrow window.
        let note = match () {
            _ if text.is_empty() => String::new(),
            _ if search.broken => "Not valid".into(),
            _ if search.tally.total == 0 => "No matches".into(),
            _ => search.tally.label(),
        };
        let wide = design::width(&note) as f32 * cw;
        let noted = !note.is_empty() && field.width - wide > 10. * cw;
        let room = if noted { field.width - wide - cw } else { field.width };
        let room = (room / cw - 1.).max(1.) as usize;
        let shown = design::fit_end(&text, room);
        if noted {
            let color = design::readable(if missing { ui.error } else { ui.muted }, look.menu, fg, 4.5);
            labels.push((note, field.x + field.width - wide, y, color));
        }
        if typing {
            let caret = tabs::Area {
                x: field.x + design::width(&shown) as f32 * cw,
                y: y + scale,
                width: (2. * scale).max(2.).floor(),
                height: ch - 2. * scale,
            };
            design::fill(&mut rects, caret, hue, scale);
        }
        if text.is_empty() {
            let hint = if search.scope.is_some() { "Find in this block" } else { "Find in output" };
            labels.push((design::fit(hint, room), field.x + 0.5 * cw, y, ui.muted));
        } else {
            labels.push((shown, field.x, y, fg));
        }

        let tools = [
            (FindTool::Case, learn::FIND_CASE.get(), "Match case  Alt+C"),
            (FindTool::Regex, learn::FIND_REGEX.get(), "Regular expression  Alt+R"),
            (FindTool::Block, search.scope.is_some(), "Only in one block  Alt+B"),
            (FindTool::Previous, false, "Previous  Shift+Enter"),
            (FindTool::Next, false, "Next  Enter"),
            (FindTool::Close, false, "Close  Esc"),
        ];
        let mut tip = None;
        for (i, (tool, on, name)) in tools.into_iter().enumerate() {
            let area = tabs::Area {
                x: bar.x + bar.width - (18.5 - 3. * i as f32) * cw,
                y: bar.y + 0.25 * ch,
                width: 2.8 * cw,
                height: bar.height - 0.5 * ch,
            };
            let spot = Spot::Find(tool);
            let over = self.hovered_spot.as_ref() == Some(&spot);
            let back = match (on, over) {
                (true, _) => mix(look.menu, ui.accent, 0.35),
                (false, true) => mix(look.menu, fg, 0.12),
                _ => look.menu,
            };
            if on || over {
                design::fill(&mut rects, area, back, 5. * scale);
            }
            let color = if on || over { fg } else { mix(back, fg, 0.65) };
            let letters = match tool {
                FindTool::Case => Some("Aa"),
                FindTool::Regex => Some(".*"),
                _ => None,
            };
            if let Some(letters) = letters {
                labels.push((letters.into(), area.x + (area.width - 2. * cw) / 2., y, color));
            } else {
                let icon = match tool {
                    FindTool::Block => icons::Icon::Terminal,
                    FindTool::Previous => icons::Icon::Hide,
                    FindTool::Next => icons::Icon::Show,
                    _ => icons::Icon::Close,
                };
                icons::draw(&mut rects, icon, (area.x + (area.width - side) / 2., icon_y, side), color, back);
            }
            if over {
                tip = Some(name);
            }
            self.spots.push((area, spot));
        }
        // The name of the button under the pointer, below the bar.
        if let Some(name) = tip {
            let width = (design::width(name) + 2) as f32 * cw;
            let area = tabs::Area {
                x: bar.x + bar.width - width,
                y: bar.y + bar.height + 4. * scale,
                width,
                height: ch + 8. * scale,
            };
            design::outlined(&mut rects, area, look.menu, look.edge, 6. * scale, scale);
            labels.push((name.into(), area.x + cw, area.y + 4. * scale, fg));
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y, color) in labels {
            self.draw_text_at(&text, x, y, color);
        }
        self.renderer.resize(&size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::term::search::RegexSearch;

    #[test]
    fn plain_text_is_not_an_expression() {
        assert_eq!(pattern("a.b", false, false), "(?i:a\\.b)");
        assert_eq!(pattern("a.b", true, true), "(?-i:a.b)");
        // Whatever is typed can be searched for.
        for text in ["(", "[x", "C:\\dir", "a{2", "é«»", "#-&~ /<>"] {
            assert!(RegexSearch::new(&pattern(text, false, false)).is_ok(), "{text}");
        }
        assert!(RegexSearch::new(&pattern("(", false, true)).is_err());
    }

    #[test]
    fn counts_are_told_in_words() {
        assert_eq!(Tally { at: Some(2), total: 17, more: false }.label(), "3 of 17");
        assert_eq!(Tally { at: None, total: 500, more: true }.label(), "500+");
    }
}
