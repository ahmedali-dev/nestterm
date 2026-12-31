use std::borrow::Cow;

use winit::event::{ElementState, KeyEvent};
#[cfg(target_os = "macos")]
use winit::keyboard::ModifiersKeyState;
use winit::keyboard::{Key, KeyLocation, ModifiersState, NamedKey};
#[cfg(target_os = "macos")]
use winit::platform::macos::OptionAsAlt;

use alacritty_terminal::event::EventListener;
use alacritty_terminal::term::TermMode;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

use crate::config::{Action, BindingKey, BindingMode, KeyBinding};
use crate::display::settings_panel::{PanelInput, PanelKey};
use crate::display::tabs::TabRequest;
use crate::display::window::ImeInhibitor;
use crate::event::TYPING_SEARCH_DELAY;
use crate::input::{ActionContext, Execute, Processor};
use crate::scheduler::{TimerId, Topic};

impl<T: EventListener, A: ActionContext<T>> Processor<T, A> {
    /// Process key input.
    pub fn key_input(&mut self, key: KeyEvent) {
        // IME input will be applied on commit and shouldn't trigger key bindings.
        if self.ctx.display().ime.preedit().is_some() {
            return;
        }

        let mode = *self.ctx.terminal().mode();
        let mods = self.ctx.modifiers().state();

        if key.state == ElementState::Released {
            if self.ctx.inline_search_state().char_pending {
                self.ctx.window().set_ime_inhibitor(ImeInhibitor::VI, false);
            }
            self.key_release(key, mode, mods);
            return;
        }

        let text = key.text_with_all_modifiers().unwrap_or_default();

        // All key bindings are disabled while a hint is being selected.
        if self.ctx.display().hint_state.active() {
            for character in text.chars() {
                self.ctx.hint_input(character);
            }
            return;
        }

        // First key after inline search is captured.
        let inline_state = self.ctx.inline_search_state();
        if inline_state.char_pending {
            self.ctx.inline_search_input(text);
            return;
        }

        // The list of shells takes the arrows, Enter and Escape.
        if self.ctx.display().shell_menu.is_some() {
            let display = self.ctx.display();
            match key.logical_key {
                Key::Named(named @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                    if let Some(menu) = &mut display.shell_menu {
                        menu.step(named == NamedKey::ArrowDown);
                    }
                },
                Key::Named(NamedKey::Enter) => {
                    let index = display.shell_menu.as_ref().map_or(0, |menu| menu.selected);
                    display.tab_request = Some(TabRequest::NewWith(index));
                },
                Key::Named(NamedKey::Escape) => display.shell_menu = None,
                _ => return,
            }
            self.ctx.mark_dirty();
            return;
        }

        // Typing lets a picked block go; shortcuts such as Copy keep it.
        let typing = match &key.logical_key {
            Key::Character(_) => !mods.control_key() && !mods.super_key(),
            Key::Named(named) => matches!(
                named,
                NamedKey::Escape | NamedKey::Enter | NamedKey::Backspace | NamedKey::Space
            ),
            _ => false,
        };
        if typing
            && self.ctx.clear_block_selection()
            && key.logical_key == Key::Named(NamedKey::Escape)
        {
            return;
        }

        // Cmd+, or Ctrl+Shift+, opens the settings.
        if matches!(&key.logical_key, Key::Character(c) if c == "," || c == "<")
            && (mods.super_key() || (mods.control_key() && mods.shift_key()))
        {
            self.ctx.display().tab_request = Some(TabRequest::Settings);
            self.ctx.mark_dirty();
            return;
        }

        // The question about closing takes the keyboard until answered.
        if self.ctx.display().close_prompt.is_some() {
            let answer = match &key.logical_key {
                Key::Named(NamedKey::Enter) => Some(TabRequest::ConfirmClose),
                Key::Named(NamedKey::Escape) => Some(TabRequest::KeepOpen),
                key => tab_shortcut(key, mods),
            };
            if let Some(answer) = answer {
                self.ctx.display().tab_request = Some(answer);
                self.ctx.mark_dirty();
            }
            return;
        }

        if let Some(request) = tab_shortcut(&key.logical_key, mods) {
            self.ctx.display().tab_request = Some(request);
            self.ctx.mark_dirty();
            return;
        }

        // The open panel takes plain keys; shortcuts such as paste still work.
        if self.ctx.settings_open() && !mods.super_key() && !(mods.control_key() && mods.shift_key())
        {
            let panel_key = match &key.logical_key {
                Key::Named(NamedKey::ArrowUp) => Some(PanelKey::Up),
                Key::Named(NamedKey::ArrowDown) => Some(PanelKey::Down),
                Key::Named(NamedKey::ArrowLeft) => Some(PanelKey::Left),
                Key::Named(NamedKey::ArrowRight) => Some(PanelKey::Right),
                Key::Named(NamedKey::Tab) if !mods.control_key() => Some(PanelKey::Tab),
                Key::Named(NamedKey::Enter) => Some(PanelKey::Enter),
                Key::Named(NamedKey::Escape) => Some(PanelKey::Escape),
                Key::Named(NamedKey::Backspace) => Some(PanelKey::Backspace),
                Key::Named(NamedKey::Delete) => Some(PanelKey::Delete),
                _ if !text.is_empty() && !mods.control_key() => Some(PanelKey::Text(text.into())),
                _ => None,
            };
            if let Some(panel_key) = panel_key {
                self.ctx.settings_input(PanelInput::Key(panel_key));
            }
            return;
        }

        // NestTerm command input bar toggle: Cmd+I / Ctrl+Shift+I.
        if matches!(&key.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("i"))
            && (mods.super_key() || (mods.control_key() && mods.shift_key()))
        {
            let ci = &mut self.ctx.display().command_input;
            ci.active = !ci.active;
            self.ctx.display().pending_update.dirty = true;
            self.ctx.mark_dirty();
            return;
        }

        if matches!(&key.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("p"))
            && (mods.super_key() || (mods.control_key() && mods.shift_key()))
        {
            let ci = &mut self.ctx.display().command_input;
            ci.active = true;
            ci.palette_open = !ci.palette_open || ci.history_search;
            ci.history_search = false;
            ci.popup_open = ci.palette_open;
            ci.palette_query.clear();
            if ci.palette_open {
                ci.refresh_palette();
            }
            self.ctx.display().pending_update.dirty = true;
            self.ctx.mark_dirty();
            return;
        }

        // Capture only at a verified shell prompt. Without integration the
        // terminal is classic raw PTY, so password prompts never enter the
        // editor or its history.
        let editor_capturing = self.ctx.display().command_input.active
            && self.ctx.display().shell_integration_seen
            && self.ctx.display().shell_at_prompt
            && !mode.contains(TermMode::ALT_SCREEN)
            && !mode.contains(TermMode::VI)
            && !self.ctx.search_active();

        // Editor shortcuts with Command (macOS) / Ctrl+Shift where applicable.
        if editor_capturing && mods.super_key() {
            let handled = match &key.logical_key {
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
                return;
            }
        }

        // Interrupt and end-of-file reach the shell from an empty input. With a
        // draft they edit it, as in the shell's own line editor.
        let empty = self.ctx.display().command_input.text.is_empty()
            && !self.ctx.display().command_input.palette_open;
        let ctrl_passthrough = mods.control_key()
            && !mods.shift_key()
            && empty
            && matches!(&key.logical_key, Key::Character(c)
                if ["c", "d"].iter().any(|k| c.eq_ignore_ascii_case(k)));

        // The palette and the history search have a line of their own.
        if self.ctx.display().command_input.palette_open
            && !self.ctx.search_active()
            && self.palette_key(&key.logical_key, text, mods)
        {
            self.ctx.display().pending_update.dirty = true;
            self.ctx.mark_dirty();
            return;
        }

        if editor_capturing && !ctrl_passthrough && !mods.super_key() {
            let mut handled = true;
            match &key.logical_key {
                Key::Named(NamedKey::Enter) => {
                    if mods.shift_key() || mods.alt_key() {
                        self.ctx.display().command_input.insert_text("\n");
                    } else if self.ctx.display().command_input.enter_accepts() {
                        self.ctx.display().command_input.accept_popup();
                    } else if self.ctx.display().command_input.text.trim().is_empty()
                        && self.ctx.display().shell_integration_seen
                    {
                        // Nothing to run, so no empty block either.
                    } else {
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
                    } else {
                        ci.ask_popup();
                    }
                },
                _ => {
                    if mods.control_key() && !mods.alt_key() {
                        match &key.logical_key {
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
                                    None => handled = false,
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
                            _ => handled = false,
                        }
                    } else if mods.alt_key() {
                        match &key.logical_key {
                            Key::Character(c) if c.eq_ignore_ascii_case("b") => {
                                self.ctx.display().command_input.move_word(false, mods.shift_key());
                            },
                            Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                                self.ctx.display().command_input.move_word(true, mods.shift_key());
                            },
                            Key::Character(c) if c.eq_ignore_ascii_case("d") => {
                                self.ctx.display().command_input.delete_word(true);
                            },
                            _ => handled = false,
                        }
                    } else if !text.is_empty() && !text.chars().any(|c| c.is_control()) {
                        self.ctx.display().command_input.type_text(text);
                    } else {
                        handled = false;
                    }
                },
            }
            if handled {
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
                return;
            }
        }

