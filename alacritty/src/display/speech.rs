//! What a screen reader is told: the input, the menus, the settings, and how the
//! last command went. Nothing here runs unless one is listening.

use accesskit::{
    Live, Node, NodeId, Role, TextDirection, TextPosition, TextSelection, Toggled, TreeId,
    TreeInfo, TreeUpdate,
};

use super::settings_panel::Control;
use super::*;

const ROOT: NodeId = NodeId(0);
const INPUT: NodeId = NodeId(1);
const INPUT_TEXT: NodeId = NodeId(2);
const STATUS: NodeId = NodeId(3);
const OUTPUT: NodeId = NodeId(4);
const LIST: NodeId = NodeId(5);
const PROMPT: NodeId = NodeId(6);
/// Entries of the list follow from here.
const ENTRIES: u64 = 100;

/// A tree for a window about which nothing is known yet.
pub fn empty() -> TreeUpdate {
    tree(vec![(ROOT, labelled(Role::Window, "NestTerm"))], ROOT)
}

fn tree(nodes: Vec<(NodeId, Node)>, focus: NodeId) -> TreeUpdate {
    TreeUpdate { nodes, tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT, focus }
}

fn labelled(role: Role, label: impl Into<String>) -> Node {
    let mut node = Node::new(role);
    node.set_label(label);
    node
}

/// A line of text which can be read letter by letter.
fn text_run(text: &str) -> Node {
    let mut node = Node::new(Role::TextRun);
    node.set_value(text);
    node.set_text_direction(TextDirection::LeftToRight);
    let lengths: Vec<u8> = text.chars().map(|c| c.len_utf8() as u8).collect();
    node.set_character_lengths(lengths);
    // Words begin after a space; longer texts than this have no marks for them.
    let mut before = ' ';
    let mut starts = Vec::new();
    for (i, c) in text.chars().enumerate() {
        if before.is_whitespace() && !c.is_whitespace() {
            if let Ok(i) = u8::try_from(i) {
                starts.push(i);
            }
        }
        before = c;
    }
    node.set_word_starts(starts);
    node
}

/// What an entry of a list says: its name, and what is known about it.
fn entry_label(name: &str, about: &str) -> String {
    if about.is_empty() { name.into() } else { format!("{name}, {about}") }
}

impl Display {
    /// The entries of the menu or the settings on screen, and the one in use.
    fn spoken_list(&self) -> Option<(String, Vec<Node>, Option<usize>)> {
        if let Some(panel) = self.settings.as_ref().filter(|_| self.settings_active()) {
            let entries = panel.rows().into_iter().map(|row| {
                let (name, hint) = (row.label(), row.hint());
                let (role, value) = match self.setting_control(row) {
                    Control::Switch(on) => {
                        let mut node = labelled(Role::Switch, entry_label(name, hint));
                        node.set_toggled(if on { Toggled::True } else { Toggled::False });
                        return node;
                    },
                    Control::Themes { names, current, .. } => {
                        let name = current.and_then(|at| names.get(at).cloned());
                        (Role::ComboBox, name.unwrap_or_default())
                    },
                    Control::Choices { options, current } => {
                        (Role::ComboBox, options.get(current).cloned().unwrap_or_default())
                    },
                    Control::Stepper(value) => (Role::ComboBox, value),
                    Control::Slider { value, .. } => (Role::Slider, value),
                    Control::Field { value, .. } => (Role::TextInput, value),
                    Control::Buttons(names) => (Role::Button, names.join(", ")),
                    Control::Swatches(colors) => (Role::Button, colors.join(", ")),
                };
                // Not every screen reader asks such nodes for their value.
                let typed = panel.editing.as_ref().filter(|_| panel.row() == Some(row));
                let value = typed.cloned().unwrap_or(value);
                let label = entry_label(name, &value);
                labelled(role, entry_label(&label, hint))
            });
            let entries: Vec<Node> = entries.collect();
            let title = format!("Settings, {}", panel.page.label());
            return Some((title, entries, Some(panel.selected)));
        }
        let option = |(i, label): (usize, String), selected: usize| {
            let mut node = labelled(Role::ListBoxOption, label);
            node.set_selected(i == selected);
            node
        };
        if let Some(menu) = &self.block_menu {
            let names = menu.names().map(String::from).enumerate();
            let entries = names.map(|entry| option(entry, menu.selected)).collect();
            return Some(("Output block".into(), entries, Some(menu.selected)));
        }
        if let Some(menu) = &self.shell_menu {
            let names = menu.shells.iter().cloned().enumerate();
            let entries = names.map(|entry| option(entry, menu.selected)).collect();
            return Some(("New tab with".into(), entries, Some(menu.selected)));
        }
        let ci = &self.command_input;
        if !ci.popup_open || ci.popup.is_empty() {
            return None;
        }
        let names = ci.popup.iter().map(|(name, _, about)| entry_label(name, about)).enumerate();
        // No more than a list is worth listening to.
        let entries = names.take(200).map(|entry| option(entry, ci.popup_sel)).collect();
        let title = match ci.asking {
            Some(ask) => format!("{}: {}", ask.hint(), ci.palette_query),
            None if ci.history_search => format!("Earlier commands: {}", ci.palette_query),
            None if ci.palette_open => format!("Commands: {}", ci.palette_query),
            None => "Suggestions".into(),
        };
        // Suggestions which come by themselves must not interrupt the typing.
        let chosen = (ci.palette_open || !ci.popup_idle()).then_some(ci.popup_sel);
        Some((title, entries, chosen))
    }

