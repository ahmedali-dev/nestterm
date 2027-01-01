//! Keys for the command being typed.

use winit::keyboard::{Key, ModifiersState, NamedKey};

use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::TermMode;

use crate::input::{ActionContext, Processor};

impl<T: EventListener, A: ActionContext<T>> Processor<T, A> {
    /// Editor shortcuts with Command.
    pub(super) fn editor_super_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        let handled = match key {
            Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                self.ctx.display().command_input.select_all();
                true
            },
            Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                if let Some(selected) = self.ctx.display().command_input.selected_text() {
                    self.ctx
                        .clipboard_mut()
                        .store(alacritty_terminal::term::ClipboardType::Clipboard, selected);
                    true
                } else {
                    false
                }
            },
            Key::Character(c) if c.eq_ignore_ascii_case("x") => {
                if let Some(selected) = self.ctx.display().command_input.selected_text() {
                    self.ctx
                        .clipboard_mut()
                        .store(alacritty_terminal::term::ClipboardType::Clipboard, selected);
                    self.ctx.display().command_input.delete_selection();
                    self.ctx.display().command_input.refresh_popup();
                    true
                } else {
                    false
                }
            },
            Key::Character(c) if c.eq_ignore_ascii_case("v") => {
                let pasted = self
                    .ctx
                    .clipboard_mut()
                    .load(alacritty_terminal::term::ClipboardType::Clipboard);
                if pasted.is_empty() {
                    false
                } else {
                    self.ctx.display().command_input.paste(&pasted);
                    true
                }
            },
            Key::Character(c) if c.eq_ignore_ascii_case("z") => {
                if mods.shift_key() {
                    self.ctx.display().command_input.redo();
                } else {
                    self.ctx.display().command_input.undo();
                }
                true
            },
            Key::Named(NamedKey::ArrowLeft) => {
                let ci = &mut self.ctx.display().command_input;
                if mods.shift_key() && ci.sel_anchor.is_none() {
                    ci.sel_anchor = Some(ci.cursor);
                }
                if !mods.shift_key() {
                    ci.sel_anchor = None;
                }
                ci.cursor = ci.line_start();
                true
            },
            Key::Named(NamedKey::ArrowRight) => {
                let ci = &mut self.ctx.display().command_input;
                if mods.shift_key() && ci.sel_anchor.is_none() {
                    ci.sel_anchor = Some(ci.cursor);
                }
                if !mods.shift_key() {
                    ci.sel_anchor = None;
                }
                ci.cursor = ci.line_end();
                true
            },
            _ => false,
        };
        if handled {
            self.ctx.display().command_input.follow_caret();
            self.ctx.display().pending_update.dirty = true;
            self.ctx.mark_dirty();
            return true;
        }
        false
    }

    /// A key while the shell waits for a command; `false` leaves it to others.
    pub(super) fn editor_key(
        &mut self,
        key: &Key,
        text: &str,
        mods: ModifiersState,
        mode: TermMode,
    ) -> bool {
        // Interrupt and end-of-file reach the shell from an empty input. With a
        // draft they edit it, as in the shell's own line editor.
        let empty = self.ctx.display().command_input.text.is_empty()
            && !self.ctx.display().command_input.palette_open;
        if mods.control_key()
            && !mods.shift_key()
            && empty
            && matches!(key, Key::Character(c) if ["c", "d"].iter().any(|k| c.eq_ignore_ascii_case(k)))
        {
            return false;
        }

        let mut handled = true;
        match key {
            Key::Named(NamedKey::Enter) => {
                if mods.shift_key() || mods.alt_key() {
                    self.ctx.display().command_input.insert_text("\n");
                } else if self.ctx.display().command_input.enter_accepts() {
                    self.ctx.display().command_input.accept_popup();
                } else if self.ctx.display().command_input.text.trim().is_empty()
                    && self.ctx.display().shell_integration_seen
                {
                    // Nothing to run, so no empty block either.
                } else if self.ctx.display().command_input.fill_fields() {
                    self.run_draft(mode);
                }
            },
            Key::Named(NamedKey::Escape) => {
                let ci = &mut self.ctx.display().command_input;
                if ci.popup_open {
                    ci.close_popup();
                } else if ci.selection_range().is_some() {
                    ci.sel_anchor = None;
                } else {
                    ci.clear();
                }
            },
            Key::Named(NamedKey::Backspace) => {
                if mods.alt_key() || mods.control_key() {
                    self.ctx.display().command_input.delete_part(false);
                } else {
                    self.ctx.display().command_input.backspace();
                }
            },
            Key::Named(NamedKey::Delete) => {
                if mods.alt_key() || mods.control_key() {
                    self.ctx.display().command_input.delete_part(true);
                } else {
                    self.ctx.display().command_input.delete_forward();
                }
            },
            Key::Named(NamedKey::ArrowUp) => {
                let ci = &mut self.ctx.display().command_input;
                if ci.popup_open && !ci.popup.is_empty() && !ci.popup_idle() {
                    ci.popup_step(false);
                } else if !ci.move_line(true, mods.shift_key()) {
                    ci.history_move(true);
                }
            },
            Key::Named(NamedKey::ArrowDown) => {
                let ci = &mut self.ctx.display().command_input;
                if ci.popup_open && !ci.popup.is_empty() {
                    ci.popup_step(true);
                } else if !ci.move_line(false, mods.shift_key()) {
                    ci.history_move(false);
                }
            },
            Key::Named(NamedKey::ArrowLeft) => {
                let ci = &mut self.ctx.display().command_input;
                if mods.alt_key() || mods.control_key() {
                    ci.move_word(false, mods.shift_key());
                } else {
                    if mods.shift_key() && ci.sel_anchor.is_none() {
                        ci.sel_anchor = Some(ci.cursor);
                    }
                    if mods.shift_key() {
                        ci.cursor = ci.cursor.saturating_sub(1);
                    } else if let Some((a, _)) = ci.selection_range() {
                        ci.cursor = a;
                        ci.sel_anchor = None;
                    } else {
                        ci.cursor = ci.cursor.saturating_sub(1);
                    }
                }
            },
            Key::Named(NamedKey::ArrowRight) => {
                let ci = &mut self.ctx.display().command_input;
                let at_end = ci.cursor == ci.text.chars().count();
                if (mods.alt_key() || mods.control_key())
                    && !mods.shift_key()
                    && at_end
                    && ci.accept_word()
                {
                } else if mods.alt_key() || mods.control_key() {
                    ci.move_word(true, mods.shift_key());
                } else if mods.shift_key() {
                    if ci.sel_anchor.is_none() {
                        ci.sel_anchor = Some(ci.cursor);
                    }
                    ci.cursor = (ci.cursor + 1).min(ci.text.chars().count());
                } else if let Some((_, b)) = ci.selection_range() {
                    ci.cursor = b;
                    ci.sel_anchor = None;
                } else if ci.cursor < ci.text.chars().count() {
                    ci.cursor += 1;
                } else if let Some(ghost) = ci.suggestion() {
                    ci.insert_text(&ghost);
                }
            },
            Key::Named(NamedKey::Home) => {
                let ci = &mut self.ctx.display().command_input;
                if mods.shift_key() && ci.sel_anchor.is_none() {
                    ci.sel_anchor = Some(ci.cursor);
                }
                if !mods.shift_key() {
                    ci.sel_anchor = None;
                }
                ci.cursor = ci.line_start();
            },
            Key::Named(NamedKey::End) => {
                let ci = &mut self.ctx.display().command_input;
                if mods.shift_key() && ci.sel_anchor.is_none() {
                    ci.sel_anchor = Some(ci.cursor);
                }
                if !mods.shift_key() {
                    ci.sel_anchor = None;
                }
                ci.cursor = ci.line_end();
            },
            Key::Named(NamedKey::Tab) => {
                let ci = &mut self.ctx.display().command_input;
                if ci.tab_accepts() && mods.shift_key() {
                    ci.popup_step(false);
                } else if ci.tab_accepts() {
                    ci.accept_popup();
                } else if ci.filling && ci.next_field() {
                    // On to the next part of a saved command.
                } else {
                    ci.ask_popup();
                }
            },
            _ => {
                if mods.control_key() && !mods.alt_key() {
                    handled = self.editor_ctrl_key(key, mods, empty);
                } else if mods.alt_key() {
                    handled = self.editor_alt_key(key, mods);
                } else if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                    self.ctx.display().command_input.type_text(text);
                } else {
                    handled = false;
                }
            },
        }
        if !handled {
            return false;
        }
        // The caret stays lit while typing instead of blinking on.
        self.ctx.on_typing_start();
        let ci = &mut self.ctx.display().command_input;
        ci.cursor = ci.cursor.min(ci.text.chars().count());
        ci.follow_caret();
        if ci.popup.is_empty() {
            ci.popup_open = false;
        }
        self.ctx.display().pending_update.dirty = true;
        self.ctx.mark_dirty();
        true
    }

    /// Hand the typed command to the shell.
    fn run_draft(&mut self, mode: TermMode) {
            let cmd = {
                let ci = &mut self.ctx.display().command_input;
                let cmd = std::mem::take(&mut ci.text);
                if !cmd.trim().is_empty()
                    && !cmd.starts_with(' ')
                    && ci.history.last() != Some(&cmd)
                {
                    ci.history.push(cmd.clone());
                    crate::display::history::append(&cmd);
                    let extra = ci.history.len().saturating_sub(3000);
                    ci.history.drain(..extra);
                }
                ci.cursor = 0;
                ci.filling = false;
                ci.sel_anchor = None;
                ci.view_start = 0;
                ci.view_line = 0;
                ci.close_popup();
                ci.hist_idx = None;
                ci.refresh_popup();
                cmd
            };
            self.ctx.display().begin_command_block(cmd.clone());
            if self.ctx.display().shell_integration_seen {
                self.ctx.display().shell_at_prompt = false;
            }
            self.ctx.on_terminal_input_start();
            // Text typed while the last command ran is waiting in
            // the shell, which would put it in front of this one.
            let leftover = self.ctx.open_block();
            // Bracketed paste makes the shell take several lines as
            // one command instead of running them one by one.
            let bytes = if !cmd.contains('\n') {
                format!("{cmd}\r")
            } else if mode.contains(TermMode::BRACKETED_PASTE) {
                format!("\x1b[200~{cmd}\x1b[201~\r")
            } else {
                format!("{}\r", cmd.replace('\n', "\r"))
            };
            let clear = if leftover { "\x15" } else { "" };
            self.ctx.write_to_pty(format!("{clear}{bytes}").into_bytes());
    }

    fn editor_ctrl_key(&mut self, key: &Key, mods: ModifiersState, empty: bool) -> bool {
        match key {
            Key::Character(c) if c.eq_ignore_ascii_case("a") => {
                self.ctx.display().command_input.select_all();
            },
            Key::Character(c)
                if c.eq_ignore_ascii_case("c") || c.eq_ignore_ascii_case("x") =>
            {
                let ci = &mut self.ctx.display().command_input;
                match ci.selected_text() {
                    Some(selected) => {
                        if c.eq_ignore_ascii_case("x") {
                            ci.delete_selection();
                            ci.refresh_popup();
                        }
                        self.ctx.clipboard_mut().store(
                            alacritty_terminal::term::ClipboardType::Clipboard,
                            selected,
                        );
                    },
                    // Ctrl+C drops the draft; undo brings it back.
                    None if c.eq_ignore_ascii_case("c") && !empty => ci.clear(),
                    None => return false,
                }
            },
            Key::Character(c) if c.eq_ignore_ascii_case("d") => {
                self.ctx.display().command_input.delete_forward();
            },
            // H and J, as P and N, go up and down the menu. Without
            // one they are what they are in a shell.
            Key::Character(c)
                if !mods.shift_key()
                    && ["h", "j", "p", "n"]
                        .iter()
                        .any(|k| c.eq_ignore_ascii_case(k)) =>
            {
                let ci = &mut self.ctx.display().command_input;
                let open = ci.popup_open && !ci.popup.is_empty();
                match c.to_ascii_lowercase().as_str() {
                    "h" | "p" if open => ci.popup_step(false),
                    "j" | "n" if open => ci.popup_step(true),
                    "h" => ci.backspace(),
                    "j" => ci.ask_popup(),
                    "p" => ci.history_move(true),
                    _ => ci.history_move(false),
                }
            },
            Key::Character(c) if c.eq_ignore_ascii_case("z") => {
                let ci = &mut self.ctx.display().command_input;
                if mods.shift_key() { ci.redo() } else { ci.undo() }
            },
            Key::Character(c)
                if c.eq_ignore_ascii_case("y") && !mods.shift_key() =>
            {
                self.ctx.display().command_input.redo();
            },
            Key::Character(c) if c.eq_ignore_ascii_case("e") => {
                let ci = &mut self.ctx.display().command_input;
                ci.sel_anchor = None;
                ci.cursor = ci.line_end();
            },
            Key::Character(c) if c.eq_ignore_ascii_case("u") => {
                self.ctx.display().command_input.clear();
            },
            Key::Character(c) if c.eq_ignore_ascii_case("k") => {
                self.ctx.display().command_input.delete_to_line_end();
            },
            Key::Character(c) if c.eq_ignore_ascii_case("w") => {
                self.ctx.display().command_input.delete_word(false);
            },
            Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                self.ctx.display().command_input.open_history_search();
            },
            Key::Character(c) if c.eq_ignore_ascii_case("l") => {
                // Clear terminal but keep the draft.
                if self.ctx.display().shell_integration_seen
                    && self.ctx.display().shell_at_prompt
                {
                    self.ctx.clear_at_prompt();
                } else {
                    self.ctx.write_to_pty(b"\x0c".to_vec());
                }
            },
            _ => return false,
        }
        true
    }

    fn editor_alt_key(&mut self, key: &Key, mods: ModifiersState) -> bool {
        match key {
            Key::Character(c) if c.eq_ignore_ascii_case("b") => {
                self.ctx.display().command_input.move_word(false, mods.shift_key());
            },
            Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                self.ctx.display().command_input.move_word(true, mods.shift_key());
            },
            Key::Character(c) if c.eq_ignore_ascii_case("d") => {
                self.ctx.display().command_input.delete_word(true);
            },
            _ => return false,
        }
        true
    }
}
