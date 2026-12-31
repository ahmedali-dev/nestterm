//! Shell words, path completion, and what the running shell knows.

use std::path::{Path, PathBuf};

pub type Entry = (String, &'static str, String);

const BREAKS: &str = "|&;()<>";
/// Characters which need a backslash to stay part of a path.
const SPECIAL: &str = " \t!\"#$&'()*;<>?[\\]^`{|}";
/// Words after which another command follows.
const WRAPPERS: [&str; 8] = ["sudo", "env", "time", "nohup", "exec", "command", "nice", "xargs"];

/// Shell words which are followed by a command.
pub const BEFORE_COMMAND: [&str; 9] =
    ["do", "then", "else", "elif", "if", "while", "until", "!", "{"];

/// Shell words which are complete as they are.
const KEYWORDS: [&str; 10] =
    ["done", "fi", "esac", "in", "for", "case", "select", "function", "}", "]]"];

pub fn is_keyword(word: &str) -> bool {
    BEFORE_COMMAND.contains(&word) || KEYWORDS.contains(&word)
}

/// The word at the end of a line, as the shell would read it.
#[derive(Debug, PartialEq, Eq)]
pub struct Word {
    /// Byte offset where the word starts.
    pub start: usize,
    /// The word without its quotes and backslashes.
    pub text: String,
    /// A quote which is still open.
    pub quote: Option<char>,
    /// The word names a command.
    pub command: bool,
}

pub fn last_word(line: &str) -> Word {
    let mut start = 0;
    let mut text = String::new();
    let mut quote = None;
    let mut chars = line.char_indices().peekable();
    let mut before: Vec<String> = Vec::new();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => text.push(c),
            (_, '\\') => {
                if let Some((_, next)) = chars.next() {
                    text.push(next);
                }
            },
            (Some(_), c) => text.push(c),
            (None, '\'' | '"') => quote = Some(c),
            (None, c) if c.is_whitespace() || BREAKS.contains(c) => {
                if i > start {
                    before.push(std::mem::take(&mut text));
                }
                text.clear();
                // A separator starts a new command.
                if "|&;(\n".contains(c) {
                    before.clear();
                }
                start = i + c.len_utf8();
            },
            (None, c) => text.push(c),
        }
    }

    let command = before.iter().all(|w| {
        WRAPPERS.contains(&w.as_str())
            || BEFORE_COMMAND.contains(&w.as_str())
            || is_assignment(w)
            || w.starts_with('-')
    }) && (before.is_empty() || !before[0].starts_with('-'));

    // `--prefix=path` and `VAR=path` complete the part after the sign.
    let raw = &line[start..];
    if quote.is_none() {
        if let Some(eq) = raw.find('=') {
            let name = &raw[..eq];
            if name.starts_with('-') || is_assignment(raw) {
                let value = text.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default();
                return Word { start: start + eq + 1, text: value, quote: None, command: false };
            }
        }
    }
    Word { start, text, quote, command }
}

/// Where the word at the start of `rest` ends, in bytes.
pub fn word_end(rest: &str) -> usize {
    let mut chars = rest.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            c if c.is_whitespace() || BREAKS.contains(c) || "'\"`]}".contains(c) => return i,
            _ => (),
        }
    }
    rest.len()
}

/// The `~/` or `$NAME/` a path starts with, which the shell has to expand.
fn expanded_part(path: &str) -> usize {
    if path.starts_with("~/") {
        return 2;
    }
    let Some(end) = path.find('/').filter(|_| path.starts_with('$')) else { return 0 };
    let name = path[1..end].trim_start_matches('{').trim_end_matches('}');
    let known = name == "PWD" || std::env::var_os(name).is_some();
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if known && plain && !name.is_empty() { end + 1 } else { 0 }
}

fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Whether a word is meant as a path rather than a program name.
pub fn is_path(word: &str) -> bool {
    word.contains('/') || word.starts_with('.') || word.starts_with('~')
}

