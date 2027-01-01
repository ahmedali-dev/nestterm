//! NestTerm command blocks, read from tags on grid rows.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};

use vte::ansi::{ClearMode, Handler};

use crate::event::EventListener;

use crate::grid::{BlockTag, Dimensions, Grid, Row, Scroll};
use crate::index::{Column, Line};
use crate::term::cell::{Cell, Flags};
use crate::term::{Term, TermMode};

/// Unique across every terminal, so a selection never moves to another block.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Keep the newest block at the bottom, next to the command input.
static BOTTOM: AtomicBool = AtomicBool::new(false);

/// Stack output upwards from the bottom instead of down from the top.
pub fn set_bottom_anchor(on: bool) {
    BOTTOM.store(on, Ordering::Relaxed);
}

/// Empty rows left above each new block.
static GAP: AtomicU8 = AtomicU8::new(1);

/// Change the space between blocks, for the prompts shown from now on.
pub fn set_block_gap(rows: u8) {
    GAP.store(rows.min(MAX_GAP), Ordering::Relaxed);
}

pub(crate) fn block_gap() -> u8 {
    GAP.load(Ordering::Relaxed)
}

/// Most empty rows between two blocks.
pub const MAX_GAP: u8 = 14;

/// The branch of the repository holding `dir`, or a short hash when detached.
pub fn git_branch(dir: &str) -> Option<String> {
    if is_remote(dir) {
        return None;
    }
    std::path::Path::new(dir).ancestors().find_map(|dir| {
        let mut git = dir.join(".git");
        // Worktrees and submodules have a file here which names the real folder.
        if git.is_file() {
            let link = std::fs::read_to_string(&git).ok()?;
            git = dir.join(link.trim().strip_prefix("gitdir:")?.trim());
        }
        let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
        let head = head.trim();
        Some(match head.strip_prefix("ref: refs/heads/") {
            Some(branch) => branch.to_owned(),
            None => head.chars().take(7).collect(),
        })
    })
}

/// Whether a folder is on another computer: `host:/folder`. A single letter in
/// front of the colon is a drive.
pub fn is_remote(folder: &str) -> bool {
    folder.split_once(":/").is_some_and(|(host, _)| host.len() > 1 && !host.contains('/'))
}

/// The folder in a shell's report, which starts after `file://`. An `@` in front
/// of the host says that it is another computer.
pub fn mark_folder(url: &str) -> String {
    let path = &url[url.find('/').unwrap_or(url.len())..];
    match url.strip_prefix('@') {
        Some(rest) => format!("{}:{path}", rest.split('/').next().unwrap_or_default()),
        None => path.into(),
    }
}

/// A non-empty block that is at least partly visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockHeader {
    /// Viewport row kept free for the header.
    pub line: i32,
    pub cwd: Option<std::sync::Arc<str>>,
    pub millis: Option<u64>,
    pub branch: Option<std::sync::Arc<str>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockSpan {
    /// Empty rows left above it when it started.
    pub gap: u8,
    pub id: u64,
    pub header: Option<BlockHeader>,
    /// Viewport row of the prompt; negative when scrolled above the top.
    pub start: i32,
    /// Rows taken by the prompt and command.
    pub header_rows: usize,
    /// Viewport row of the last non-empty line, inclusive.
    pub end: i32,
    /// Exit status; `None` while the command runs.
    pub exit: Option<i32>,
    /// Columns used on the command line.
    pub header_len: usize,
    pub bookmarked: bool,
    /// The command, for blocks whose first row has scrolled off the top.
    pub command: String,
    /// Rows of output put away.
    pub folded: Option<usize>,
}

/// Output taken out of the grid while its block is collapsed.
#[derive(Debug, Clone)]
pub(crate) struct Folded {
    rows: Vec<Row<Cell>>,
    /// Rows in the grid which stand in for them.
    shown: usize,
    /// The block's whole text, and that of its output, for copying.
    text: String,
    output: String,
}

impl<T> Term<T> {
    /// Move the screen down so that the cursor is on the last line. Does nothing
    /// while there is anything below the cursor.
    pub(crate) fn anchor_bottom(&mut self) {
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let cursor = self.grid.cursor.point.line;
        let lines = self.screen_lines() as i32;
        let below = lines - 1 - cursor.0;
        if below <= 0 || (cursor.0 + 1..lines).any(|l| !self.grid[Line(l)].is_clear()) {
            return;
        }
        self.grid.scroll_down(&(Line(0)..Line(lines)), below as usize);
        self.grid.cursor.point.line += below;
        self.selection = None;
        self.mark_fully_damaged();
    }

    /// Bring back all collapsed output. Its rows only fit the width they were
    /// taken out at, so this comes before the columns change.
    pub(crate) fn unfold_all(&mut self) {
        let screen = self.screen_lines();
        let folded = std::mem::take(&mut self.folded);
        // Full-screen programs draw on a grid of their own.
        let grid = if self.mode().contains(TermMode::ALT_SCREEN) {
            &mut self.inactive_grid
        } else {
            &mut self.grid
        };
        for (id, folded) in folded {
            let first = -(grid.history_size() as i32);
            let tagged = |line: &i32| grid[Line(*line)].block.as_ref().is_some_and(|t| t.id == id);
            let Some(start) = (first..screen as i32).find(tagged) else { continue };
            let output = (start + 1..screen as i32).find(|&line| grid[Line(line)].output);
            if let Some(line) = output {
                replace_rows(grid, screen, (line - first) as usize, folded.shown, folded.rows);
            }
        }
        self.selection = None;
    }

    /// After a resize, put shell blocks back at the bottom.
    pub(crate) fn anchor_blocks(&mut self) {
        let history = self.history_size() as i32;
        if BOTTOM.load(Ordering::Relaxed)
            && (-history..self.screen_lines() as i32).any(|l| self.grid[Line(l)].block.is_some())
        {
            self.anchor_bottom();
        }
    }
}

/// Exchange `count` rows, counted from the oldest, for others. The cursor stays
/// on its line of the screen and everything above it moves.
fn replace_rows(
    grid: &mut Grid<Cell>,
    screen: usize,
    at: usize,
    count: usize,
    new: Vec<Row<Cell>>,
) {
    let columns = grid.columns();
    let limit = grid.scroll_limit();
    let cursor_line = grid.cursor.point.line.0.max(0) as usize;
    let cursor_row = grid.history_size() + cursor_line;
    let offset = grid.display_offset();
    let added = new.len();

    let mut rows = grid.take_rows();
    rows.reverse();
    rows.splice(at..at + count, new);
    let mut cursor_row = cursor_row + added - count;
    // Too little left above the cursor: the screen starts with empty rows.
    if cursor_row < cursor_line {
        let missing = cursor_line - cursor_row;
        rows.splice(0..0, (0..missing).map(|_| Row::new(columns)));
        cursor_row = cursor_line;
    }
    let mut history = cursor_row - cursor_line;
    rows.resize_with(history + screen, || Row::new(columns));
    if history > limit {
        rows.drain(..history - limit);
        history = limit;
    }
    rows.reverse();
    grid.set_rows(rows);
    grid.scroll_display(Scroll::Bottom);
    grid.scroll_display(Scroll::Delta(offset.min(history) as i32));
}

