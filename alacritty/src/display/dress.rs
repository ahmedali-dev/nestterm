//! Changes to the cells of a frame just before they are drawn: right-to-left
//! text and hidden secrets. The terminal's own text stays as it is.

use std::collections::HashMap;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Side};
use alacritty_terminal::term::{self, Term};
use alacritty_terminal::term::cell::Flags;

use crate::display::bidi;
use crate::display::content::RenderableCell;
use crate::display::secrets;

/// Rows on screen which hold right-to-left text.
pub type Rows = HashMap<usize, bidi::Line>;

/// Move the cells of right-to-left text to where they are read.
pub fn turn(cells: &mut [RenderableCell], columns: usize) -> Rows {
    let mut rows = Rows::new();
    let mut start = 0;
    while start < cells.len() {
        let line = cells[start].point.line;
        let count = cells[start..].iter().take_while(|cell| cell.point.line == line).count();
        let row = &mut cells[start..start + count];
        start += count;
        if !row.iter().any(|cell| bidi::is_rtl(cell.character)) {
            continue;
        }
        // Blank cells are not in the list.
        let mut chars = vec![' '; columns];
        for cell in row.iter() {
            if let Some(c) = chars.get_mut(cell.point.column.0) {
                *c = cell.character;
            }
        }
        let Some(laid) = bidi::lay(&chars) else { continue };
        for cell in row.iter_mut() {
            if let Some(&to) = laid.to.get(cell.point.column.0) {
                cell.point.column = Column(to);
                cell.character = laid.glyphs[to];
            }
        }
        row.sort_by_key(|cell| cell.point.column);
        rows.insert(line, laid);
    }
    rows
}

/// The character under a place on screen, and the side of it in reading order.
pub fn under(rows: &Rows, line: usize, column: Column, side: Side) -> (Column, Side) {
    let Some(row) = rows.get(&line) else { return (column, side) };
    let Some(&from) = row.from.get(column.0) else { return (column, side) };
    (Column(from), if row.turns(column.0) { side.opposite() } else { side })
}

/// Cover what looks secret.
pub fn hide<T>(terminal: &Term<T>, cells: &mut [RenderableCell], display_offset: usize) {
    let grid = terminal.grid();
    let columns = terminal.columns();
    let top = -(display_offset as i32);
    let last = top + terminal.screen_lines() as i32 - 1;
    let wraps = |line: i32| grid[Line(line)][Column(columns - 1)].flags.contains(Flags::WRAPLINE);

    // A secret may begin above the screen and go on over several rows.
    let mut line = top;
    while line > grid.topmost_line().0 && top - line < 50 && wraps(line - 1) {
        line -= 1;
    }
    let mut covered = std::collections::HashSet::new();
    let mut in_key = false;
    while line <= last {
        let first = line;
        let mut text = String::new();
        loop {
            text.extend((0..columns).map(|column| grid[Line(line)][Column(column)].c));
            line += 1;
            if line > last || !wraps(line - 1) {
                break;
            }
        }
        for range in secrets::find_in(&text, &mut in_key) {
            for at in range {
                covered.insert((first + (at / columns) as i32, at % columns));
            }
        }
    }
    if covered.is_empty() {
        return;
    }
    for cell in cells {
        let point = term::viewport_to_point(display_offset, cell.point);
        if covered.contains(&(point.line.0, point.column.0)) {
            cell.character = '•';
            cell.extra = None;
        }
    }
}