        // Reset search delay when the user is still typing.
        self.reset_search_delay();

        // Key bindings suppress the character input.
        if self.process_key_bindings(&key) {
            return;
        }

        if self.ctx.search_active() {
            for character in text.chars() {
                self.ctx.search_input(character);
            }

            return;
        }

        // Vi mode on its own doesn't have any input, the search input was done before.
        if mode.contains(TermMode::VI) {
            return;
        }

        // Mask `Alt` modifier from input when we won't send esc.
        let mods = if self.alt_send_esc(&key, text) { mods } else { mods & !ModifiersState::ALT };

        let build_key_sequence = Self::should_build_sequence(&key, text, mode, mods);
        let is_modifier_key = Self::is_modifier_key(&key);

        let bytes = if build_key_sequence {
            build_sequence(key, mods, mode)
        } else {
            let mut bytes = Vec::with_capacity(text.len() + 1);
            if mods.alt_key() {
                bytes.push(b'\x1b');
            }

            bytes.extend_from_slice(text.as_bytes());
            bytes
        };

        // Write only if we have something to write.
        if !bytes.is_empty() {
            // Don't clear selection/scroll down when writing escaped modifier keys.
            if !is_modifier_key {
                self.ctx.on_terminal_input_start();
            }
            // Typing straight at the shell, with the command input turned off.
            if !self.ctx.display().command_input.active
                && self.ctx.display().shell_at_prompt
                && bytes.first().is_some_and(|byte| !byte.is_ascii_control())
            {
                self.ctx.open_block();
            }
            self.ctx.write_to_pty(bytes);
        }
    }

    /// A key for the palette or history search; `false` leaves it to others.
    fn palette_key(&mut self, key: &Key, text: &str, mods: ModifiersState) -> bool {
        let ctrl = mods.control_key() && !mods.shift_key();
        let ci = &mut self.ctx.display().command_input;
        let letter = |c: &str| matches!(key, Key::Character(k) if k.eq_ignore_ascii_case(c));
        match key {
            Key::Named(NamedKey::Enter) => {
                let picked = ci.popup.get(ci.popup_sel).cloned();
                if let Some((action, ..)) = picked.filter(|entry| entry.1 != "none") {
                    crate::input::run_palette_action(&mut self.ctx, &action);
                }
            },
            Key::Named(NamedKey::Escape) => ci.close_popup(),
            Key::Named(NamedKey::ArrowUp) => ci.popup_step(false),
            Key::Named(NamedKey::ArrowDown) => ci.popup_step(true),
            Key::Named(NamedKey::Tab) => ci.popup_step(!mods.shift_key()),
            Key::Named(NamedKey::PageUp) => ci.popup_sel = ci.popup_sel.saturating_sub(8),
            Key::Named(NamedKey::PageDown) => {
                ci.popup_sel = (ci.popup_sel + 8).min(ci.popup.len().saturating_sub(1));
            },
            Key::Named(NamedKey::Backspace) => {
                if mods.control_key() || mods.alt_key() {
                    let kept = ci.palette_query.trim_end();
                    let end = kept.rfind(' ').map_or(0, |at| at + 1);
                    ci.palette_query.truncate(end);
                } else {
                    ci.palette_query.pop();
                }
                ci.refresh_palette();
            },
            _ if ctrl && letter("r") && ci.history_search => ci.popup_step(true),
            _ if ctrl && letter("r") => {
                ci.close_popup();
                ci.open_history_search();
            },
            _ if ctrl && (letter("h") || letter("p")) => ci.popup_step(false),
            _ if ctrl && (letter("j") || letter("n")) => ci.popup_step(true),
            _ if ctrl && letter("c") => ci.close_popup(),
            _ if ctrl && (letter("u") || letter("w")) => {
                ci.palette_query.clear();
                ci.refresh_palette();
            },
            // Shortcuts such as paste and copy.
            _ if mods.control_key() || mods.super_key() || mods.alt_key() => return false,
            _ if !text.is_empty() && !text.chars().any(char::is_control) => {
                ci.palette_query.push_str(text);
                ci.refresh_palette();
            },
            _ => (),
        }
        true
    }

    fn alt_send_esc(&mut self, key: &KeyEvent, text: &str) -> bool {
        #[cfg(not(target_os = "macos"))]
        let alt_send_esc = self.ctx.modifiers().state().alt_key();

        #[cfg(target_os = "macos")]
        let alt_send_esc = {
            let option_as_alt = self.ctx.config().window.option_as_alt();
            self.ctx.modifiers().state().alt_key()
                && (option_as_alt == OptionAsAlt::Both
                    || (option_as_alt == OptionAsAlt::OnlyLeft
                        && self.ctx.modifiers().lalt_state() == ModifiersKeyState::Pressed)
                    || (option_as_alt == OptionAsAlt::OnlyRight
                        && self.ctx.modifiers().ralt_state() == ModifiersKeyState::Pressed))
        };

        match key.logical_key {
            Key::Named(named) => {
                if named.to_text().is_some() {
                    alt_send_esc
                } else {
                    // Treat `Alt` as modifier for named keys without text, like ArrowUp.
                    self.ctx.modifiers().state().alt_key()
                }
            },
            _ => alt_send_esc && text.chars().count() == 1,
        }
    }

    fn is_modifier_key(key: &KeyEvent) -> bool {
        matches!(
            key.logical_key.as_ref(),
            Key::Named(NamedKey::Shift)
                | Key::Named(NamedKey::Control)
                | Key::Named(NamedKey::Alt)
                | Key::Named(NamedKey::Super)
        )
    }

    /// Check whether we should try to build escape sequence for the [`KeyEvent`].
    fn should_build_sequence(
        key: &KeyEvent,
        text: &str,
        mode: TermMode,
        mods: ModifiersState,
    ) -> bool {
        if mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) {
            return true;
        }

        let disambiguate = mode.contains(TermMode::DISAMBIGUATE_ESC_CODES)
            && (key.logical_key == Key::Named(NamedKey::Escape)
                || key.location == KeyLocation::Numpad
                || (!mods.is_empty()
                    && (mods != ModifiersState::SHIFT
                        || matches!(
                            key.logical_key,
                            Key::Named(NamedKey::Tab)
                                | Key::Named(NamedKey::Enter)
                                | Key::Named(NamedKey::Backspace)
                        ))));

        match key.logical_key {
            _ if disambiguate => true,
            // Exclude all the named keys unless they have textual representation.
            Key::Named(named) => named.to_text().is_none(),
            _ => text.is_empty(),
        }
    }

    /// Attempt to find a binding and execute its action.
    ///
    /// The provided mode, mods, and key must match what is allowed by a binding
    /// for its action to be executed.
    fn process_key_bindings(&mut self, key: &KeyEvent) -> bool {
        let mode = BindingMode::new(self.ctx.terminal().mode(), self.ctx.search_active());
        let mods = self.ctx.modifiers().state();

        // Don't suppress char if no bindings were triggered.
        let mut suppress_chars = None;

        // We don't want the key without modifier, because it means something else most of
        // the time. However what we want is to manually lowercase the character to account
        // for both small and capital letters on regular characters at the same time.
        let logical_key = if let Key::Character(ch) = key.logical_key.as_ref() {
            // Match `Alt` bindings without `Alt` being applied, otherwise they use the
            // composed chars, which are not intuitive to bind.
            //
            // On Windows, the `Ctrl + Alt` mangles `logical_key` to unidentified values, thus
            // preventing them from being used in bindings
            //
            // For more see https://github.com/rust-windowing/winit/issues/2945.
            if (cfg!(target_os = "macos") || (cfg!(windows) && mods.control_key()))
                && mods.alt_key()
            {
                key.key_without_modifiers()
            } else {
                Key::Character(ch.to_lowercase().into())
            }
        } else {
            key.logical_key.clone()
        };

        // Ctrl+C bound to copying still interrupts while nothing is selected.
        let interrupts = mods == ModifiersState::CONTROL
            && matches!(&logical_key, Key::Character(c) if c == "c")
            && self.ctx.selection_is_empty();

        // Get the action of a key binding.
        let mut binding_action = |binding: &KeyBinding| {
            if interrupts && binding.action == Action::Copy {
                return None;
            }
            let key = match (&binding.trigger, &logical_key) {
                (BindingKey::Scancode(_), _) => BindingKey::Scancode(key.physical_key),
                (_, code) => {
                    BindingKey::Keycode { key: code.clone(), location: key.location.into() }
                },
            };

            if binding.is_triggered_by(mode, mods, &key) {
                // Pass through the key if any of the bindings has the `ReceiveChar` action.
                *suppress_chars.get_or_insert(true) &= binding.action != Action::ReceiveChar;

                // Binding was triggered; run the action.
                Some(binding.action.clone())
            } else {
                None
            }
        };

        // Trigger matching key bindings.
        for i in 0..self.ctx.config().key_bindings().len() {
            let binding = &self.ctx.config().key_bindings()[i];
            if let Some(action) = binding_action(binding) {
                action.execute(&mut self.ctx);
            }
        }

        // Trigger key bindings for hints.
        for i in 0..self.ctx.config().hints.enabled.len() {
            let hint = &self.ctx.config().hints.enabled[i];
            let binding = match hint.binding.as_ref() {
                Some(binding) => binding.key_binding(hint),
                None => continue,
            };

            if let Some(action) = binding_action(binding) {
                action.execute(&mut self.ctx);
            }
        }

        suppress_chars.unwrap_or(false)
    }

    /// Handle key release.
    fn key_release(&mut self, key: KeyEvent, mode: TermMode, mods: ModifiersState) {
        if !mode.contains(TermMode::REPORT_EVENT_TYPES)
            || mode.contains(TermMode::VI)
            || self.ctx.search_active()
            || self.ctx.display().hint_state.active()
        {
            return;
        }

        // Mask `Alt` modifier from input when we won't send esc.
        let text = key.text_with_all_modifiers().unwrap_or_default();
        let mods = if self.alt_send_esc(&key, text) { mods } else { mods & !ModifiersState::ALT };

        let bytes = match key.logical_key.as_ref() {
            Key::Named(NamedKey::Enter)
            | Key::Named(NamedKey::Tab)
            | Key::Named(NamedKey::Backspace)
                if !mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) =>
            {
                return;
            },
            _ => build_sequence(key, mods, mode),
        };

        self.ctx.write_to_pty(bytes);
    }

    /// Reset search delay.
    fn reset_search_delay(&mut self) {
        if self.ctx.search_active() {
            let timer_id = TimerId::new(Topic::DelayedSearch, self.ctx.window().id());
            let scheduler = self.ctx.scheduler_mut();
            if let Some(timer) = scheduler.unschedule(timer_id) {
                scheduler.schedule(timer.event, TYPING_SEARCH_DELAY, false, timer.id);
            }
        }
    }
}

