//! Geometry of the suggestion menu and the command palette. Drawing and clicks
//! share it.

use crate::display::SizeInfo;
use crate::display::shape::{self, Field};
use crate::display::tabs::Area;

/// Entries of the palette shown at once.
const PALETTE_ROWS: usize = 9;

#[derive(Debug, Clone, PartialEq)]
pub struct Popup {
    pub card: Area,
    /// One area per entry on screen.
    pub rows: Vec<Area>,
    /// Titles of sections, with the entry each one stands above.
    pub heads: Vec<(Area, usize)>,
    /// A strip under the entries, about the selected one.
    pub footer: Option<Area>,
    /// Where the palette's search text goes.
    pub search: Option<Area>,
    /// Track of the scrollbar, when not every entry fits.
    pub track: Option<Area>,
    /// Index of the first entry on screen.
    pub start: usize,
}

/// Most entries the menu shows at once.
pub fn most_rows() -> usize {
    shape::current().get(Field::MenuRows) as usize
}

impl Popup {
    /// A menu of `total` entries which ends at `bottom`, with `selected` in view.
    /// `heads` lists the entries which begin a section.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        size: &SizeInfo,
        scale: f32,
        left: f32,
        bottom: f32,
        width: f32,
        total: usize,
        selected: usize,
        heads: &[usize],
    ) -> Self {
        let ch = size.cell_height();
        let row = (1.6 * ch).floor();
        // Where only a few entries fit, they matter more than titles.
        let tight = bottom - size.padding_y() < 5. * row;
        let heads = if tight { &[] } else { heads };
        let head = if heads.is_empty() { 0. } else { (1.35 * ch).floor() };
        let pad = (6. * scale).floor();
        // Short windows show fewer entries instead of running off the top.
        // The strip is dropped before entries are.
        let most = most_rows();
        let strip = (1.4 * ch).floor();
        let above = bottom - size.padding_y() - 2. * pad;
        let footed = above >= 5. * row + head + strip;
        let strip = if footed { strip } else { 0. };
        let mut shown = total.min(most).min((((above - strip - head) / row).max(1.)) as usize).max(1);
        // Titles need room of their own.
        let (start, titles) = loop {
            let start = crate::display::popup_start(selected, total, shown);
            let titles: Vec<usize> = (start..(start + shown).min(total))
                .filter(|i| !heads.is_empty() && (*i == start || heads.contains(i)))
                .collect();
            let tall = shown as f32 * row + titles.len() as f32 * head;
            if shown == 1 || tall <= above - strip {
                break (start, titles);
            }
            shown -= 1;
        };
        let shown = shown.min(total);
        let right = size.width() - size.cell_width();
        let width = width.min(right - size.sidebar());
        let x = left.min(right - width).max(size.sidebar());
        let height = row * shown as f32 + head * titles.len() as f32 + 2. * pad + strip;
        let card = Area { x, y: bottom - height, width, height };
        let mut menu = Self {
            card,
            rows: Vec::new(),
            heads: Vec::new(),
            footer: footed.then_some(Area {
                x: x + pad,
                y: card.y + height - strip - pad / 2.,
                width: width - 2. * pad,
                height: strip,
            }),
            search: None,
            track: None,
            start,
        };
        menu.place(card.y + pad, pad, (row, head), shown, total, &titles, scale);
        menu
    }

    /// The palette: a search line over a list, near the top of the window.
    pub fn palette(size: &SizeInfo, scale: f32, total: usize, selected: usize) -> Self {
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let row = (1.8 * ch).floor();
        let pad = (8. * scale).floor();
        let line = (2.6 * ch).floor();
        let strip = (1.6 * ch).floor();
        let view = size.width() - size.sidebar();
        let width = (76. * cw).min(view - 4. * cw).max(20. * cw).floor();
        let top = (size.height() * 0.14).max(2.2 * ch).floor();
        let room = ((size.height() - top - line - strip - 2. * pad - ch) / row).max(1.) as usize;
        // As tall as its entries need; the search line stays where it is.
        let slots = total.clamp(1, PALETTE_ROWS).min(room);
        let shown = total.min(slots);
        let start = crate::display::popup_start(selected, total, shown.max(1));
        let x = (size.sidebar() + (view - width) / 2.).floor();
        let height = line + slots as f32 * row + 2. * pad + strip;
        let card = Area { x, y: top, width, height };
        let mut menu = Self {
            card,
            rows: Vec::new(),
            heads: Vec::new(),
            footer: Some(Area { x: x + pad, y: top + height - strip, width: width - 2. * pad, height: strip }),
            search: Some(Area { x, y: top, width, height: line }),
            track: None,
            start,
        };
        menu.place(top + line + pad, pad, (row, 0.), shown, total, &[], scale);
        menu
    }

    /// Lay the entries out from `y` down, their titles in between.
    #[allow(clippy::too_many_arguments)]
    fn place(
        &mut self,
        y: f32,
        pad: f32,
        (row, head): (f32, f32),
        shown: usize,
        total: usize,
        titles: &[usize],
        scale: f32,
    ) {
        let tall = shown as f32 * row + titles.len() as f32 * head;
        let Area { x, width, .. } = self.card;
        self.track = (total > shown).then_some(Area {
            x: x + width - 9. * scale,
            y,
            width: 4. * scale,
            height: tall,
        });
        let inner = width - 2. * pad - if self.track.is_some() { 8. * scale } else { 0. };
        let mut at = y;
        for i in self.start..self.start + shown {
            if titles.contains(&i) {
                self.heads.push((Area { x: x + pad, y: at, width: inner, height: head }, i));
                at += head;
            }
            self.rows.push(Area { x: x + pad, y: at, width: inner, height: row });
            at += row;
        }
    }

    /// The entry at a window position.
    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        self.rows.iter().position(|row| row.contains(x, y)).map(|i| self.start + i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolls_to_the_selection_and_takes_clicks() {
        let size = SizeInfo::new(1000., 600., 10., 20., 0., 0., false);
        let menu = Popup::new(&size, 1., 100., 500., 400., 12, 9, &[]);
        let most = most_rows();
        assert_eq!((menu.rows.len(), menu.start), (most, 12 - most));
        assert!(menu.track.is_some());
        let second = menu.rows[1];
        assert_eq!(menu.hit(second.x + 1., second.y + 1.), Some(13 - most));
        assert_eq!(menu.hit(second.x + 1., 520.), None);

        // Three entries fit without a scrollbar; a low bottom shows fewer.
        assert!(Popup::new(&size, 1., 100., 500., 400., 3, 0, &[]).track.is_none());
        let short = Popup::new(&size, 1., 100., 90., 400., 12, 9, &[]);
        assert_eq!((short.rows.len(), short.start), (2, 8));
    }

    #[test]
    fn titles_push_entries_down_and_stay_inside() {
        let size = SizeInfo::new(1000., 600., 10., 20., 0., 0., false);
        let menu = Popup::new(&size, 1., 100., 500., 400., 20, 0, &[0, 2]);
        assert_eq!(menu.heads.iter().map(|h| h.1).collect::<Vec<_>>(), [0, 2]);
        assert!(menu.heads[1].0.y >= menu.rows[1].y + menu.rows[1].height);
        for bottom in [90., 140., 200., 500.] {
            for selected in [0, 1, 2, 10, 19] {
                let menu = Popup::new(&size, 1., 100., bottom, 400., 20, selected, &[0, 2, 11]);
                let last = menu.rows.last().unwrap();
                assert!(last.y + last.height <= menu.card.y + menu.card.height);
                assert!((menu.start..menu.start + menu.rows.len()).contains(&selected));
                // The first entry says which section it is in.
                assert!(menu.heads.first().is_none_or(|head| head.1 == menu.start));
            }
        }
    }

    #[test]
    fn the_palette_fits_small_windows() {
        for (width, height) in [(1200., 760.), (300., 200.)] {
            let size = SizeInfo::new(width, height, 10., 20., 0., 0., false);
            let menu = Popup::palette(&size, 1., 60, 30);
            assert!(menu.card.x >= 0. && menu.card.x + menu.card.width <= width);
            assert!((menu.start..menu.start + menu.rows.len()).contains(&30));
        }
    }
}
