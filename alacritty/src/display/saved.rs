//! Commands saved under a name, in `~/.config/nestterm/commands`, one per line:
//! the name, a tab, and the command. `{{name}}` in a command is a field to fill
//! in, and `{{name=value}}` one which has a value already.

use std::ops::Range;
use std::path::PathBuf;

use crate::display::history;

const FILE: &str = "commands";

pub fn path() -> Option<PathBuf> {
    alacritty_terminal::settings::directory().map(|dir| dir.join(FILE))
}

fn parse(content: &str) -> Vec<(String, String)> {
    let entry = |line: &str| {
        let (name, command) = line.split_once('\t')?;
        let (name, command) = (name.trim(), history::decode(command.trim()));
        (!name.is_empty() && !command.is_empty()).then(|| (name.to_string(), command))
    };
    content.lines().filter(|line| !line.starts_with('#')).filter_map(entry).collect()
}

/// A file with this command, in place of an earlier one of the same name.
fn with(content: &str, name: &str, command: &str) -> String {
    let other = |line: &&str| line.split_once('\t').is_none_or(|(n, _)| n.trim() != name);
    let mut lines: Vec<String> = content.lines().filter(other).map(String::from).collect();
    lines.push(format!("{name}\t{}", history::encode(command)));
    lines.join("\n") + "\n"
}

pub fn all() -> Vec<(String, String)> {
    if cfg!(test) {
        return Vec::new();
    }
    let content = path().and_then(|path| std::fs::read_to_string(path).ok());
    content.map(|content| parse(&content)).unwrap_or_default()
}

pub fn save(name: &str, command: &str) -> std::io::Result<()> {
    let path = path().ok_or(std::io::ErrorKind::NotFound)?;
    let content = match std::fs::read_to_string(&path) {
        Ok(content) => content,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            "# name<Tab>command, with {{field}} or {{field=value}} to fill in\n".into()
        },
        // Do not replace what cannot be read.
        Err(err) => return Err(err),
    };
    let name = name.replace(['\t', '\n'], " ");
    history::write_private(&path, &with(&content, name.trim(), command))
}

/// A field in a command: where it is, in characters, and its value.
#[derive(Debug, PartialEq)]
pub struct Field {
    pub range: Range<usize>,
    pub value: Option<String>,
}

/// The fields of a command. `{{.Names}}` and the like belong to other programs.
pub fn fields(command: &str) -> Vec<Field> {
    let chars: Vec<char> = command.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i + 4 < chars.len() {
        if chars[i] != '{' || chars[i + 1] != '{' {
            i += 1;
            continue;
        }
        let rest = &chars[i + 2..];
        let end = rest.windows(2).position(|pair| pair == ['}', '}']);
        let inner: String = rest[..end.unwrap_or(0)].iter().collect();
        let (name, value) = match inner.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (inner.as_str(), None),
        };
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
        if name.starts_with(|c: char| c.is_alphabetic() || c == '_') && name.chars().all(word) {
            let end = i + 4 + inner.chars().count();
            found.push(Field { range: i..end, value });
            i = end;
        } else {
            i += 2;
        }
    }
    found
}

/// The command with the values which its fields bring along.
pub fn filled(command: &str) -> String {
    let chars: Vec<char> = command.chars().collect();
    let (mut text, mut from) = (String::new(), 0);
    for field in fields(command) {
        let Some(value) = field.value else { continue };
        text.extend(&chars[from..field.range.start]);
        text.push_str(&value);
        from = field.range.end;
    }
    text.extend(&chars[from..]);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_kept_once() {
        let file = with("# note\nlogs\told\n", "logs", "tail -f \\x\nls");
        assert_eq!(file, "# note\nlogs\ttail -f \\\\x\\nls\n");
        assert_eq!(parse(&file), [("logs".to_string(), "tail -f \\x\nls".to_string())]);
        assert!(parse("nothing here\n\t\n").is_empty());
    }

    #[test]
    fn fields_are_found() {
        let found = fields("ssh -p {{port=22}} {{host}}");
        assert_eq!(found[0], Field { range: 7..18, value: Some("22".into()) });
        assert_eq!(found[1], Field { range: 19..27, value: None });
        assert!(fields("docker ps --format '{{.Names}}' {{json .}} {{}} {{").is_empty());
    }

    #[test]
    fn values_replace_their_fields() {
        assert_eq!(filled("a {{b=c d}} {{e}} {{f=}}"), "a c d {{e}} ");
    }
}