impl<T: EventListener> Term<T> {
    /// Collapse the output of a finished block to one row, or bring it back.
    /// Returns whether anything changed.
    pub fn toggle_block_fold(&mut self, id: u64) -> bool {
        self.unfold(id) || self.put_away(id, |_, count| Some((format!("⋯ {count} lines hidden"), Vec::new())))
    }

    /// Show only the output lines which contain `text`, in any case. All of the
    /// output comes back with [`Self::toggle_block_fold`]. Returns how many lines
    /// match; `None` when the block cannot be filtered.
    pub fn filter_block(&mut self, id: u64, text: &str) -> Option<usize> {
        self.unfold(id);
        let wanted = text.to_lowercase();
        let mut found = 0;
        let done = self.put_away(id, |rows, _| {
            let last = rows.first()?.len().checked_sub(1)?;
            // A long line takes several rows, which stay together.
            let wraps = |row: &Row<Cell>| row[Column(last)].flags.contains(Flags::WRAPLINE);
            let mut kept = Vec::new();
            let mut lines = 0;
            for line in rows.split_inclusive(|row| !wraps(row)) {
                lines += 1;
                let chars = line.iter().flat_map(|row| (0..=last).map(|col| &row[Column(col)]));
                let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
                let text: String =
                    chars.filter(|cell| !cell.flags.intersects(spacer)).map(|cell| cell.c).collect();
                if text.to_lowercase().contains(&wanted) {
                    found += 1;
                    kept.extend_from_slice(line);
                }
            }
            Some((format!("⋯ {found} of {lines} lines with “{text}”"), kept))
        });
        done.then_some(found)
    }

    /// Bring back output which was put away.
    fn unfold(&mut self, id: u64) -> bool {
        if self.mode().contains(TermMode::ALT_SCREEN) || !self.folded.contains_key(&id) {
            return false;
        }
        let Some((start, Some(next))) = self.block_rows(id) else { return false };
        let Some(output) = self.output_line(start, next) else { return false };
        let Some(folded) = self.folded.remove(&id) else { return false };
        let at = (output.0 + self.history_size() as i32) as usize;
        let screen = self.screen_lines();
        replace_rows(&mut self.grid, screen, at, folded.shown, folded.rows);
        self.selection = None;
        self.mark_fully_damaged();
        true
    }

    /// Replace the output of a finished block by a note and the rows which `keep`
    /// picks from it.
    fn put_away(
        &mut self,
        id: u64,
        keep: impl FnOnce(&[Row<Cell>], usize) -> Option<(String, Vec<Row<Cell>>)>,
    ) -> bool {
        if self.mode().contains(TermMode::ALT_SCREEN) || self.folded.contains_key(&id) {
            return false;
        }
        let Some((start, Some(next))) = self.block_rows(id) else { return false };
        let Some(first_output) = self.output_line(start, next) else { return false };
        let Some(end) = self.block_end(first_output, next) else { return false };
        let screen = self.screen_lines();
        let at = (first_output.0 + self.history_size() as i32) as usize;
        let count = (end.0 - first_output.0 + 1).max(0) as usize;
        if count < 2 {
            return false;
        }
        let text = self.block_text(id).unwrap_or_default();
        let columns = self.columns();
        let output = self.bounds_to_string(
            crate::index::Point::new(first_output, Column(0)),
            crate::index::Point::new(end, Column(columns - 1)),
        );
        let rows: Vec<Row<Cell>> =
            (0..count as i32).map(|i| self.grid[first_output + i].clone()).collect();
        let Some((words, kept)) = keep(&rows, count) else { return false };
        let mut note = Row::new(columns);
        note.output = true;
        for (i, c) in words.chars().enumerate().take(columns) {
            let cell: &mut Cell = &mut note[Column(i)];
            cell.c = c;
            cell.flags.insert(Flags::DIM);
        }
        let stand_in: Vec<_> = std::iter::once(note).chain(kept).collect();
        let shown = stand_in.len();
        replace_rows(&mut self.grid, screen, at, count, stand_in);
        // Forget blocks which have left the history.
        let first = -(self.history_size() as i32);
        let grid = &self.grid;
        self.folded.retain(|id, _| {
            (first..screen as i32)
                .any(|line| grid[Line(line)].block.as_ref().is_some_and(|tag| tag.id == *id))
        });
        self.folded.insert(id, Folded { rows, shown, text, output });
        self.selection = None;
        self.mark_fully_damaged();
        true
    }

    /// First and last line of a block.
    pub fn block_lines(&self, id: u64) -> Option<(Line, Line)> {
        let (start, next) = self.block_rows(id)?;
        let end = self.block_end(start, next.unwrap_or(Line(self.screen_lines() as i32)))?;
        Some((start, end))
    }

    /// Finished blocks, oldest first, with their exit status.
    fn finished_blocks(&self) -> Vec<(u64, Option<i32>)> {
        let first = -(self.history_size() as i32);
        let tags: Vec<_> = (first..self.screen_lines() as i32)
            .filter_map(|line| self.grid[Line(line)].block.as_ref())
            .collect();
        tags.windows(2).map(|pair| (pair[0].id, pair[1].prev_exit)).collect()
    }

    /// Ids of the last finished blocks, oldest first.
    pub fn last_blocks(&self, most: usize) -> Vec<u64> {
        let blocks = self.finished_blocks();
        blocks[blocks.len().saturating_sub(most)..].iter().map(|block| block.0).collect()
    }

    /// The block before or after `id`; the newest one when there is none yet.
    pub fn neighbour_block(&self, id: Option<u64>, older: bool) -> Option<u64> {
        let blocks = self.finished_blocks();
        let at = id.and_then(|id| blocks.iter().position(|block| block.0 == id));
        let at = match (at, older) {
            (Some(at), true) => at.saturating_sub(1),
            (Some(at), false) => at + 1,
            (None, _) => blocks.len().checked_sub(1)?,
        };
        blocks.get(at).map(|block| block.0)
    }