/// Write a path so that the shell reads it back as one word.
pub fn escape(path: &str, quote: Option<char>) -> String {
    let (home, rest) = path.split_at(expanded_part(path));
    match quote {
        // `~` and variables stay in front of the quotes, where they expand.
        Some('"') => {
            let mut out = format!("{home}\"");
            for c in rest.chars() {
                if "\"\\$`".contains(c) {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        },
        Some(_) => format!("{home}'{}", rest.replace('\'', "'\\''")),
        None => {
            let mut out = home.to_string();
            for (i, c) in rest.chars().enumerate() {
                // A newline cannot be escaped with a backslash.
                if c == '\n' {
                    out.push_str("$'\\n'");
                    continue;
                }
                if SPECIAL.contains(c) || (i == 0 && home.is_empty() && "~=".contains(c)) {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        },
    }
}

/// The text which replaces a typed word when an entry is accepted.
pub fn insertion(candidate: &str, kind: &str, quote: Option<char>) -> String {
    if !matches!(kind, "file" | "dir" | "exec" | "recent") {
        return candidate.to_string();
    }
    let mut out = escape(candidate, quote);
    // Folders stay open so that completion can continue inside them.
    if let Some(quote) = quote.filter(|_| !candidate.ends_with('/')) {
        out.push(quote);
    }
    out
}

/// The folder a menu entry stands for.
pub fn resolve(shown: &str, cwd: &Path) -> PathBuf {
    if let Some(rest) = shown.strip_prefix("~/") {
        home().join(rest)
    } else if let Some(rest) = shown.strip_prefix("$PWD/") {
        cwd.join(rest)
    } else {
        from_variable(shown).unwrap_or_else(|| cwd.join(shown))
    }
}

/// Which entries of a folder a word can name.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wanted {
    All,
    Folders,
    /// Folders and programs, for the first word of a line.
    Runnable,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "exe" || e == "bat" || e == "cmd")
}

/// Files and folders matching a typed path, folders first.
pub fn path_entries(word: &str, cwd: &Path, wanted: Wanted) -> Vec<Entry> {
    let home = home();
    if word == "~" {
        return vec![("~/".into(), "dir", String::new())];
    }
    let (shown, name) = match word.rfind('/') {
        Some(i) => word.split_at(i + 1),
        None => ("", word),
    };
    let folder = if let Some(rest) = shown.strip_prefix("~/") {
        home.join(rest)
    } else if let Some(rest) = shown.strip_prefix("$PWD/") {
        // The shell's folder, not the one the terminal was started in.
        cwd.join(rest)
    } else if let Some(folder) = from_variable(shown) {
        folder
    } else if shown.is_empty() {
        cwd.to_path_buf()
    } else {
        cwd.join(shown)
    };

    let mut out = list(&folder, shown, name, wanted);
    // A script without the executable bit is still worth showing.
    if wanted == Wanted::Runnable && out.is_empty() {
        out = list(&folder, shown, name, Wanted::All);
    }
    // `cd s/dis` -> src/display/, as zsh and fish do.
    if out.is_empty() && shown.len() > 1 && !shown.starts_with('$') {
        out = abbreviated(shown, name, cwd, &home, wanted);
    }
    // `cd /down` -> ~/Downloads/
    if out.is_empty() && shown == "/" {
        out = list(&home, "~/", name, wanted);
    }
    if matches!(name, "." | "..") {
        out.insert(0, (format!("{shown}{name}/"), "dir", String::new()));
    }
    out
}

/// Entries for a path whose folders are each only begun.
fn abbreviated(shown: &str, name: &str, cwd: &Path, home: &Path, wanted: Wanted) -> Vec<Entry> {
    let (start, root, rest) = if let Some(rest) = shown.strip_prefix("~/") {
        ("~/", home.to_path_buf(), rest)
    } else if let Some(rest) = shown.strip_prefix('/') {
        ("/", PathBuf::from("/"), rest)
    } else {
        ("", cwd.to_path_buf(), shown)
    };
    let mut reached = vec![(start.to_string(), root)];
    for part in rest.split('/').filter(|part| !part.is_empty()) {
        let next = reached.iter().flat_map(|(shown, folder)| {
            if part == ".." || part == "." {
                return vec![(format!("{shown}{part}/"), folder.join(part))];
            }
            let found = list(folder, "", part, Wanted::Folders);
            found
                .into_iter()
                .filter(|(n, ..)| n.to_lowercase().starts_with(&part.to_lowercase()))
                .map(|(n, ..)| (format!("{shown}{n}"), folder.join(n)))
                .collect()
        });
        reached = next.take(8).collect();
    }
    reached.iter().flat_map(|(shown, folder)| list(folder, shown, name, wanted)).take(50).collect()
}

/// `$NAME/rest` with the variable's value filled in.
fn from_variable(path: &str) -> Option<PathBuf> {
    let (name, rest) = path.strip_prefix('$')?.split_once('/')?;
    let value = std::env::var_os(name.trim_start_matches('{').trim_end_matches('}'))?;
    Some(PathBuf::from(value).join(rest))
}

/// Names of environment variables starting like `word`, which begins with `$`.
pub fn variables(word: &str) -> Vec<Entry> {
    let Some(typed) = word.strip_prefix('$') else { return Vec::new() };
    let mut out: Vec<Entry> = std::env::vars_os()
        .filter_map(|(name, value)| {
            let name = name.into_string().ok()?;
            let value = value.to_string_lossy().chars().take(64).collect();
            name.starts_with(typed).then(|| (format!("${name}"), "var", value))
        })
        .collect();
    out.sort();
    out
}

fn list(folder: &Path, shown: &str, typed: &str, wanted: Wanted) -> Vec<Entry> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') && !typed.starts_with('.') && !super::learn::HIDDEN_FILES.get() {
            continue;
        }
        let score = match super::complete::score(&name, typed) {
            _ if typed.is_empty() => 0,
            Some(score) => score,
            None => continue,
        };
        // Links to folders count as folders.
        let path = entry.path();
        let kind = if path.is_dir() {
            "dir"
        } else if wanted == Wanted::Folders {
            continue;
        } else if is_executable(&path) {
            "exec"
        } else if wanted == Wanted::Runnable {
            continue;
        } else {
            "file"
        };
        let slash = if kind == "dir" { "/" } else { "" };
        found.push((score, kind != "dir", format!("{shown}{name}{slash}"), kind));
    }
    found.sort();
    found.truncate(200);
    found.into_iter().map(|(_, _, path, kind)| (path, kind, String::new())).collect()
}

