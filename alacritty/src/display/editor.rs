//! The line being typed: caret, selection, undo, history and menu.

use super::*;

/// A question answered with one line of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// A name for the tab on screen.
    TabName,
    /// Show only the lines of a block which contain the answer.
    Filter(u64),
    /// A name for the command in the input, or else the last one.
    SaveCommand,
}

impl Ask {
    /// Shown while nothing is typed.
    pub fn hint(self) -> &'static str {
        match self {
            Self::TabName => "Name of this tab",
            Self::Filter(_) => "Show only lines with…",
            Self::SaveCommand => "Name for this command",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::TabName => "An empty name shows the folder again",
            Self::Filter(_) => "Capitals make no difference. “Show all output” brings the rest back",
            Self::SaveCommand => "Parts like {{host}} or {{port=22}} are asked for on every use",
        }
    }
}

/// Text offered after the caret, or the search for it.
pub(super) type Ghost = Result<Option<String>, lookup::Pending<Option<String>>>;

/// NestTerm command-type input bar (bottom of window).
#[derive(Debug)]
pub struct CommandInput {
    /// Columns the shell's prompt takes in front of the command, as drawn.
    pub text_col: usize,
    pub active: bool,
    /// What is known about the shell here, while `ssh` shows one elsewhere.
    pub shell_here: Option<std::sync::Arc<paths::ShellInfo>>,
    /// The text is a saved command with fields.
    pub filling: bool,
    pub text: String,
    pub history: Vec<String>,
    pub hist_idx: Option<usize>,
    pub popup: Vec<(String, &'static str, String)>,
    /// The line the ghost text was last worked out for, and that text or the
    /// search for it which is still running.
    pub(super) ghost: std::cell::RefCell<Option<(String, Ghost)>>,
    /// The line before the caret which the menu's entries are for.
    pub(super) popup_line: String,
    /// A lookup still running, and what to do with the menu once it is done.
    pub(super) lookup: Option<(lookup::Pending, Arrival)>,
    /// A command to offer before anything is typed, and whether it corrects
    /// the last one.
    pub(super) next: Option<(String, bool)>,
    /// Where typing or erasing would carry on, so that undo takes whole words.
    pub(super) run: Option<(Run, usize)>,
    pub popup_sel: usize,
    pub popup_open: bool,
    /// The menu opened by itself while typing; Enter still runs the command.
    pub(super) popup_auto: bool,
    /// The user moved inside the menu, so Enter accepts the entry.
    pub(super) popup_navigated: bool,
    /// Closed with Escape; stays closed until the next word.
    pub(super) popup_dismissed: bool,
    /// First input line on screen.
    pub view_line: usize,
    pub palette_open: bool,
    pub palette_query: String,
    /// Names of the window's tabs, to go to them from the palette.
    pub tabs: Vec<String>,
    /// The palette's line answers a question instead of searching.
    pub asking: Option<Ask>,
    /// The palette is listing past commands (Ctrl+R).
    pub history_search: bool,
    pub prompt_style: PromptStyle,
    pub block_style: BlockStyle,
    pub cursor: usize,
    pub sel_anchor: Option<usize>,
    pub view_start: usize,
    /// The view was moved with the wheel, away from the caret. It returns once
    /// the caret or the text (its length here) changes.
    pub view_held: Option<(usize, usize)>,
    pub mouse_dragging: bool,
    pub cwd: Option<String>,
    /// Aliases, functions and programs of this tab's shell.
    pub shell: std::sync::Arc<paths::ShellInfo>,
    pub(super) undo_stack: Vec<(String, usize)>,
    pub(super) redo_stack: Vec<(String, usize)>,
    pub(super) draft: Option<String>,
}

/// What to do with a menu whose entries arrive late.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Arrival {
    /// Only keep them.
    Quiet,
    /// It was wanted by typing.
    Typed,
    /// It was asked for with Tab.
    Asked,
}

/// Edits which are undone together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Run {
    Typing,
    Erasing,
}