    /// The newest block which failed, older than `than` if that is given. A
    /// command stopped with Ctrl+C has not failed.
    pub fn failed_block(&self, than: Option<u64>) -> Option<u64> {
        let blocks = self.finished_blocks();
        let end = than.and_then(|id| blocks.iter().position(|block| block.0 == id));
        let failed = |exit: Option<i32>| exit.is_some_and(|code| code != 0 && code != 130);
        blocks[..end.unwrap_or(blocks.len())]
            .iter()
            .rev()
            .find(|block| failed(block.1))
            .map(|block| block.0)
    }

    /// Scroll just enough to bring all of a block into view, or its start.
    pub fn show_block(&mut self, id: u64) {
        let Some((start, end)) = self.block_lines(id) else { return };
        let offset = self.grid.display_offset() as i32;
        let screen = self.screen_lines() as i32;
        let (top, bottom) = (start.0 + offset, end.0 + offset);
        let delta = if top < 0 || bottom - top >= screen {
            -top
        } else if bottom >= screen {
            screen - 1 - bottom
        } else {
            return;
        };
        self.scroll_display(Scroll::Delta(delta));
    }

    /// Output of a block, without its command.
    pub fn block_output(&self, id: u64) -> Option<String> {
        if let Some(folded) = self.folded.get(&id) {
            return Some(folded.output.clone());
        }
        let (start, next) = self.block_rows(id)?;
        let next = next.unwrap_or(Line(self.screen_lines() as i32));
        let output = self.output_line(start, next)?;
        let end = self.block_end(output, next)?;
        Some(self.bounds_to_string(
            crate::index::Point::new(output, Column(0)),
            crate::index::Point::new(end, Column(self.columns() - 1)),
        ))
    }

    /// First line of the block with this id, and that of the block after it.
    fn block_rows(&self, id: u64) -> Option<(Line, Option<Line>)> {
        let first = -(self.history_size() as i32);
        let screen = self.screen_lines() as i32;
        let tag = |line: i32| self.grid[Line(line)].block.as_ref();
        let start = (first..screen).find(|&line| tag(line).is_some_and(|tag| tag.id == id))?;
        let next = (start + 1..screen).find(|&line| tag(line).is_some());
        Some((Line(start), next.map(Line)))
    }

    /// The command of a block, without its output.
    pub fn block_command(&self, id: u64) -> Option<String> {
        let (start, next) = self.block_rows(id)?;
        let next = next.unwrap_or(Line(self.screen_lines() as i32));
        let first = start + i32::from(self.grid[start].block.as_ref()?.header);
        let last = match self.output_line(start, next) {
            Some(output) => output - 1i32,
            None => self.block_end(start, next)?,
        };
        (first <= last).then(|| {
            let end = crate::index::Point::new(last, Column(self.columns() - 1));
            let text = self.bounds_to_string(crate::index::Point::new(first, Column(0)), end);
            text.trim_end().to_string()
        })
    }

    /// Scroll so that a block starts at the top of the screen.
    pub fn scroll_to_block(&mut self, id: u64) {
        if let Some((start, _)) = self.block_rows(id) {
            let offset = self.grid.display_offset() as i32;
            self.scroll_display(Scroll::Delta(-start.0 - offset));
        }
    }

    pub fn toggle_block_bookmark(&mut self, id: u64) {
        if let Some((start, _)) = self.block_rows(id) {
            if let Some(tag) = &mut self.grid[start].block {
                tag.bookmarked = !tag.bookmarked;
            }
        }
    }

    /// Start a block at the cursor. Call when the shell is about to draw a prompt.
    ///
    /// Output without a trailing newline is ended first, and one empty row is
    /// kept above the block so borders have room.
    pub fn start_block(&mut self, prev_exit: Option<i32>) {
        self.tag_block(prev_exit, false);
    }

    /// Like [`Self::start_block`], keeping the tagged row empty for a header.
    pub fn start_block_with_header(&mut self, prev_exit: Option<i32>) {
        self.tag_block(prev_exit, true);
    }

    /// A command is about to be sent: give the waiting block its space and
    /// header row. Does nothing without a waiting block.
    ///
    /// Returns whether the shell's line already holds text, typed while the
    /// command before it was still running.
    pub fn open_block(&mut self) -> bool {
        let Some(start) = self.waiting_block() else { return false };
        let line = self.grid.cursor.point.line;
        if (start.0..=line.0).any(|line| !self.grid[Line(line)].is_clear()) {
            self.make_room(start);
            return true;
        }
        let Some(mut tag) = self.grid[start].block.take() else { return false };
        tag.pending = false;
        tag.gap = self.space_above(block_gap());
        let line = self.grid.cursor.point.line;
        self.grid[line].block = Some(tag);
        self.linefeed();
        self.mark_fully_damaged();
        false
    }

    /// First row of the block at the cursor, if it still waits for its command.
    fn waiting_block(&self) -> Option<Line> {
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let first = -(self.history_size() as i32);
        (first..=self.grid.cursor.point.line.0)
            .rev()
            .map(Line)
            .find(|line| self.grid[*line].block.is_some())
            .filter(|line| self.grid[*line].block.as_ref().is_some_and(|tag| tag.pending))
    }

    /// Give a waiting block which already has text its space and header row, by
    /// moving everything above it up. The text and the cursor stay in place.
    fn make_room(&mut self, start: Line) {
        let Some(mut tag) = self.grid[start].block.take() else { return };
        tag.pending = false;
        // Rows already empty above count towards the gap.
        let empty = self.empty_above(start, block_gap());
        let gap = i32::from(block_gap().saturating_sub(empty));
        let rows = (gap + 1).min(start.0);
        if rows > 0 {
            self.grid.scroll_up(&(Line(0)..start), rows as usize);
            tag.gap = empty + (rows - 1) as u8;
            self.grid[start - 1i32].block = Some(tag);
        } else {
            // At the very top there is no row for a header.
            tag.header = false;
            self.grid[start].block = Some(tag);
        }
        self.selection = None;
        self.mark_fully_damaged();
    }

    /// Leave `gap` empty rows between the output and the cursor's row. Returns
    /// the number to record for the block.
    fn space_above(&mut self, gap: u8) -> u8 {
        let line = self.grid.cursor.point.line;
        if line.0 == 0 && self.history_size() == 0 {
            return 0;
        }
        // Rows already empty above count towards the gap.
        let empty = self.empty_above(line, gap);
        for _ in empty..gap {
            self.linefeed();
        }
        empty.max(gap)
    }

    /// Empty rows right above `line`, up to `gap` of them but at least looking
    /// at one.
    fn empty_above(&self, line: Line, gap: u8) -> u8 {
        let first = -(self.history_size() as i32);
        (1..=i32::from(gap.max(1)))
            .map(|up| line - up)
            .take_while(|&l| l.0 >= first && self.grid[l].block.is_none() && self.grid[l].is_clear())
            .count() as u8
    }