/// Build a key's keyboard escape sequence based on the given `key`, `mods`, and `mode`.
///
/// The key sequences for `APP_KEYPAD` and alike are handled inside the bindings.
#[inline(never)]
fn build_sequence(key: KeyEvent, mods: ModifiersState, mode: TermMode) -> Vec<u8> {
    let mut modifiers = mods.into();

    let kitty_seq = mode.intersects(
        TermMode::REPORT_ALL_KEYS_AS_ESC
            | TermMode::DISAMBIGUATE_ESC_CODES
            | TermMode::REPORT_EVENT_TYPES,
    );

    let kitty_encode_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    // The default parameter is 1, so we can omit it.
    let kitty_event_type = mode.contains(TermMode::REPORT_EVENT_TYPES)
        && (key.repeat || key.state == ElementState::Released);

    let context =
        SequenceBuilder { mode, modifiers, kitty_seq, kitty_encode_all, kitty_event_type };

    let associated_text = key.text_with_all_modifiers().filter(|text| {
        mode.contains(TermMode::REPORT_ASSOCIATED_TEXT)
            && key.state != ElementState::Released
            && !text.is_empty()
            && !is_control_character(text)
    });

    let sequence_base = context
        .try_build_numpad(&key)
        .or_else(|| context.try_build_named_kitty(&key))
        .or_else(|| context.try_build_named_normal(&key, associated_text.is_some()))
        .or_else(|| context.try_build_control_char_or_mod(&key, &mut modifiers))
        .or_else(|| context.try_build_textual(&key, associated_text));

    let (payload, terminator) = match sequence_base {
        Some(SequenceBase { payload, terminator }) => (payload, terminator),
        _ => return Vec::new(),
    };

    let mut payload = format!("\x1b[{payload}");

    // Add modifiers information.
    if kitty_event_type || !modifiers.is_empty() || associated_text.is_some() {
        payload.push_str(&format!(";{}", modifiers.encode_esc_sequence()));
    }

    // Push event type.
    if kitty_event_type {
        payload.push(':');
        let event_type = match key.state {
            _ if key.repeat => '2',
            ElementState::Pressed => '1',
            ElementState::Released => '3',
        };
        payload.push(event_type);
    }

    if let Some(text) = associated_text {
        let mut codepoints = text.chars().map(u32::from);
        if let Some(codepoint) = codepoints.next() {
            payload.push_str(&format!(";{codepoint}"));
        }
        for codepoint in codepoints {
            payload.push_str(&format!(":{codepoint}"));
        }
    }

    payload.push(terminator.encode_esc_sequence());

    payload.into_bytes()
}