/// Names defined by the running shell.
#[derive(Debug, Default, Clone)]
pub struct ShellInfo {
    pub aliases: Vec<(String, String)>,
    pub functions: Vec<String>,
    /// fish abbreviations.
    pub abbreviations: Vec<(String, String)>,
    /// Programs on the shell's own `PATH`.
    pub commands: Vec<String>,
}

impl ShellInfo {
    /// Read the lines written by the shell integration.
    pub fn parse(text: &str) -> Self {
        let mut info = Self::default();
        let mut path = None;
        let mut folders = Vec::new();
        for line in text.lines() {
            let mut parts = line.splitn(3, '\t');
            match (parts.next(), parts.next(), parts.next()) {
                (Some("P"), Some(value), _) => path = Some(value.to_string()),
                (Some("A"), Some(name), value) => {
                    let value = value.unwrap_or_default().chars().take(64).collect();
                    info.aliases.push((name.into(), value));
                },
                (Some("F"), Some(name), _) if !name.starts_with('_') => {
                    info.functions.push(name.into())
                },
                (Some("B"), Some(name), Some(value)) => {
                    info.abbreviations.push((name.into(), value.into()))
                },
                // Completion folders, including those of shell plugins.
                (Some("C"), Some(dir), _) => folders.push(PathBuf::from(dir)),
                _ => (),
            }
        }
        super::learn::add_folders(&folders);
        info.aliases.sort();
        info.functions.sort();
        info.functions.retain(|f| info.aliases.iter().all(|(a, _)| a != f));
        if let Some(path) = path {
            info.commands = programs(&path);
        }
        info
    }