    /// Ctrl+L while the shell waits: move the output into the history and start
    /// the waiting prompt again, so that it stays at the bottom.
    ///
    /// Done here because the shell redraws without announcing a new prompt.
    pub fn clear_at_prompt(&mut self) {
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let Some((prev_exit, cwd, branch)) =
            self.current_tag().map(|tag| (tag.prev_exit, tag.cwd.clone(), tag.branch.clone()))
        else {
            return;
        };
        self.clear_screen(ClearMode::All);
        self.goto(0, 0);
        self.start_block_with_header(prev_exit);
        if let Some(tag) = self.current_tag() {
            tag.cwd = cwd;
            tag.branch = branch;
        }
    }

    /// Remember where the newest prompt was shown.
    pub fn set_block_cwd(&mut self, cwd: &str) {
        if let Some(tag) = self.current_tag() {
            tag.cwd = Some(cwd.into());
            tag.branch = git_branch(cwd).map(Into::into);
        }
    }

    pub fn set_block_duration(&mut self, millis: u64) {
        if let Some(tag) = self.current_tag() {
            tag.millis = Some(millis);
        }
    }

    /// Move the blocks already on screen and in the history to the chosen
    /// spacing. Returns whether anything moved.
    pub fn sync_block_spacing(&mut self) -> bool {
        self.respace_blocks(block_gap())
    }

    fn respace_blocks(&mut self, gap: u8) -> bool {
        // A full screen program owns the grid; try again once it is gone.
        if gap == self.block_spacing || self.mode().contains(TermMode::ALT_SCREEN) {
            return false;
        }
        self.block_spacing = gap;
        let history = self.history_size();
        let first = -(history as i32);
        if !(first..self.screen_lines() as i32).any(|l| self.grid[Line(l)].block.is_some()) {
            return false;
        }

        let screen = self.screen_lines();
        let columns = self.columns();
        let limit = self.grid.scroll_limit();
        let cursor_line = self.grid.cursor.point.line.0.max(0) as usize;
        let cursor_row = history + cursor_line;

        let mut old = self.grid.take_rows();
        old.reverse();
        let mut rows: Vec<Row<Cell>> = Vec::with_capacity(old.len());
        let mut new_cursor = 0;
        for (index, mut row) in old.into_iter().enumerate() {
            if let Some(tag) = row.block.as_mut().filter(|tag| !tag.pending) {
                if !rows.is_empty() {
                    for _ in 0..tag.gap {
                        if !rows.last().is_some_and(|r| r.block.is_none() && r.is_clear()) {
                            break;
                        }
                        rows.pop();
                    }
                    rows.extend((0..gap).map(|_| Row::new(columns)));
                    tag.gap = gap;
                }
            }
            if index == cursor_row {
                new_cursor = rows.len();
            }
            rows.push(row);
        }

        // The cursor keeps its screen row where the history allows it.
        let line = if history == 0 {
            new_cursor.min(screen - 1)
        } else {
            cursor_line.min(new_cursor)
        };
        let mut new_history = new_cursor - line;
        rows.truncate(new_history + screen);
        rows.resize_with(new_history + screen, || Row::new(columns));
        if new_history > limit {
            rows.drain(..new_history - limit);
            new_history = limit;
        }
        debug_assert_eq!(rows.len(), new_history + screen);

        rows.reverse();
        self.grid.set_rows(rows);
        self.grid.cursor.point.line = Line(line as i32);
        self.scroll_display(Scroll::Bottom);
        self.selection = None;
        self.mark_fully_damaged();
        true
    }

