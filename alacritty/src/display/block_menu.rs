//! What can be done with one block: a list opened from its button, with a right
//! click, or with Enter once it is selected.

use super::design::Surfaces;
use super::*;
use alacritty_terminal::term::blocks::BlockSpan;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockAction {
    CopyAll,
    CopyCommand,
    CopyOutput,
    Reuse,
    Find,
    Filter,
    Fold,
    Bookmark,
}

#[derive(Debug, Clone)]
pub struct BlockMenu {
    pub id: u64,
    pub selected: usize,
    entries: Vec<(BlockAction, &'static str)>,
    /// Where it was asked for.
    at: (f32, f32),
}

impl BlockMenu {
    /// What is offered, in order.
    #[cfg(all(feature = "screen-reader", not(any(target_os = "macos", windows))))]
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.1)
    }

    pub fn new(span: &BlockSpan, at: (f32, f32)) -> Self {
        let output = span.folded.is_some() || span.end - span.start >= span.header_rows as i32;
        let several = span.folded.is_some() || (span.exit.is_some() && span.end - span.start > 1);
        let mut entries = vec![
            (BlockAction::CopyAll, "Copy command and output"),
            (BlockAction::CopyCommand, "Copy command"),
        ];
        if output {
            entries.push((BlockAction::CopyOutput, "Copy output"));
        }
        entries.push((BlockAction::Reuse, "Use command again"));
        if output {
            entries.push((BlockAction::Find, "Find in this block"));
        }
        if several {
            entries.push((BlockAction::Filter, "Show only lines with…"));
            let fold = if span.folded.is_some() { "Show all output" } else { "Hide output" };
            entries.push((BlockAction::Fold, fold));
        }
        let mark = if span.bookmarked { "Remove bookmark" } else { "Bookmark" };
        entries.push((BlockAction::Bookmark, mark));
        Self { id: span.id, selected: 0, entries, at }
    }

    pub fn step(&mut self, forward: bool) {
        let count = self.entries.len();
        self.selected = (self.selected + if forward { 1 } else { count - 1 }) % count;
    }

    pub fn action(&self, index: usize) -> Option<BlockAction> {
        self.entries.get(index).map(|entry| entry.0)
    }

    /// The card and its rows, kept inside the window.
    fn areas(&self, size: &SizeInfo) -> (tabs::Area, Vec<tabs::Area>) {
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let row = (1.7 * ch).floor();
        let pad = (0.35 * ch).floor();
        let widest = self.entries.iter().map(|entry| design::width(entry.1)).max().unwrap_or(0);
        let width = ((widest + 6) as f32 * cw).min(size.width() - 2. * cw);
        let height = self.entries.len() as f32 * row + 2. * pad;
        let x = self.at.0.min(size.width() - width - cw).max(size.sidebar());
        let y = self.at.1.min(size.height() - height - 0.5 * ch).max(size.top());
        let card = tabs::Area { x: x.floor(), y: y.floor(), width, height };
        let rows = (0..self.entries.len())
            .map(|i| tabs::Area {
                x: card.x + pad,
                y: card.y + pad + i as f32 * row,
                width: width - 2. * pad,
                height: row,
            })
            .collect();
        (card, rows)
    }

    /// The entry at a window position.
    pub fn hit(&self, size: &SizeInfo, x: f32, y: f32) -> Option<usize> {
        self.areas(size).1.iter().position(|row| row.contains(x, y))
    }
}

impl Display {
    pub fn open_block_menu(&mut self, span: &BlockSpan, at: Option<(f32, f32)>) {
        let size = self.size_info;
        // Without a place of its own it hangs from the block's first row.
        let at = at.unwrap_or_else(|| {
            let line = span.header.as_ref().map_or(span.start, |header| header.line).max(0);
            let x = size.padding_x() + 4. * size.cell_width();
            (x, size.padding_y() + (line as f32 + 1.2) * size.cell_height())
        });
        self.selected_block = Some(span.id);
        self.block_menu = Some(BlockMenu::new(span, at));
        self.anim.start(anim::Motion::Menu);
        self.pending_update.dirty = true;
    }