/// Helper to build escape sequence payloads from [`KeyEvent`].
pub struct SequenceBuilder {
    mode: TermMode,
    /// The emitted sequence should follow the kitty keyboard protocol.
    kitty_seq: bool,
    /// Encode all the keys according to the protocol.
    kitty_encode_all: bool,
    /// Report event types.
    kitty_event_type: bool,
    modifiers: SequenceModifiers,
}

impl SequenceBuilder {
    /// Try building sequence from the event's emitting text.
    fn try_build_textual(
        &self,
        key: &KeyEvent,
        associated_text: Option<&str>,
    ) -> Option<SequenceBase> {
        let character = match key.logical_key.as_ref() {
            Key::Character(character) if self.kitty_seq => character,
            _ => return None,
        };

        if character.chars().count() == 1 {
            let shift = self.modifiers.contains(SequenceModifiers::SHIFT);

            let ch = character.chars().next().unwrap();
            let unshifted_ch = if shift { ch.to_lowercase().next().unwrap() } else { ch };

            let alternate_key_code = u32::from(ch);
            let mut unicode_key_code = u32::from(unshifted_ch);

            // Try to get the base for keys which change based on modifier, like `1` for `!`.
            //
            // However it should only be performed when `SHIFT` is pressed.
            if shift && alternate_key_code == unicode_key_code {
                if let Key::Character(unmodded) = key.key_without_modifiers().as_ref() {
                    unicode_key_code = u32::from(unmodded.chars().next().unwrap_or(unshifted_ch));
                }
            }

            // NOTE: Base layouts are ignored, since winit doesn't expose this information
            // yet.
            let payload = if self.mode.contains(TermMode::REPORT_ALTERNATE_KEYS)
                && alternate_key_code != unicode_key_code
            {
                format!("{unicode_key_code}:{alternate_key_code}")
            } else {
                unicode_key_code.to_string()
            };

            Some(SequenceBase::new(payload.into(), SequenceTerminator::Kitty))
        } else if self.kitty_encode_all && associated_text.is_some() {
            // Fallback when need to report text, but we don't have any key associated with this
            // text.
            Some(SequenceBase::new("0".into(), SequenceTerminator::Kitty))
        } else {
            None
        }
    }