    /// How the last command went.
    fn spoken_status(&self) -> String {
        let Some(block) = self.command_blocks.last() else { return String::new() };
        let command = learn::covered(&block.command);
        match (block.running, block.exit_code) {
            (true, _) => format!("Running {command}"),
            (false, None | Some(0)) => format!("Finished {command}"),
            (false, Some(design::STOPPED)) => format!("Stopped {command}"),
            (false, Some(code)) => format!("Failed with exit {code}: {command}"),
        }
    }

    /// Everything a screen reader may ask about. `output` is the newest output.
    pub fn speech(&self, output: &str) -> TreeUpdate {
        let mut nodes = Vec::new();
        let mut children = vec![STATUS, OUTPUT];
        let mut focus = ROOT;

        let mut status = labelled(Role::Status, self.spoken_status());
        status.set_live(Live::Polite);
        nodes.push((STATUS, status));
        let output = if learn::HIDE_SECRETS.get() { secrets::mask(output) } else { output.into() };
        let mut node = Node::new(Role::Label);
        node.set_value(output);
        nodes.push((OUTPUT, node));

        if self.command_input.active && !self.input_hidden {
            let ci = &self.command_input;
            let mut input = labelled(Role::MultilineTextInput, "Command");
            input.set_value(ci.text.as_str());
            if let Some(folder) = &self.shell_cwd {
                input.set_description(folder.as_str());
            }
            let at = |index| TextPosition { node: INPUT_TEXT, character_index: index };
            input.set_text_selection(TextSelection {
                anchor: at(ci.sel_anchor.unwrap_or(ci.cursor)),
                focus: at(ci.cursor),
            });
            input.set_children(vec![INPUT_TEXT]);
            nodes.push((INPUT, input));
            nodes.push((INPUT_TEXT, text_run(&ci.text)));
            children.push(INPUT);
            focus = INPUT;
        }

        if let Some((title, entries, chosen)) = self.spoken_list() {
            let mut list = labelled(Role::ListBox, title);
            let ids = |i: usize| NodeId(ENTRIES + i as u64);
            list.set_children((0..entries.len()).map(ids).collect::<Vec<_>>());
            if let Some(chosen) = chosen.filter(|&chosen| chosen < entries.len()) {
                focus = ids(chosen);
            }
            nodes.push((LIST, list));
            nodes.extend(entries.into_iter().enumerate().map(|(i, node)| (ids(i), node)));
            children.push(LIST);
        }

        if let Some(prompt) = self.close_prompt {
            let what = match prompt.target {
                CloseTarget::Tab(_) => "Close this tab?",
                CloseTarget::Pane(_) => "Close this pane?",
                CloseTarget::Window => "Close the window?",
            };
            let label = format!("{what} A command is still running. Enter closes, Escape keeps.");
            nodes.push((PROMPT, labelled(Role::AlertDialog, label)));
            children.push(PROMPT);
            focus = PROMPT;
        }

        let mut root = labelled(Role::Window, self.window.title());
        root.set_children(children);
        nodes.push((ROOT, root));
        tree(nodes, focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_words_are_marked() {
        let run = text_run("cd é x");
        assert_eq!(run.character_lengths(), [1, 1, 1, 2, 1, 1]);
        assert_eq!(run.word_starts(), [0, 3, 5]);
        // Word marks reach no further than a byte.
        let long = "ab ".repeat(200);
        assert_eq!(text_run(&long).word_starts().last(), Some(&255));
    }

    #[test]
    fn entries_say_what_they_are() {
        assert_eq!(entry_label("New tab", ""), "New tab");
        assert_eq!(entry_label("ls", "List files"), "ls, List files");
    }
}