    pub(super) fn draw_block_menu(&mut self) {
        let Some(menu) = self.block_menu.clone() else { return };
        let size = self.size_info;
        let metrics = self.glyph_cache.font_metrics();
        let scale = self.window.scale_factor as f32;
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let bg = self.colors[NamedColor::Background];
        let fg = self.colors[NamedColor::Foreground];
        let ui = self.ui();
        let look = Surfaces::new(bg, fg, ui.accent);
        let (card, rows) = menu.areas(&size);
        let radius = shape::current().px(shape::Field::MenuRadius, scale);
        let mut rects = Vec::new();
        let mut labels = Vec::new();
        design::card(&mut rects, card, look.menu, look.edge, radius, scale);
        for (i, ((action, label), row)) in menu.entries.iter().zip(rows).enumerate() {
            let picked = i == menu.selected;
            let back = if picked { look.picked } else { look.menu };
            if picked {
                design::fill(&mut rects, row, back, radius * 0.6);
            }
            let icon = match action {
                BlockAction::CopyAll | BlockAction::CopyCommand | BlockAction::CopyOutput => {
                    icons::Icon::Copy
                },
                BlockAction::Reuse => icons::Icon::Rerun,
                BlockAction::Find | BlockAction::Filter => icons::Icon::Search,
                BlockAction::Fold if label.starts_with("Show") => icons::Icon::Show,
                BlockAction::Fold => icons::Icon::Hide,
                BlockAction::Bookmark => icons::Icon::Bookmark,
            };
            let side = (0.8 * ch).floor();
            let at = (row.x + 0.8 * cw, row.y + (row.height - side) / 2., side);
            let tint = if picked { ui.accent } else { mix(back, fg, 0.6) };
            icons::draw(&mut rects, icon, at, tint, back);
            let room = ((row.width - 4. * cw) / cw).max(1.) as usize;
            let y = row.y + (row.height - ch) / 2.;
            labels.push((design::fit(label, room), row.x + 3.2 * cw, y));
        }
        self.renderer.draw_rects(&size, &metrics, rects);
        for (text, x, y) in labels {
            self.draw_text_at(&text, x, y, fg);
        }
        self.renderer.resize(&size);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(end: i32, folded: Option<usize>) -> BlockSpan {
        BlockSpan {
            id: 7,
            gap: 0,
            header: None,
            start: 0,
            header_rows: 1,
            end,
            exit: Some(0),
            header_len: 2,
            bookmarked: false,
            command: String::new(),
            folded,
        }
    }

    #[test]
    fn offers_only_what_a_block_can_do() {
        let has = |menu: &BlockMenu, action| menu.entries.iter().any(|entry| entry.0 == action);
        let silent = BlockMenu::new(&span(0, None), (0., 0.));
        assert!(!has(&silent, BlockAction::CopyOutput) && !has(&silent, BlockAction::Filter));
        let long = BlockMenu::new(&span(9, None), (0., 0.));
        assert!(has(&long, BlockAction::CopyOutput) && has(&long, BlockAction::Filter));
        let folded = BlockMenu::new(&span(1, Some(8)), (0., 0.));
        assert!(folded.entries.contains(&(BlockAction::Fold, "Show all output")));
    }

    #[test]
    fn stays_inside_the_window_and_wraps_around() {
        let size = SizeInfo::new(600., 400., 10., 20., 0., 0., false);
        let mut menu = BlockMenu::new(&span(9, None), (595., 395.));
        let (card, rows) = menu.areas(&size);
        assert!(card.x + card.width <= 600. && card.y + card.height <= 400.);
        assert_eq!(menu.hit(&size, rows[2].x + 1., rows[2].y + 1.), Some(2));
        menu.step(false);
        assert_eq!(menu.action(menu.selected), Some(BlockAction::Bookmark));
        menu.step(true);
        assert_eq!(menu.selected, 0);
    }
}