    /// Try building from numpad key.
    ///
    /// `None` is returned when the key is neither known nor numpad.
    fn try_build_numpad(&self, key: &KeyEvent) -> Option<SequenceBase> {
        if !self.kitty_seq || key.location != KeyLocation::Numpad {
            return None;
        }

        let base = match key.logical_key.as_ref() {
            Key::Character("0") => "57399",
            Key::Character("1") => "57400",
            Key::Character("2") => "57401",
            Key::Character("3") => "57402",
            Key::Character("4") => "57403",
            Key::Character("5") => "57404",
            Key::Character("6") => "57405",
            Key::Character("7") => "57406",
            Key::Character("8") => "57407",
            Key::Character("9") => "57408",
            Key::Character(".") => "57409",
            Key::Character("/") => "57410",
            Key::Character("*") => "57411",
            Key::Character("-") => "57412",
            Key::Character("+") => "57413",
            Key::Character("=") => "57415",
            Key::Named(named) => match named {
                NamedKey::Enter => "57414",
                NamedKey::ArrowLeft => "57417",
                NamedKey::ArrowRight => "57418",
                NamedKey::ArrowUp => "57419",
                NamedKey::ArrowDown => "57420",
                NamedKey::PageUp => "57421",
                NamedKey::PageDown => "57422",
                NamedKey::Home => "57423",
                NamedKey::End => "57424",
                NamedKey::Insert => "57425",
                NamedKey::Delete => "57426",
                _ => return None,
            },
            _ => return None,
        };

        Some(SequenceBase::new(base.into(), SequenceTerminator::Kitty))
    }