impl CommandInput {
    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.sel_anchor?;
        if anchor == self.cursor {
            None
        } else {
            Some((anchor.min(self.cursor), anchor.max(self.cursor)))
        }
    }
    pub fn delete_selection(&mut self) -> bool {
        let Some((a, b)) = self.selection_range() else { return false };
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..a].iter().chain(&chars[b..]).collect();
        self.cursor = a;
        self.sel_anchor = None;
        true
    }
    pub(super) fn snapshot(&mut self) {
        self.undo_stack.push((self.text.clone(), self.cursor));
        if self.undo_stack.len() > 100 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.run = None;
    }

    /// Like [`Self::snapshot`], unless this edit carries on the last one.
    pub(super) fn snapshot_run(&mut self, run: Run) {
        if self.run != Some((run, self.cursor)) || self.selection_range().is_some() {
            self.snapshot();
        }
    }

    pub fn undo(&mut self) {
        self.run = None;
        if let Some((text, cursor)) = self.undo_stack.pop() {
            self.redo_stack.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.cursor = cursor.min(self.text.chars().count());
            self.sel_anchor = None;
            self.refresh_popup();
        }
    }

    pub fn redo(&mut self) {
        self.run = None;
        if let Some((text, cursor)) = self.redo_stack.pop() {
            self.undo_stack.push((std::mem::replace(&mut self.text, text), self.cursor));
            self.cursor = cursor.min(self.text.chars().count());
            self.sel_anchor = None;
            self.refresh_popup();
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (a, b) = self.selection_range()?;
        Some(self.text.chars().skip(a).take(b - a).collect())
    }

    pub fn insert_text(&mut self, text: &str) {
        // Line breaks are kept; other control characters never reach the shell.
        let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
        let text: String = text.chars().filter(|&c| c == '\n' || !c.is_control()).collect();
        let typed = text.chars().count() == 1 && text != "\n";
        if text.chars().any(char::is_whitespace) {
            self.popup_dismissed = false;
        }
        let text = text.as_str();
        // Each word is one step to undo, the space in front of it included.
        if typed && !text.starts_with(char::is_whitespace) {
            self.snapshot_run(Run::Typing);
        } else {
            self.snapshot();
        }
        self.delete_selection();
        // An empty selection must not swallow the next character.
        self.sel_anchor = None;
        let byte =
            self.text.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(self.text.len());
        self.text.insert_str(byte, text);
        self.cursor += text.chars().count();
        self.hist_idx = None;
        if typed {
            self.run = Some((Run::Typing, self.cursor));
            self.look_up(Arrival::Typed);
        } else {
            self.refresh_popup();
            if self.popup_auto {
                self.popup_open = false;
            }
        }
    }

    /// Pasted text. The line break copied along at its end is left out.
    pub fn paste(&mut self, text: &str) {
        if self.palette_open {
            let line = text.lines().next().unwrap_or_default();
            self.palette_query.extend(line.chars().filter(|c| !c.is_control()));
            self.refresh_palette();
            return;
        }
        self.insert_text(text.trim_end_matches(['\n', '\r']));
    }

    /// Text from the keyboard: brackets and quotes are closed as they open.
    pub fn type_text(&mut self, text: &str) {
        let mut chars = text.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            return self.insert_text(text);
        };
        let before = self.cursor.checked_sub(1).and_then(|i| self.text.chars().nth(i));
        let after = self.text.chars().nth(self.cursor);
        if self.selection_range().is_none() {
            // Typing the closer which is already there steps over it.
            if after == Some(typed) && matches!(typed, ')' | ']' | '}' | '"' | '\'' | '`') {
                self.cursor += 1;
                self.sel_anchor = None;
                self.refresh_popup();
                return;
            }
        }
        let Some(closer) = closer(typed) else {
            self.insert_text(text);
            if typed == ' ' {
                self.expand_abbreviation();
            }
            return;
        };
        let quote = typed == closer;
        let room = after.is_none_or(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}'));
        // An apostrophe inside a word, or a quote which ends a string, stays single.
        let odd = quote && self.text.chars().filter(|&c| c == typed).count() % 2 == 1;
        let in_word = quote && before.is_some_and(|c| c.is_alphanumeric() || c == '\\');
        if self.selection_range().is_some() || !room || odd || in_word || before == Some('\\') {
            return self.insert_text(text);
        }
        self.insert_text(&format!("{typed}{closer}"));
        self.cursor -= 1;
        self.refresh_popup();
    }

    pub fn backspace(&mut self) {
        self.snapshot_run(Run::Erasing);
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        // Deleting an opening bracket or quote takes its empty partner along.
        let before = self.cursor.checked_sub(1).and_then(|i| self.text.chars().nth(i));
        if let Some(end) = before.and_then(closer) {
            let after = self.text.char_indices().nth(self.cursor);
            if let Some((byte, _)) = after.filter(|&(_, c)| c == end) {
                self.text.remove(byte);
            }
        }
        if self.cursor > 0 {
            let byte = self.text.char_indices().nth(self.cursor - 1).map(|(i, _)| i).unwrap_or(0);
            self.text.remove(byte);
            self.cursor -= 1;
        }
        self.run = Some((Run::Erasing, self.cursor));
        let auto = self.popup_auto && self.popup_open;
        self.look_up(if auto { Arrival::Typed } else { Arrival::Quiet });
    }

    pub fn delete_forward(&mut self) {
        self.snapshot();
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        if self.cursor < self.text.chars().count() {
            let byte = self.text.char_indices().nth(self.cursor).map(|(i, _)| i).unwrap_or(0);
            self.text.remove(byte);
        }
        self.refresh_popup();
    }

    pub fn clear(&mut self) {
        if !self.text.is_empty() {
            self.snapshot();
        }
        self.text.clear();
        self.cursor = 0;
        self.sel_anchor = None;
        self.view_start = 0;
        self.hist_idx = None;
        self.draft = None;
        self.popup_open = false;
        self.refresh_popup();
    }

    pub(super) fn word_bounds(&self, from: usize, forward: bool) -> usize {
        let chars: Vec<char> = self.text.chars().collect();
        let mut i = from.min(chars.len());
        if forward {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            while i < chars.len() && !chars[i].is_whitespace() {
                i += 1;
            }
        } else {
            while i > 0 && chars[i - 1].is_whitespace() {
                i -= 1;
            }
            while i > 0 && !chars[i - 1].is_whitespace() {
                i -= 1;
            }
        }
        i
    }

    pub fn move_word(&mut self, forward: bool, select: bool) {
        if select && self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.cursor);
        }
        if !select {
            self.sel_anchor = None;
        }
        self.cursor = self.word_bounds(self.cursor, forward);
    }

    pub fn delete_word(&mut self, forward: bool) {
        self.delete_to(self.word_bounds(self.cursor, forward));
    }

    /// Delete up to the next break inside a word, such as one folder of a path.
    pub fn delete_part(&mut self, forward: bool) {
        let chars: Vec<char> = self.text.chars().collect();
        let plain = |i: usize| chars[i].is_alphanumeric() || chars[i] == '_';
        let mut i = self.cursor.min(chars.len());
        if forward {
            while i < chars.len() && !plain(i) {
                i += 1;
            }
            while i < chars.len() && plain(i) {
                i += 1;
            }
        } else {
            while i > 0 && !plain(i - 1) {
                i -= 1;
            }
            while i > 0 && plain(i - 1) {
                i -= 1;
            }
        }
        self.delete_to(i);
    }

    pub(super) fn delete_to(&mut self, target: usize) {
        self.snapshot();
        if self.delete_selection() {
            self.refresh_popup();
            return;
        }
        let (a, b) = (self.cursor.min(target), self.cursor.max(target));
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..a].iter().chain(&chars[b..]).collect();
        self.cursor = a;
        self.refresh_popup();
    }

    /// Show the menu for the word being typed, if it has anything to offer.
    pub(super) fn auto_popup(&mut self) {
        if !learn::AUTO_MENU.get() || self.palette_open || self.popup_dismissed || (self.popup_open && !self.popup_auto) {
            return;
        }
        let line = self.line_before_cursor();
        let paths::Word { text: word, command: first, .. } = paths::last_word(&line);
        // A lone first letter would list every program on the system.
        // Branches, scripts and artisan commands are short lists worth showing at once.
        let project_list = word.is_empty()
            && (self.popup.first().is_some_and(|p| matches!(p.1, "branch" | "script"))
                || line.trim_end().ends_with("artisan")
                || wants_folder(&line));
        let enough = if first { word.len() >= 2 } else { !word.is_empty() || project_list };
        let only_itself = self.popup.len() == 1 && self.popup[0].0 == word;
        self.popup_open = enough && !self.popup.is_empty() && !only_itself;
        self.popup_auto = self.popup_open;
        self.popup_navigated = false;
    }

    /// Open the menu on request (Tab).
    pub fn open_popup(&mut self) {
        self.popup_open = true;
        self.popup_auto = false;
        self.popup_dismissed = false;
    }

    pub fn close_popup(&mut self) {
        self.popup_dismissed = self.popup_open && self.popup_auto;
        self.popup_open = false;
        self.palette_open = false;
        self.history_search = false;
        self.asking = None;
    }

    /// Whether Enter takes the highlighted entry instead of running the line.
    pub fn enter_accepts(&self) -> bool {
        self.popup_open && !self.popup.is_empty() && (!self.popup_auto || self.popup_navigated)
    }

    /// Tab takes the highlighted entry of an open menu, as its strip says.
    pub fn tab_accepts(&self) -> bool {
        self.popup_open && !self.popup.is_empty()
    }

    /// The menu came up by itself and was not touched, so Up means history.
    pub fn popup_idle(&self) -> bool {
        self.popup_auto && !self.popup_navigated
    }

    pub fn popup_step(&mut self, forward: bool) {
        let n = self.popup.len().max(1);
        self.popup_sel = (self.popup_sel + if forward { 1 } else { n - 1 }) % n;
        self.popup_navigated = true;
    }

    pub fn line_count(&self) -> usize {
        self.text.matches('\n').count() + 1
    }

    /// `(line, column)` of a character index.
    pub fn line_col(&self, index: usize) -> (usize, usize) {
        self.text.chars().take(index).fold((0, 0), |(line, col), c| {
            if c == '\n' {
                (line + 1, 0)
            } else {
                (line, col + 1)
            }
        })
    }

    /// Character index nearest to a line and column.
    pub fn index_at(&self, line: usize, column: usize) -> usize {
        let mut start = 0;
        let last = self.line_count() - 1;
        for (i, text) in self.text.split('\n').enumerate() {
            let len = text.chars().count();
            if i == line.min(last) {
                return start + column.min(len);
            }
            start += len + 1;
        }
        start
    }

    /// Character index at a line and a column on screen, where wide letters
    /// take two columns.
    pub fn index_at_cell(&self, line: usize, column: usize) -> usize {
        let line = line.min(self.line_count() - 1);
        let text = self.text.split('\n').nth(line).unwrap_or_default();
        let chars: Vec<char> = text.chars().collect();
        if let Some(index) = bidi::index_at(&chars, column) {
            return self.index_at(line, index);
        }
        self.index_at(line, design::chars_before(text, column))
    }

    pub fn line_start(&self) -> usize {
        self.index_at(self.line_col(self.cursor).0, 0)
    }

    pub fn line_end(&self) -> usize {
        self.index_at(self.line_col(self.cursor).0, usize::MAX)
    }

    pub(super) fn line_before_cursor(&self) -> String {
        let start = self.line_start();
        self.text.chars().skip(start).take(self.cursor - start).collect()
    }

    /// Move between input lines; `false` at the first or last one.
    pub fn move_line(&mut self, up: bool, select: bool) -> bool {
        let (line, col) = self.line_col(self.cursor);
        if (up && line == 0) || (!up && line + 1 >= self.line_count()) {
            return false;
        }
        if !select {
            self.sel_anchor = None;
        } else if self.sel_anchor.is_none() {
            self.sel_anchor = Some(self.cursor);
        }
        self.cursor = self.index_at(if up { line - 1 } else { line + 1 }, col);
        true
    }

    pub fn delete_to_line_end(&mut self) {
        self.snapshot();
        let end = self.line_end();
        let chars: Vec<char> = self.text.chars().collect();
        self.text = chars[..self.cursor].iter().chain(&chars[end..]).collect();
        self.sel_anchor = None;
        self.refresh_popup();
    }

    /// Step through past commands which start with what was typed.
    pub fn history_move(&mut self, older: bool) {
        let typed = match self.hist_idx {
            Some(_) => self.draft.clone().unwrap_or_default(),
            None => self.text.clone(),
        };
        let same_start = |c: &String| c.starts_with(&typed) && *c != typed;
        // With nothing alike, all of the history is better than none.
        let any = self.history.iter().any(same_start);
        let fits = |i: &usize| {
            let command = &self.history[*i];
            *command != self.text && (!any || same_start(command))
        };
        let found = match (older, self.hist_idx) {
            (true, at) => (0..at.unwrap_or(self.history.len())).rev().find(fits),
            (false, Some(at)) => (at + 1..self.history.len()).find(fits),
            (false, None) => return,
        };
        match found {
            Some(index) => {
                if self.hist_idx.is_none() {
                    self.draft = Some(typed);
                }
                self.hist_idx = Some(index);
                self.text = self.history[index].clone();
            },
            // Nothing older: stay on the oldest.
            None if older => return,
            None => {
                self.hist_idx = None;
                self.text = self.draft.take().unwrap_or_default();
            },
        }
        self.cursor = self.text.chars().count();
        self.sel_anchor = None;
        self.run = None;
        self.popup_open = false;
        self.refresh_popup();
    }

    /// The grey text after the caret, which Right takes.
    pub fn suggestion(&self) -> Option<String> {
        if self.text.is_empty() {
            let idle = !self.palette_open && !self.popup_open && learn::GHOST.get();
            return self.next.as_ref().filter(|_| idle).map(|(command, _)| command.clone());
        }
        if self.cursor != self.text.chars().count()
            || self.selection_range().is_some()
        {
            return None;
        }
        // An entry picked in the menu shows where it would go.
        if self.popup_open && !self.palette_open && !self.popup_idle() {
            return self.entry_ghost(self.popup.get(self.popup_sel)?);
        }
        if !learn::GHOST.get() {
            return None;
        }
        // The correction of a slip, or what usually comes next, is the best guess.
        if let Some((command, _)) = &self.next {
            if let Some(rest) = command.strip_prefix(&self.text).filter(|rest| !rest.is_empty()) {
                return Some(rest.to_string());
            }
        }
        // This runs for every frame, so search only when the line has changed.
        let mut cache = self.ghost.borrow_mut();
        if cache.as_ref().is_none_or(|(line, _)| *line != self.text) {
            // It checks files and folders, which may be slow to reach.
            let (cwd, shell, typed) = (self.cwd.clone(), self.shell.clone(), self.text.clone());
            let history = self.history.clone();
            let past = lookup::away(move || {
                let cwd = cwd.as_deref();
                let here = cwd.map(history::here).unwrap_or_default();
                let known = |name: &str| known_command(name, &shell);
                history_suggestion(&history, &here, &typed, cwd, &known)
            });
            *cache = Some((self.text.clone(), past));
        }
        if let Some((_, past)) = cache.as_mut() {
            if let Some(found) = past.as_ref().err().and_then(|pending| pending.poll()) {
                *past = Ok(found);
            }
        }
        if let Some((_, Ok(Some(past)))) = cache.as_ref() {
            return Some(past.clone());
        }
        // Else the menu's own entries, best first.
        let word = paths::last_word(&self.popup_line);
        if self.palette_open || word.text.chars().count() < 2 {
            return None;
        }
        self.popup.iter().find_map(|entry| self.entry_ghost(entry))
    }

    /// Work out what to offer now that a command has ended.
    pub(super) fn plan_next(&mut self, command: &str, code: Option<i32>) {
        let cwd = self.cwd.as_deref();
        self.next = match code {
            Some(0) | None => history::usual_next(&self.history).map(|next| (next, false)),
            // Stopped with Ctrl+C, which is no slip.
            Some(design::STOPPED) => None,
            Some(code) => correction(command, code, &self.history, cwd, &self.shell)
                .map(|fixed| (fixed, true)),
        };
        self.ghost.take();
    }

    /// A few words behind the command offered in an empty input.
    pub(super) fn next_hint(&self) -> &'static str {
        match &self.next {
            Some((_, true)) => "  did you mean this?  → takes it",
            Some((_, false)) => "  → takes it",
            None => "",
        }
    }

    /// What accepting a menu entry would add after the caret.
    pub(super) fn entry_ghost(&self, (candidate, kind, _): &paths::Entry) -> Option<String> {
        let line = self.line_before_cursor();
        let word = paths::last_word(&line);
        let full = paths::insertion(candidate, kind, word.quote);
        full.strip_prefix(&line[word.start..]).filter(|rest| !rest.is_empty()).map(str::to_string)
    }

    /// Put another command in the input; undo brings the old one back.
    pub fn replace(&mut self, command: &str) {
        self.clear();
        self.insert_text(command);
        self.popup_open = false;
    }

    /// Put a saved command in the input and go to its first field.
    pub fn use_saved(&mut self, command: &str) {
        self.replace(command);
        self.cursor = 0;
        self.filling = self.next_field();
        if !self.filling {
            self.cursor = self.text.chars().count();
        }
    }

    /// Select the next field to fill in, so that typing replaces it.
    pub fn next_field(&mut self) -> bool {
        let fields = saved::fields(&self.text);
        let from = self.selection_range().map_or(self.cursor, |(_, end)| end);
        let next = fields.iter().find(|field| field.range.start >= from).or(fields.first());
        let Some(field) = next else { return false };
        self.sel_anchor = Some(field.range.start);
        self.cursor = field.range.end;
        self.close_popup();
        true
    }

    /// Before a saved command runs: `false` while a field is still empty, and
    /// then that field is selected.
    pub fn fill_fields(&mut self) -> bool {
        if !std::mem::take(&mut self.filling) {
            return true;
        }
        self.text = saved::filled(&self.text);
        self.sel_anchor = None;
        self.cursor = 0;
        self.filling = self.next_field();
        !self.filling
    }

    /// Begin a command and list what can follow it.
    pub fn start_with(&mut self, command: &str) {
        self.replace(command);
        self.popup_dismissed = false;
        self.insert_text(" ");
        if !self.popup.is_empty() {
            self.open_popup();
        }
    }

    /// Take the next word of the grey suggestion.
    pub fn accept_word(&mut self) -> bool {
        let Some(ghost) = self.suggestion() else { return false };
        let start = ghost.len() - ghost.trim_start().len();
        let end = ghost[start..]
            .find([' ', '/'])
            .map_or(ghost.len(), |i| start + i + 1);
        self.insert_text(&ghost[..end]);
        true
    }

    /// Ctrl+A: everything typed, so that typing replaces it.
    pub fn select_all(&mut self) {
        self.cursor = self.text.chars().count();
        self.sel_anchor = (self.cursor > 0).then_some(0);
        self.popup_open = false;
    }

    /// Replace a fish abbreviation which was just followed by a space.
    pub(super) fn expand_abbreviation(&mut self) {
        let line = self.line_before_cursor();
        let Some(typed) = line.strip_suffix(' ') else { return };
        let word = paths::last_word(typed);
        if !word.command || word.quote.is_some() {
            return;
        }
        let Some((_, value)) = self.shell.abbreviations.iter().find(|(n, _)| *n == word.text)
        else {
            return;
        };
        let value = value.clone();
        // Undo brings the short form back.
        self.snapshot();
        let start = self.cursor - word.text.chars().count() - 1;
        let chars: Vec<char> = self.text.chars().collect();
        let head: String = chars[..start].iter().chain(value.chars().collect::<Vec<_>>().iter()).collect();
        let tail: String = chars[self.cursor - 1..].iter().collect();
        self.cursor = head.chars().count() + 1;
        self.text = head + &tail;
        self.popup_open = false;
        self.refresh_popup();
    }

    pub fn refresh_popup(&mut self) {
        self.look_up(Arrival::Quiet);
    }

    /// Find what can complete the word at the caret.
    pub(super) fn look_up(&mut self, arrival: Arrival) {
        if self.palette_open {
            self.refresh_palette();
            return;
        }
        let line = self.line_before_cursor();
        self.ghost.take();
        self.lookup = None;
        self.popup_sel = 0;
        self.popup_navigated = false;
        let before = std::mem::replace(&mut self.popup_line, line.clone());
        // With nothing typed there is nothing to complete.
        if line.trim().is_empty() {
            self.popup.clear();
            self.settle(arrival);
            return;
        }
        let word = paths::last_word(&line);
        let history: Vec<String> = if word.command {
            // Only the names of programs matter for the first word.
            let first = |command: &String| command.split_whitespace().next().map(str::to_string);
            self.history.iter().filter_map(first).collect()
        } else {
            let before = line[..word.start].rsplit(['|', '&', ';']).next().unwrap_or_default();
            let programs: Vec<&str> = before.split_whitespace().collect();
            let same = |command: &&String| {
                command.split_whitespace().next().is_some_and(|name| programs.contains(&name))
            };
            self.history.iter().filter(same).cloned().collect()
        };
        match lookup::start(line, history, self.cwd.clone(), self.shell.clone()) {
            Ok(found) => {
                self.popup = found;
                self.settle(arrival);
            },
            Err(pending) => {
                // Until then, those of the old entries which still fit.
                let old = paths::last_word(&before);
                let depth = |text: &str| text.matches('/').count();
                let same = old.start == word.start
                    && !old.text.is_empty()
                    && depth(&old.text) == depth(&word.text);
                if same && !word.text.is_empty() {
                    self.popup.retain(|e| complete::score(&e.0, &word.text).is_some());
                } else {
                    self.popup.clear();
                }
                self.popup_open &= !self.popup.is_empty();
                self.lookup = Some((pending, arrival));
            },
        }
    }

    /// Show, or not, the menu whose entries are now known.
    pub(super) fn settle(&mut self, arrival: Arrival) {
        match arrival {
            Arrival::Quiet => (),
            Arrival::Typed => self.auto_popup(),
            Arrival::Asked if self.popup.is_empty() => self.popup_open = false,
            Arrival::Asked => {
                self.open_popup();
                if self.popup.len() == 1 {
                    self.accept_popup();
                }
            },
        }
    }

    /// Take entries which arrived late; `true` when there is something new.
    pub fn poll_lookup(&mut self) -> bool {
        let Some((pending, arrival)) = &self.lookup else { return false };
        let arrival = *arrival;
        let Some(found) = pending.poll() else { return false };
        self.lookup = None;
        if self.palette_open || self.popup_line != self.line_before_cursor() {
            return false;
        }
        self.popup = found;
        self.settle(arrival);
        true
    }

    /// Tab without an open menu.
    pub fn ask_popup(&mut self) {
        self.look_up(Arrival::Asked);
    }

    /// The caret moved on its own, so the entries belong to another word.
    pub fn follow_caret(&mut self) {
        if !self.palette_open && self.popup_line != self.line_before_cursor() {
            self.popup_open = false;
            self.refresh_popup();
        }
    }

    /// List past commands, filtered by what was typed so far.
    pub fn open_history_search(&mut self) {
        self.history_search = true;
        self.palette_open = true;
        self.popup_open = true;
        self.popup_auto = false;
        self.palette_query = self.text.clone();
        self.refresh_palette();
    }

    /// Ask for one line of text in the palette's place.
    pub fn ask(&mut self, ask: Ask, text: String) {
        self.close_popup();
        self.asking = Some(ask);
        self.active = true;
        self.palette_open = true;
        self.palette_query = text;
        self.refresh_palette();
    }

    pub fn refresh_palette(&mut self) {
        if let Some(ask) = self.asking {
            self.popup = vec![(ask.about().to_string(), "none", String::new())];
            self.popup_open = true;
            self.popup_sel = 0;
            return;
        }
        let home = home_dir();
        self.popup = if self.history_search {
            history::search(&self.history, &self.palette_query)
                .into_iter()
                .map(|command| {
                    let about = history::describe(command, &home.to_string_lossy());
                    (command.clone(), "hist", about)
                })
                .collect()
        } else {
            let mut actions = palette_actions();
            let saved = |(name, command): (String, String)| {
                (format!("Saved: {name}"), "saved", command.replace('\n', " ↵ "))
            };
            actions.splice(0..0, saved::all().into_iter().map(saved));
            if self.tabs.len() > 1 {
                let named = |(i, name): (usize, &String)| {
                    (format!("Go to tab {}: {name}", i + 1), "tabs", String::new())
                };
                actions.extend(self.tabs.iter().enumerate().map(named));
            }
            find_actions(actions, &self.palette_query)
        };
        // The list never vanishes, or typing would seem to go nowhere.
        if self.popup.is_empty() {
            let what = if self.history_search { "command" } else { "action" };
            self.popup.push((format!("No matching {what}"), "none", String::new()));
        }
        self.popup_open = true;
        self.popup_sel = 0;
    }

    pub fn accept_popup(&mut self) {
        if let Some((cand, kind, _)) = self.popup.get(self.popup_sel).cloned() {
            self.snapshot();
            let cursor_byte = self
                .text
                .char_indices()
                .nth(self.cursor)
                .map(|(i, _)| i)
                .unwrap_or(self.text.len());
            let word = paths::last_word(&self.text[..cursor_byte]);
            // In the middle of a word, the entry replaces the rest of it too.
            let rest = &self.text[cursor_byte..];
            let rest = if word.text.is_empty() { rest } else { &rest[paths::word_end(rest)..] };
            let suffix = rest.to_string();
            self.text.truncate(word.start);
            let insertion = paths::insertion(&cand, kind, word.quote);
            // The completion brought its own closing quote, so drop the paired one.
            let suffix = match word.quote {
                Some(quote) if insertion.ends_with(quote) => {
                    suffix.strip_prefix(quote).map(str::to_string).unwrap_or(suffix)
                },
                _ => suffix,
            };
            self.text.push_str(&insertion);
            // Another word follows, but not in front of a closing bracket.
            if !cand.ends_with('/') && !suffix.starts_with([' ', '\t', '\n', ')', '}', ']', ';']) {
                self.text.push(' ');
            }
            self.cursor = self.text.chars().count();
            self.text.push_str(&suffix);
            self.sel_anchor = None;
        }
        self.popup_open = false;
        // Carry on into the folder which was just completed.
        self.popup_dismissed = false;
        let folder = self.line_before_cursor().ends_with('/');
        self.look_up(if folder { Arrival::Typed } else { Arrival::Quiet });
        if folder && !self.popup.is_empty() {
            self.popup_open = true;
            self.popup_auto = true;
        }
    }
}