    /// Tag of the nearest block at or above the cursor.
    fn current_tag(&mut self) -> Option<&mut BlockTag> {
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return None;
        }
        let first = -(self.history_size() as i32);
        let line = (first..=self.grid.cursor.point.line.0)
            .rev()
            .map(Line)
            .find(|line| self.grid[*line].block.is_some())?;
        self.grid[line].block.as_deref_mut()
    }

    fn tag_block(&mut self, prev_exit: Option<i32>, header: bool) {
        self.tag_block_with_gap(prev_exit, header, GAP.load(Ordering::Relaxed));
    }

    fn tag_block_with_gap(&mut self, prev_exit: Option<i32>, header: bool, gap: u8) {
        if self.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let cursor = self.grid.cursor.point;
        // A prompt redraw on an already tagged row keeps the first tag.
        if cursor.column == Column(0) {
            let above_is_header = (cursor.line.0 > 0 || self.history_size() > 0)
                && self.grid[cursor.line - 1i32].block.as_ref().is_some_and(|tag| tag.header)
                && self.grid[cursor.line - 1i32].is_clear()
                && self.grid[cursor.line].is_clear();
            if self.grid[cursor.line].block.is_some() || above_is_header {
                return;
            }
        }
        if cursor.column > Column(0) {
            self.carriage_return();
            self.linefeed();
        }
        // With the output at the bottom, a block with a header waits here until
        // its command is sent.
        let pending = header && BOTTOM.load(Ordering::Relaxed);
        let spaced = if pending { 0 } else { self.space_above(gap) };
        let line = self.grid.cursor.point.line;
        self.grid[line].block = Some(Box::new(BlockTag {
            prev_exit,
            header,
            pending,
            gap: spaced,
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            ..BlockTag::default()
        }));
        if header && !pending {
            self.linefeed();
        }
        if BOTTOM.load(Ordering::Relaxed) {
            self.anchor_bottom();
        }
    }


    /// Record that command output starts on the cursor's row.
    pub fn mark_output(&mut self) {
        if !self.mode().contains(TermMode::ALT_SCREEN) {
            // The shell ran a command which was typed ahead.
            if let Some(start) = self.waiting_block() {
                self.make_room(start);
            }
            let line = self.grid.cursor.point.line;
            // Some shells run several pasted lines one by one, and mark each.
            // All but the first come after output, which is no command.
            let first = -(self.history_size() as i32);
            let again = (first..line.0)
                .rev()
                .take_while(|&l| self.grid[Line(l + 1)].block.is_none())
                .any(|l| self.grid[Line(l)].output);
            self.grid[line].output = true;
            if !again {
                self.embolden_command(line);
            }
        }
    }

    /// Set the finished command apart from its output.
    fn embolden_command(&mut self, output: Line) {
        // Only where the input is NestTerm's own: a prompt drawn by the shell
        // shares these rows and keeps its own weight.
        let first = -(self.history_size() as i32);
        let Some(start) = (first..output.0).rev().find(|l| self.grid[Line(*l)].block.is_some())
        else {
            return;
        };
        if !self.grid[Line(start)].block.as_ref().is_some_and(|tag| tag.header) {
            return;
        }
        for line in start + 1..output.0 {
            for column in 0..self.columns() {
                let cell = &mut self.grid[Line(line)][Column(column)];
                if cell.c != ' ' {
                    cell.flags.insert(Flags::BOLD);
                }
            }
        }
        self.mark_fully_damaged();
    }

    /// Output row of the block in `start..next`, if its command has run.
    fn output_line(&self, start: Line, next: Line) -> Option<Line> {
        (start.0 + 1..next.0).map(Line).find(|line| self.grid[*line].output)
    }

    /// Last non-empty line in `start..next`.
    fn block_end(&self, start: Line, next: Line) -> Option<Line> {
        (start.0..next.0).rev().map(Line).find(|line| !self.grid[*line].is_clear())
    }

    /// Visible blocks, top to bottom.
    pub fn blocks_in_view(&self) -> Vec<BlockSpan> {
        let offset = self.grid.display_offset() as i32;
        let top = -offset;
        let bottom = top + self.screen_lines() as i32 - 1;
        let first = -(self.history_size() as i32);
        let last = self.screen_lines() as i32 - 1;

        let tagged = |line: &i32| self.grid[Line(*line)].block.is_some();
        let mut start = match (first..=top).rev().find(tagged).or_else(|| (top..=last).find(tagged)) {
            Some(start) => start,
            None => return Vec::new(),
        };

        let mut spans = Vec::new();
        while start <= bottom {
            let next = (start + 1..=last).find(tagged);
            let limit = Line(next.unwrap_or(last + 1));
            if let (Some(end), Some(tag)) =
                (self.block_end(Line(start), limit), self.grid[Line(start)].block.as_ref())
            {
                if end.0 >= top {
                    // Prompts may begin with an empty line.
                    let first_row =
                        (start..end.0).find(|l| !self.grid[Line(*l)].is_clear()).unwrap_or(end.0);
                    let header_end = self
                        .output_line(Line(start), limit)
                        .map_or(first_row + 1, |line| line.0.min(end.0 + 1));
                    let header = &self.grid[Line(first_row)];
                    let header_len = (0..self.columns())
                        .rev()
                        .find(|&col| header[Column(col)].c != ' ')
                        .map_or(0, |col| col + 1);
                    spans.push(BlockSpan {
                        id: tag.id,
                        gap: tag.gap,
                        // A block still waiting has no row for one.
                        header: (tag.header && !tag.pending).then(|| BlockHeader {
                            line: start + offset,
                            cwd: tag.cwd.clone(),
                            millis: tag.millis,
                            branch: tag.branch.clone(),
                        }),
                        start: first_row + offset,
                        header_rows: (header_end - first_row).max(1) as usize,
                        end: end.0 + offset,
                        exit: next.and_then(|n| self.grid[Line(n)].block.as_ref()?.prev_exit),
                        header_len,
                        bookmarked: tag.bookmarked,
                        command: if first_row + offset < 0 {
                            self.block_command(tag.id).unwrap_or_default()
                        } else {
                            String::new()
                        },
                        folded: self.folded.get(&tag.id).map(|folded| folded.rows.len()),
                    });
                }
            }
            match next {
                Some(next) => start = next,
                None => break,
            }
        }
        spans
    }

    /// Lines `(start, end)` of the newest block whose command ran, else of the
    /// newest non-empty block. This skips a prompt still waiting for input.
    fn newest_block(&self) -> Option<(Line, Line)> {
        let first = -(self.history_size() as i32);
        let mut next = self.screen_lines() as i32;
        let mut fallback = None;
        for line in (first..self.screen_lines() as i32).rev() {
            if self.grid[Line(line)].block.is_none() {
                continue;
            }
            if let Some(end) = self.block_end(Line(line), Line(next)) {
                if self.output_line(Line(line), Line(next)).is_some() {
                    return Some((Line(line), end));
                }
                fallback = fallback.or(Some((Line(line), end)));
            }
            next = line;
        }
        fallback
    }

    /// Output of the newest block, without its prompt and command.
    pub fn last_block_output(&self) -> Option<String> {
        let (start, end) = self.newest_block()?;
        let folded = self.grid[start].block.as_ref().and_then(|tag| self.folded.get(&tag.id));
        if let Some(folded) = folded {
            return Some(folded.output.clone());
        }
        let last_column = Column(self.columns() - 1);
        let wraps = |line: Line| self.grid[line][last_column].flags.contains(Flags::WRAPLINE);
        let next = (start.0 + 1..self.screen_lines() as i32)
            .map(Line)
            .find(|line| self.grid[*line].block.is_some())
            .unwrap_or(Line(self.screen_lines() as i32));
        let body = self.output_line(start, next).unwrap_or_else(|| {
            let mut line = start;
            while line < end && wraps(line) {
                line += 1;
            }
            line + 1
        });
        if body > end {
            return None;
        }
        let text = self.bounds_to_string(
            crate::index::Point::new(body, Column(0)),
            crate::index::Point::new(end, last_column),
        );
        Some(text)
    }

    /// Command and output of the block with this id, without its header row.
    pub fn block_text(&self, id: u64) -> Option<String> {
        if let Some(folded) = self.folded.get(&id) {
            return Some(folded.text.clone());
        }
        let first = -(self.history_size() as i32);
        let screen = self.screen_lines() as i32;
        let tag = |line: i32| self.grid[Line(line)].block.as_ref();
        let start = (first..screen).find(|&line| tag(line).is_some_and(|tag| tag.id == id))?;
        let next = (start + 1..screen).find(|&line| tag(line).is_some()).unwrap_or(screen);
        let end = self.block_end(Line(start), Line(next))?;
        let body = start + i32::from(tag(start)?.header);
        (body <= end.0).then(|| {
            self.bounds_to_string(
                crate::index::Point::new(Line(body), Column(0)),
                crate::index::Point::new(end, Column(self.columns() - 1)),
            )
        })
    }

    pub fn toggle_last_block_bookmark(&mut self) {
        if let Some((start, _)) = self.newest_block() {
            if let Some(tag) = &mut self.grid[start].block {
                tag.bookmarked = !tag.bookmarked;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use vte::ansi;

    use crate::event::VoidListener;
    use crate::grid::BlockTag;
    use crate::index::Column;
    use crate::term::test::TermSize;
    use crate::term::{Config, Term};

    fn term(lines: usize) -> Term<VoidListener> {
        Term::new(Config::default(), &TermSize::new(20, lines), VoidListener)
    }

    fn feed(t: &mut Term<VoidListener>, text: &str) {
        ansi::Processor::<ansi::StdSyncHandler>::new().advance(t, text.as_bytes());
    }

    fn run(t: &mut Term<VoidListener>, command: &str, output: &str, exit: i32) {
        feed(t, &format!("{command}\r\n{output}"));
        t.start_block(Some(exit));
    }

    #[test]
    fn anchoring_moves_the_prompt_to_the_last_line() {
        use crate::index::Line;
        let mut t = term(10);
        feed(&mut t, "hello\r\n");
        t.anchor_bottom();
        assert_eq!(t.grid.cursor.point.line, Line(9));
        assert_eq!(t.grid[Line(8)][Column(0)].c, 'h');
        assert!(t.grid[Line(0)].is_clear());

        // Anything below the cursor stays where it is.
        feed(&mut t, "\x1b[1;1Htop\x1b[2;1Hsecond\x1b[1;1H");
        t.anchor_bottom();
        assert_eq!(t.grid.cursor.point.line, Line(0));
    }

    #[test]
    fn ctrl_l_keeps_the_waiting_prompt_and_the_last_exit() {
        let mut t = term(10);
        t.start_block_with_header(None);
        feed(&mut t, "false\r\n");
        t.mark_output();
        t.start_block_with_header(Some(1));
        t.set_block_cwd("/tmp");
        t.clear_at_prompt();
        t.anchor_bottom();
        assert_eq!(t.grid.cursor.point.line.0, 9);
        feed(&mut t, "echo\r\n");
        t.mark_output();
        feed(&mut t, "hi\r\n");
        t.start_block_with_header(Some(0));
        let blocks = t.blocks_in_view();
        let last = blocks.last().unwrap();
        assert_eq!(last.exit, Some(0));
        assert!(last.end - last.start <= 2, "{last:?}");
        assert_eq!(last.header.as_ref().unwrap().cwd.as_deref(), Some("/tmp"));
        t.scroll_display(crate::grid::Scroll::Top);
        assert_eq!(t.blocks_in_view()[0].exit, Some(1));
    }

    #[test]
    fn a_waiting_block_takes_no_rows_until_its_command_is_sent() {
        use crate::index::Line;
        let mut t = term(10);
        t.start_block_with_header(None);
        feed(&mut t, "one\r\n");
        t.mark_output();
        feed(&mut t, "out\r\n");
        // What a prompt mark leaves behind with output stacked at the bottom.
        let cursor = t.grid.cursor.point.line;
        t.grid[cursor].block =
            Some(Box::new(BlockTag { header: true, pending: true, ..BlockTag::default() }));
        t.anchor_bottom();
        assert_eq!(t.grid[Line(8)][Column(0)].c, 'o');
        assert_eq!(t.blocks_in_view().len(), 1);

        t.open_block();
        let cursor = t.grid.cursor.point.line;
        assert_eq!(cursor, Line(9));
        assert!(t.grid[cursor - 1i32].block.as_ref().is_some_and(|tag| !tag.pending));
        assert!(t.grid[cursor - 2i32].is_clear());
        t.open_block();
        assert_eq!(t.grid.cursor.point.line, Line(9));
    }

    /// A finished command, with the next block waiting under it.
    fn waiting(lines: usize) -> Term<VoidListener> {
        let mut t = term(lines);
        t.start_block_with_header(None);
        feed(&mut t, "one\r\n");
        t.mark_output();
        feed(&mut t, "out\r\n");
        let cursor = t.grid.cursor.point.line;
        t.grid[cursor].block =
            Some(Box::new(BlockTag { header: true, pending: true, id: 77, ..BlockTag::default() }));
        t.anchor_bottom();
        t
    }

    #[test]
    fn a_command_typed_ahead_gets_its_own_header_row() {
        use crate::index::Line;
        let mut t = waiting(10);
        // The shell echoes and runs it without the input being involved.
        feed(&mut t, "two");
        assert!(t.blocks_in_view().last().unwrap().header.is_none());
        feed(&mut t, "\r\n");
        t.mark_output();
        feed(&mut t, "more\r\n");
        let spans = t.blocks_in_view();
        let last = spans.last().unwrap();
        let header = last.header.as_ref().unwrap().line;
        assert_eq!((last.id, last.start), (77, header + 1));
        assert!(t.grid[Line(header)].is_clear());
        assert!(t.grid[Line(header - 1)].is_clear());
        assert_eq!(t.grid[Line(last.start)][Column(0)].c, 't');
        assert_eq!(all(&t).iter().filter(|row| *row == "out").count(), 1);
    }

    #[test]
    fn text_left_in_the_shell_is_reported() {
        let mut t = waiting(10);
        assert!(!t.open_block());
        let mut t = waiting(10);
        feed(&mut t, "zz");
        let cursor = t.grid.cursor.point;
        assert!(t.open_block());
        assert_eq!(t.grid.cursor.point, cursor);
        assert!(!t.open_block());
        // Also when it takes more than one row.
        let mut t = waiting(10);
        feed(&mut t, "a line longer than twenty columns");
        assert!(t.open_block());
    }

    #[test]
    fn output_of_the_first_of_two_commands_is_not_bold() {
        use crate::index::Line;
        use crate::term::cell::Flags;
        let mut t = term(10);
        t.start_block_with_header(None);
        feed(&mut t, "one\r\ntwo\r\n");
        t.mark_output();
        feed(&mut t, "1\r\n");
        t.mark_output();
        feed(&mut t, "2\r\n");
        let bold = |line: i32| t.grid()[Line(line)][Column(0)].flags.contains(Flags::BOLD);
        assert!(bold(1) && bold(2));
        assert!(!bold(3) && !bold(4));
    }

    #[test]
    fn finds_the_branch_of_a_worktree() {
        let dir = std::env::temp_dir().join(format!("nestterm-worktree-{}", std::process::id()));
        let (tree, real) = (dir.join("tree/src"), dir.join("main/worktrees/t"));
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("HEAD"), "ref: refs/heads/fix/a\n").unwrap();
        std::fs::write(dir.join("tree/.git"), "gitdir: ../main/worktrees/t\n").unwrap();
        let branch = super::git_branch(tree.to_str().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(branch.as_deref(), Some("fix/a"));
    }

    #[test]
    fn blocks_have_a_gap_and_exit_status() {
        let mut t = term(20);
        t.start_block(None);
        run(&mut t, "ok", "a\r\nb\r\n", 0);
        run(&mut t, "bad", "no newline", 2);
        let spans = t.blocks_in_view();
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].start, spans[0].end, spans[0].exit), (0, 2, Some(0)));
        assert_eq!((spans[1].start, spans[1].end, spans[1].exit), (4, 5, Some(2)));
        assert_eq!(t.last_block_output().as_deref(), Some("no newline"));
    }

    #[test]
    fn multi_line_prompt_is_all_header_and_not_output() {
        let mut t = term(20);
        t.start_block(None);
        // An empty line, then a two-line prompt, the command and its output.
        feed(&mut t, "\r\n~/app on main\r\n> ls\r\n");
        t.mark_output();
        feed(&mut t, "a.txt\r\n");
        t.start_block(Some(0));
        feed(&mut t, "\r\n~/app on main\r\n> ");

        let spans = t.blocks_in_view();
        assert_eq!((spans[0].start, spans[0].header_rows, spans[0].end), (1, 2, 3));
        // The waiting prompt is not mistaken for the last command.
        assert_eq!(t.last_block_output().as_deref(), Some("a.txt"));
    }

    #[test]
    fn command_without_output_copies_nothing() {
        let mut t = term(20);
        t.start_block(None);
        feed(&mut t, "> true\r\n");
        t.mark_output();
        t.start_block(Some(0));
        feed(&mut t, "> ");
        assert_eq!(t.blocks_in_view()[0].header_rows, 1);
        assert_eq!(t.last_block_output(), None);
    }

    #[test]
    fn header_row_stays_empty_and_keeps_directory_and_time() {
        let mut t = term(20);
        t.start_block_with_header(None);
        t.set_block_cwd("/tmp/app");
        // A redraw of the same prompt must not add another block.
        t.start_block_with_header(None);
        feed(&mut t, "ls\r\n");
        t.mark_output();
        feed(&mut t, "a.txt\r\n");
        t.set_block_duration(12);
        t.start_block_with_header(Some(0));

        let spans = t.blocks_in_view();
        assert_eq!(spans.len(), 1);
        let header = spans[0].header.as_ref().unwrap();
        assert_eq!((header.line, spans[0].start, spans[0].end), (0, 1, 2));
        assert_eq!((header.cwd.as_deref(), header.millis), (Some("/tmp/app"), Some(12)));
        assert_eq!(t.last_block_output().as_deref(), Some("a.txt"));
    }

    #[test]
    fn a_new_gap_moves_the_blocks_already_shown() {
        for lines in [20, 6] {
            let mut t = term(lines);
            t.block_spacing = 1;
            let add = |t: &mut Term<VoidListener>, exit| t.tag_block_with_gap(exit, true, 1);
            add(&mut t, None);
            feed(&mut t, "one\r\n");
            add(&mut t, Some(0));
            feed(&mut t, "two\r\n");
            add(&mut t, Some(0));
            feed(&mut t, "now");

            for gap in [3, 0, 2, 1] {
                assert!(t.respace_blocks(gap));
                let cursor = t.grid.cursor.point.line;
                let text: String = (0..3).map(|c| t.grid[cursor][Column(c)].c).collect();
                assert_eq!(text, "now", "gap {gap}, {lines} lines");
                // Each command sits one header row and `gap` rows below the last.
                let step = i32::from(gap) + 2;
                for (back, word) in [(1, "two"), (2, "one")] {
                    let line = cursor - back * step;
                    let text: String = (0..3).map(|c| t.grid[line][Column(c)].c).collect();
                    assert_eq!(text, word, "gap {gap}, {lines} lines");
                }
            }
            assert!(!t.respace_blocks(1));
        }
    }

    #[test]
    fn output_ending_in_an_empty_line_gets_the_same_gap() {
        for output in ["ls\r\n", "ls\r\n\r\n", "ls\r\n\r\n\r\n"] {
            let mut t = term(20);
            t.tag_block_with_gap(None, true, 3);
            feed(&mut t, output);
            t.tag_block_with_gap(Some(0), true, 3);
            feed(&mut t, "pwd");
            let spans = t.blocks_in_view();
            assert_eq!(spans[1].gap, 3);
            let header = spans[1].header.as_ref().unwrap().line;
            assert_eq!(header - spans[0].end - 1, 3, "{output:?}");
        }
    }

    #[test]
    fn the_gap_between_blocks_can_be_chosen() {
        for gap in [0, 3] {
            let mut t = term(20);
            t.tag_block_with_gap(None, true, gap);
            feed(&mut t, "ls\r\n");
            t.tag_block_with_gap(Some(0), true, gap);
            feed(&mut t, "pwd");
            let spans = t.blocks_in_view();
            assert_eq!(spans[1].gap, gap);
            let header = spans[1].header.as_ref().unwrap().line;
            assert_eq!(header - spans[0].end - 1, i32::from(gap));
        }
    }

    #[test]
    fn only_the_command_is_bold_when_lines_run_one_by_one() {
        use crate::grid::Dimensions;
        use crate::index::Line;
        let mut t = term(12);
        for _ in 0..2 {
            t.start_block_with_header(Some(0));
            feed(&mut t, "one\r\ntwo\r\n");
            t.mark_output();
            feed(&mut t, "1\r\n");
            t.mark_output();
            feed(&mut t, "2\r\n");
        }
        t.start_block_with_header(Some(0));
        let rows = -(t.history_size() as i32)..t.screen_lines() as i32;
        for line in rows {
            let cell = &t.grid[Line(line)][Column(0)];
            let bold = cell.flags.contains(crate::term::cell::Flags::BOLD);
            assert_eq!(bold, matches!(cell.c, 'o' | 't'), "{:?} on {line}", cell.c);
        }
    }

    /// Text of the whole history and screen, without empty rows.
    fn all(t: &Term<VoidListener>) -> Vec<String> {
        use crate::grid::Dimensions;
        use crate::index::Line;
        (-(t.history_size() as i32)..t.screen_lines() as i32)
            .map(|line| (0..t.columns()).map(|c| t.grid[Line(line)][Column(c)].c).collect())
            .map(|row: String| row.trim_end().to_string())
            .filter(|row| !row.is_empty())
            .collect()
    }

    #[test]
    fn collapsed_output_comes_back_unchanged() {
        for lines in [30, 6] {
            let mut t = term(lines);
            for (command, output) in [("one", "1\r\n2\r\n3\r\n4\r\n5\r\n"), ("two", "a\r\nb\r\n")] {
                t.start_block_with_header(Some(0));
                feed(&mut t, &format!("{command}\r\n"));
                t.mark_output();
                feed(&mut t, output);
            }
            t.start_block_with_header(Some(0));
            feed(&mut t, "now");
            t.scroll_display(crate::grid::Scroll::Top);
            let id = t.blocks_in_view()[0].id;
            t.scroll_display(crate::grid::Scroll::Bottom);
            let (before, cursor) = (all(&t), t.grid.cursor.point);

            assert!(t.toggle_block_fold(id));
            let folded = all(&t);
            assert_eq!(folded[..3], ["one", "⋯ 5 lines hidden", "two"], "{lines} lines");
            assert_eq!(t.grid.cursor.point, cursor);
            assert_eq!(t.block_command(id).as_deref(), Some("one"));
            // Copying takes what is hidden too.
            assert_eq!(t.block_text(id).as_deref().map(str::trim_end), Some("one\n1\n2\n3\n4\n5"));

            assert!(t.toggle_block_fold(id));
            assert_eq!(all(&t), before, "{lines} lines");
            assert_eq!(t.grid.cursor.point, cursor);

            // A narrower window must not cut hidden rows.
            t.toggle_block_fold(id);
            t.resize(TermSize::new(12, lines));
            assert_eq!(all(&t), before, "{lines} lines, resized");
        }
    }

    #[test]
    fn filtering_keeps_matching_lines_whole() {
        let mut t = term(20);
        t.start_block_with_header(None);
        feed(&mut t, "one\r\n");
        t.mark_output();
        // The long line takes two rows and matches in the second.
        feed(&mut t, "ok\r\nError: a\r\naaaaaaaaaaaaaaaaaaaaaaan error\r\nok\r\n");
        t.start_block_with_header(Some(1));
        feed(&mut t, "two\r\n");
        t.mark_output();
        feed(&mut t, "2\r\n");
        t.start_block_with_header(Some(0));
        let before = all(&t);
        let id = t.failed_block(None).unwrap();

        assert_eq!(t.filter_block(id, "ERROR"), Some(2));
        let shown = all(&t);
        assert!(shown.contains(&"Error: a".to_string()));
        assert!(shown.contains(&"⋯ 2 of 4 lines with".to_string()) || shown.iter().any(|l| l.starts_with("⋯ 2 of 4")));
        assert!(!shown.contains(&"ok".to_string()));
        assert!(t.block_output(id).unwrap().contains("ok"));
        // Another filter starts from all of the output again.
        assert_eq!(t.filter_block(id, "ok"), Some(2));
        assert!(t.toggle_block_fold(id));
        assert_eq!(all(&t), before);

        // A narrower window brings all rows back, too.
        t.filter_block(id, "error");
        t.resize(TermSize::new(24, 20));
        assert!(all(&t).contains(&"ok".to_string()));
    }

    #[test]
    fn blocks_are_walked_one_by_one() {
        let mut t = term(20);
        for (command, before) in [("a", None), ("b", Some(1)), ("c", Some(0)), ("", Some(130))] {
            t.start_block_with_header(before);
            if !command.is_empty() {
                feed(&mut t, &format!("{command}\r\n"));
                t.mark_output();
                feed(&mut t, "x\r\n");
            }
        }
        let name = |t: &Term<VoidListener>, id: Option<u64>| id.and_then(|id| t.block_command(id));
        let c = t.neighbour_block(None, true);
        assert_eq!(name(&t, c).as_deref(), Some("c"));
        assert_eq!(t.neighbour_block(c, false), None);
        let b = t.neighbour_block(c, true);
        assert_eq!(name(&t, b).as_deref(), Some("b"));
        // Stopped with Ctrl+C is not failed.
        assert_eq!(name(&t, t.failed_block(None)).as_deref(), Some("a"));
        assert_eq!(t.failed_block(t.failed_block(None)), None);
    }

    #[test]
    fn a_full_screen_program_does_not_lose_collapsed_output() {
        let mut t = term(12);
        t.start_block_with_header(None);
        feed(&mut t, "ls\r\n");
        t.mark_output();
        feed(&mut t, "x\r\ny\r\nz\r\n");
        t.start_block_with_header(Some(0));
        feed(&mut t, "vim");
        let before = all(&t);
        let id = t.blocks_in_view()[0].id;
        t.toggle_block_fold(id);
        feed(&mut t, "\x1b[?1049h");
        assert!(!t.toggle_block_fold(id));
        t.resize(TermSize::new(14, 12));
        feed(&mut t, "\x1b[?1049l");
        assert_eq!(all(&t), before);
    }

    #[test]
    fn a_long_block_keeps_its_command_at_hand() {
        let mut t = term(5);
        t.start_block_with_header(None);
        feed(&mut t, "seq 9\r\n");
        t.mark_output();
        feed(&mut t, "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9");
        let span = t.blocks_in_view().remove(0);
        assert!(span.start < 0);
        assert_eq!(span.command, "seq 9");
        t.scroll_to_block(span.id);
        assert_eq!(t.blocks_in_view()[0].header.as_ref().unwrap().line, 0);
    }

    #[test]
    fn a_block_is_copied_by_its_id() {
        let mut t = term(20);
        t.start_block_with_header(None);
        feed(&mut t, "ls\r\n");
        t.mark_output();
        feed(&mut t, "a.txt\r\n");
        t.start_block_with_header(Some(0));
        feed(&mut t, "pwd\r\n");
        let spans = t.blocks_in_view();
        assert_ne!(spans[0].id, spans[1].id);
        assert_eq!(t.block_text(spans[0].id).as_deref().map(str::trim_end), Some("ls\na.txt"));
        assert_eq!(t.block_text(0), None);
    }

    #[test]
    fn command_lines_turn_bold_and_output_does_not() {
        use crate::index::{Column, Line};
        use crate::term::cell::Flags;

        let mut t = term(20);
        t.start_block_with_header(None);
        feed(&mut t, "git status\r\ngit log\r\n");
        t.mark_output();
        feed(&mut t, "clean\r\n");
        let bold = |line: i32| t.grid()[Line(line)][Column(0)].flags.contains(Flags::BOLD);
        assert_eq!((bold(1), bold(2), bold(3)), (true, true, false));
    }

    #[test]
    fn blocks_follow_scrollback_and_resize() {
        let mut t = term(5);
        t.start_block(None);
        run(&mut t, "first", "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n", 0);
        run(&mut t, "second command that wraps past twenty", "x\r\n", 1);
        t.resize(TermSize::new(12, 5));
        t.resize(TermSize::new(40, 5));
        t.scroll_display(crate::grid::Scroll::Top);
        let spans = t.blocks_in_view();
        assert_eq!((spans[0].start, spans[0].exit), (0, Some(0)));
        assert_eq!(t.last_block_output().as_deref().map(str::trim_end), Some("x"));
    }

    #[test]
    fn redraw_and_empty_enter_make_no_blocks() {
        let mut t = term(10);
        t.start_block(None);
        t.start_block(None);
        run(&mut t, "", "", 0);
        assert!(t.blocks_in_view().is_empty());
    }
}