    /// Try building from [`NamedKey`] using the kitty keyboard protocol encoding
    /// for functional keys.
    fn try_build_named_kitty(&self, key: &KeyEvent) -> Option<SequenceBase> {
        let named = match key.logical_key {
            Key::Named(named) if self.kitty_seq => named,
            _ => return None,
        };

        let (base, terminator) = match named {
            // F3 in kitty protocol diverges from alacritty's terminfo.
            NamedKey::F3 => ("13", SequenceTerminator::Normal('~')),
            NamedKey::F13 => ("57376", SequenceTerminator::Kitty),
            NamedKey::F14 => ("57377", SequenceTerminator::Kitty),
            NamedKey::F15 => ("57378", SequenceTerminator::Kitty),
            NamedKey::F16 => ("57379", SequenceTerminator::Kitty),
            NamedKey::F17 => ("57380", SequenceTerminator::Kitty),
            NamedKey::F18 => ("57381", SequenceTerminator::Kitty),
            NamedKey::F19 => ("57382", SequenceTerminator::Kitty),
            NamedKey::F20 => ("57383", SequenceTerminator::Kitty),
            NamedKey::F21 => ("57384", SequenceTerminator::Kitty),
            NamedKey::F22 => ("57385", SequenceTerminator::Kitty),
            NamedKey::F23 => ("57386", SequenceTerminator::Kitty),
            NamedKey::F24 => ("57387", SequenceTerminator::Kitty),
            NamedKey::F25 => ("57388", SequenceTerminator::Kitty),
            NamedKey::F26 => ("57389", SequenceTerminator::Kitty),
            NamedKey::F27 => ("57390", SequenceTerminator::Kitty),
            NamedKey::F28 => ("57391", SequenceTerminator::Kitty),
            NamedKey::F29 => ("57392", SequenceTerminator::Kitty),
            NamedKey::F30 => ("57393", SequenceTerminator::Kitty),
            NamedKey::F31 => ("57394", SequenceTerminator::Kitty),
            NamedKey::F32 => ("57395", SequenceTerminator::Kitty),
            NamedKey::F33 => ("57396", SequenceTerminator::Kitty),
            NamedKey::F34 => ("57397", SequenceTerminator::Kitty),
            NamedKey::F35 => ("57398", SequenceTerminator::Kitty),
            NamedKey::ScrollLock => ("57359", SequenceTerminator::Kitty),
            NamedKey::PrintScreen => ("57361", SequenceTerminator::Kitty),
            NamedKey::Pause => ("57362", SequenceTerminator::Kitty),
            NamedKey::ContextMenu => ("57363", SequenceTerminator::Kitty),
            NamedKey::MediaPlay => ("57428", SequenceTerminator::Kitty),
            NamedKey::MediaPause => ("57429", SequenceTerminator::Kitty),
            NamedKey::MediaPlayPause => ("57430", SequenceTerminator::Kitty),
            NamedKey::MediaStop => ("57432", SequenceTerminator::Kitty),
            NamedKey::MediaFastForward => ("57433", SequenceTerminator::Kitty),
            NamedKey::MediaRewind => ("57434", SequenceTerminator::Kitty),
            NamedKey::MediaTrackNext => ("57435", SequenceTerminator::Kitty),
            NamedKey::MediaTrackPrevious => ("57436", SequenceTerminator::Kitty),
            NamedKey::MediaRecord => ("57437", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeDown => ("57438", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeUp => ("57439", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeMute => ("57440", SequenceTerminator::Kitty),
            _ => return None,
        };

        Some(SequenceBase::new(base.into(), terminator))
    }

    /// Try building from [`NamedKey`].
    fn try_build_named_normal(
        &self,
        key: &KeyEvent,
        has_associated_text: bool,
    ) -> Option<SequenceBase> {
        let named = match key.logical_key {
            Key::Named(named) => named,
            _ => return None,
        };

        // The default parameter is 1, so we can omit it.
        let one_based =
            if self.modifiers.is_empty() && !self.kitty_event_type && !has_associated_text {
                ""
            } else {
                "1"
            };
        let (base, terminator) = match named {
            NamedKey::PageUp => ("5", SequenceTerminator::Normal('~')),
            NamedKey::PageDown => ("6", SequenceTerminator::Normal('~')),
            NamedKey::Insert => ("2", SequenceTerminator::Normal('~')),
            NamedKey::Delete => ("3", SequenceTerminator::Normal('~')),
            NamedKey::Home => (one_based, SequenceTerminator::Normal('H')),
            NamedKey::End => (one_based, SequenceTerminator::Normal('F')),
            NamedKey::ArrowLeft => (one_based, SequenceTerminator::Normal('D')),
            NamedKey::ArrowRight => (one_based, SequenceTerminator::Normal('C')),
            NamedKey::ArrowUp => (one_based, SequenceTerminator::Normal('A')),
            NamedKey::ArrowDown => (one_based, SequenceTerminator::Normal('B')),
            NamedKey::F1 => (one_based, SequenceTerminator::Normal('P')),
            NamedKey::F2 => (one_based, SequenceTerminator::Normal('Q')),
            NamedKey::F3 => (one_based, SequenceTerminator::Normal('R')),
            NamedKey::F4 => (one_based, SequenceTerminator::Normal('S')),
            NamedKey::F5 => ("15", SequenceTerminator::Normal('~')),
            NamedKey::F6 => ("17", SequenceTerminator::Normal('~')),
            NamedKey::F7 => ("18", SequenceTerminator::Normal('~')),
            NamedKey::F8 => ("19", SequenceTerminator::Normal('~')),
            NamedKey::F9 => ("20", SequenceTerminator::Normal('~')),
            NamedKey::F10 => ("21", SequenceTerminator::Normal('~')),
            NamedKey::F11 => ("23", SequenceTerminator::Normal('~')),
            NamedKey::F12 => ("24", SequenceTerminator::Normal('~')),
            NamedKey::F13 => ("25", SequenceTerminator::Normal('~')),
            NamedKey::F14 => ("26", SequenceTerminator::Normal('~')),
            NamedKey::F15 => ("28", SequenceTerminator::Normal('~')),
            NamedKey::F16 => ("29", SequenceTerminator::Normal('~')),
            NamedKey::F17 => ("31", SequenceTerminator::Normal('~')),
            NamedKey::F18 => ("32", SequenceTerminator::Normal('~')),
            NamedKey::F19 => ("33", SequenceTerminator::Normal('~')),
            NamedKey::F20 => ("34", SequenceTerminator::Normal('~')),
            _ => return None,
        };

        Some(SequenceBase::new(base.into(), terminator))
    }

    /// Try building escape from control characters (e.g. Enter) and modifiers.
    fn try_build_control_char_or_mod(
        &self,
        key: &KeyEvent,
        mods: &mut SequenceModifiers,
    ) -> Option<SequenceBase> {
        if !self.kitty_encode_all && !self.kitty_seq {
            return None;
        }

        let named = match key.logical_key {
            Key::Named(named) => named,
            _ => return None,
        };

        let base = match named {
            NamedKey::Tab => "9",
            NamedKey::Enter => "13",
            NamedKey::Escape => "27",
            NamedKey::Space => "32",
            NamedKey::Backspace => "127",
            _ => "",
        };

        // Fail when the key is not a named control character and the active mode prohibits us
        // from encoding modifier keys.
        if !self.kitty_encode_all && base.is_empty() {
            return None;
        }

        let base = match (named, key.location) {
            (NamedKey::Shift, KeyLocation::Left) => "57441",
            (NamedKey::Control, KeyLocation::Left) => "57442",
            (NamedKey::Alt, KeyLocation::Left) => "57443",
            (NamedKey::Super, KeyLocation::Left) => "57444",
            (NamedKey::Hyper, KeyLocation::Left) => "57445",
            (NamedKey::Meta, KeyLocation::Left) => "57446",
            (NamedKey::Shift, _) => "57447",
            (NamedKey::Control, _) => "57448",
            (NamedKey::Alt, _) => "57449",
            (NamedKey::Super, _) => "57450",
            (NamedKey::Hyper, _) => "57451",
            (NamedKey::Meta, _) => "57452",
            (NamedKey::CapsLock, _) => "57358",
            (NamedKey::NumLock, _) => "57360",
            _ => base,
        };

        // NOTE: Kitty's protocol mandates that the modifier state is applied before
        // key press, however winit sends them after the key press, so for modifiers
        // itself apply the state based on keysyms and not the _actual_ modifiers
        // state, which is how kitty is doing so and what is suggested in such case.
        let press = key.state.is_pressed();
        match named {
            NamedKey::Shift => mods.set(SequenceModifiers::SHIFT, press),
            NamedKey::Control => mods.set(SequenceModifiers::CONTROL, press),
            NamedKey::Alt => mods.set(SequenceModifiers::ALT, press),
            NamedKey::Super => mods.set(SequenceModifiers::SUPER, press),
            _ => (),
        }

        if base.is_empty() {
            None
        } else {
            Some(SequenceBase::new(base.into(), SequenceTerminator::Kitty))
        }
    }
}

pub struct SequenceBase {
    /// The base of the payload, which is the `number` and optionally an alt base from the kitty
    /// spec.
    payload: Cow<'static, str>,
    terminator: SequenceTerminator,
}

impl SequenceBase {
    fn new(payload: Cow<'static, str>, terminator: SequenceTerminator) -> Self {
        Self { payload, terminator }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceTerminator {
    /// The normal key esc sequence terminator defined by xterm/dec.
    Normal(char),
    /// The terminator is for kitty escape sequence.
    Kitty,
}

impl SequenceTerminator {
    fn encode_esc_sequence(self) -> char {
        match self {
            SequenceTerminator::Normal(char) => char,
            SequenceTerminator::Kitty => 'u',
        }
    }
}

bitflags::bitflags! {
    /// The modifiers encoding for escape sequence.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct SequenceModifiers : u8 {
        const SHIFT   = 0b0000_0001;
        const ALT     = 0b0000_0010;
        const CONTROL = 0b0000_0100;
        const SUPER   = 0b0000_1000;
        // NOTE: Kitty protocol defines additional modifiers to what is present here, like
        // Capslock, but it's not a modifier as per winit.
    }
}

impl SequenceModifiers {
    /// Get the value which should be passed to escape sequence.
    pub fn encode_esc_sequence(self) -> u8 {
        self.bits() + 1
    }
}

impl From<ModifiersState> for SequenceModifiers {
    fn from(mods: ModifiersState) -> Self {
        let mut modifiers = Self::empty();
        modifiers.set(Self::SHIFT, mods.shift_key());
        modifiers.set(Self::ALT, mods.alt_key());
        modifiers.set(Self::CONTROL, mods.control_key());
        modifiers.set(Self::SUPER, mods.super_key());
        modifiers
    }
}

/// Check whether the `text` is `0x7f`, `C0` or `C1` control code.
fn is_control_character(text: &str) -> bool {
    // 0x7f (DEL) is included here since it has a dedicated control code (`^?`) which generally
    // does not match the reported text (`^H`), despite not technically being part of C0 or C1.
    let codepoint = text.bytes().next().unwrap();
    text.len() == 1 && (codepoint < 0x20 || (0x7f..=0x9f).contains(&codepoint))
}

/// Tab keys: Cmd on macOS style, Ctrl+Shift elsewhere, and Ctrl+Tab.
fn tab_shortcut(key: &Key, mods: ModifiersState) -> Option<crate::display::tabs::TabRequest> {
    use crate::display::tabs::TabRequest;
    let primary = mods.super_key() || (mods.control_key() && mods.shift_key());
    match key {
        Key::Named(NamedKey::Tab) if mods.control_key() => {
            Some(if mods.shift_key() { TabRequest::Previous } else { TabRequest::Next })
        },
        Key::Character(c) if primary && (c == "/" || c == "?") => Some(TabRequest::Shortcuts),
        Key::Character(c) if primary && c.eq_ignore_ascii_case("j") => {
            Some(TabRequest::InputPosition)
        },
        Key::Character(c) if primary && c.eq_ignore_ascii_case("y") => Some(TabRequest::NextTheme),
        // Shift switches between vertical and top tabs.
        Key::Character(c) if primary && mods.shift_key() && c.eq_ignore_ascii_case("b") => {
            Some(TabRequest::ToggleSide)
        },
        Key::Character(c) if primary && c.eq_ignore_ascii_case("t") => Some(TabRequest::New),
        Key::Character(c) if primary && c.eq_ignore_ascii_case("w") => Some(TabRequest::CloseActive),
        Key::Character(c)
            if (mods.super_key() && c.eq_ignore_ascii_case("b"))
                || (mods.control_key() && mods.shift_key() && c.eq_ignore_ascii_case("e")) =>
        {
            Some(TabRequest::ToggleHidden)
        },
        Key::Character(c) if mods.super_key() || mods.alt_key() => {
            let number: usize = c.parse().ok()?;
            (1..=9).contains(&number).then(|| TabRequest::Select(number - 1))
        },
        _ => None,
    }
}