pub(super) fn closer(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(open),
        _ => None,
    }
}

impl Default for CommandInput {
    fn default() -> Self {
        Self {
            active: true,
            text: String::new(),
            history: Vec::new(),
            hist_idx: None,
            popup: Vec::new(),
            ghost: Default::default(),
            popup_line: String::new(),
            lookup: None,
            next: None,
            run: None,
            popup_sel: 0,
            popup_open: false,
            popup_auto: false,
            popup_navigated: false,
            popup_dismissed: false,
            view_line: 0,
            shell_here: None,
            filling: false,
            palette_open: false,
            palette_query: String::new(),
            tabs: Vec::new(),
            asking: None,
            history_search: false,
            prompt_style: PromptStyle::preferred(),
            block_style: BlockStyle::preferred(),
            cursor: 0,
            sel_anchor: None,
            view_start: 0,
            view_held: None,
            mouse_dragging: false,
            text_col: 0,
            cwd: None,
            shell: Default::default(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            draft: None,
        }
    }
}

#[cfg(test)]
mod pairing_tests {
    use super::*;

    fn typed(keys: &str) -> CommandInput {
        let mut input = CommandInput::default();
        for c in keys.chars() {
            input.type_text(&c.to_string());
        }
        input
    }

    #[test]
    fn brackets_and_quotes_pair_up() {
        let input = typed("echo \"");
        assert_eq!((input.text.as_str(), input.cursor), ("echo \"\"", 6));
        assert_eq!(typed("echo \"a b\"").text, "echo \"a b\"");
        assert_eq!(typed("f ([{x}])").text, "f ([{x}])");
        assert_eq!(typed("don't").text, "don't");
        assert_eq!(typed("echo \\\"").text, "echo \\\"");

        let mut input = typed("echo (");
        input.backspace();
        assert_eq!(input.text, "echo ");

        // Nothing is closed in front of a word.
        let mut input = typed("abc");
        input.cursor = 0;
        input.type_text("(");
        assert_eq!(input.text, "(abc");

        // Pasted text stays as it is.
        let mut input = CommandInput::default();
        input.type_text("x=(");
        assert_eq!(input.text, "x=(");
    }
}