    /// Read and remove what the shell with this process ID left behind.
    pub fn take(pid: u32) -> Option<Self> {
        let file = home().join(format!(".cache/nestterm/shell-{pid}"));
        let text = std::fs::read(&file).ok()?;
        let _ = std::fs::remove_file(file);
        Some(Self::parse(&String::from_utf8_lossy(&text)))
    }
}

/// Every program in the folders of a `PATH` value.
pub fn programs(path: &str) -> Vec<String> {
    let mut out: Vec<String> = std::env::split_paths(path)
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_shell_words() {
        assert_eq!(last_word("cat My\\ Fi").text, "My Fi");
        assert_eq!(last_word("cat \"My Fi").text, "My Fi");
        assert_eq!(last_word("cat \"My Fi").quote, Some('"'));
        assert_eq!(last_word("cat \"My Fi").start, 4);
        assert!(last_word("./tar").command);
        assert!(last_word("sudo ./tar").command);
        assert!(last_word("make && ./tar").command);
        assert!(last_word("RUST_LOG=debug ./tar").command);
        assert!(!last_word("cat ./tar").command);
        let flag = last_word("tool --out=./ta");
        assert_eq!((flag.start, flag.text.as_str()), (11, "./ta"));
        assert_eq!(last_word("cd ").text, "");
    }

    #[test]
    fn escapes_paths() {
        assert_eq!(escape("My File.txt", None), "My\\ File.txt");
        assert_eq!(escape("a;echo INJECTED", None), "a\\;echo\\ INJECTED");
        assert_eq!(escape("$(x)`y`", None), "\\$\\(x\\)\\`y\\`");
        assert_eq!(escape("~/My Dir/", None), "~/My\\ Dir/");
        assert_eq!(insertion("My Dir/", "dir", Some('"')), "\"My Dir/");
        assert_eq!(insertion("My File", "file", Some('"')), "\"My File\"");
        assert_eq!(insertion("it's", "file", Some('\'')), "'it'\\''s'");
        for name in ["My File", "a'b\"c", "x(1) [2] &"] {
            assert_eq!(last_word(&format!("cat {}", escape(name, None))).text, name);
        }
    }

    #[cfg(unix)]
    #[test]
    fn completes_programs_and_linked_folders() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("target/release/deps")).unwrap();
        std::fs::write(root.join("target/release/app"), "").unwrap();
        std::fs::write(root.join("target/release/app.d"), "").unwrap();
        let program = root.join("target/release/app");
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(root.join("target"), root.join("linked")).unwrap();

        let names = |word, wanted| {
            path_entries(word, root, wanted).into_iter().map(|e| e.0).collect::<Vec<_>>()
        };
        assert_eq!(names("./tar", Wanted::Runnable), ["./target/"]);
        assert_eq!(names("./target/release/", Wanted::Runnable), [
            "./target/release/deps/",
            "./target/release/app"
        ]);
        assert_eq!(names("lin", Wanted::Folders), ["linked/"]);
        assert_eq!(names("target/release/app.", Wanted::Runnable), ["target/release/app.d"]);
    }

    #[test]
    fn reads_shell_names() {
        let info = ShellInfo::parse("P\t/nonexistent\nA\tll\tls -l\nF\tll\nF\tmkcd\nF\t_hid\n");
        assert_eq!(info.aliases, [("ll".to_string(), "ls -l".to_string())]);
        assert_eq!(info.functions, ["mkcd"]);
    }
}
