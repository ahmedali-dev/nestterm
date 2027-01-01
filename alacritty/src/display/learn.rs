//! Options and subcommands for any program: from zsh completion files, and,
//! only when switched on, from the program's own `--help`.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use alacritty_terminal::settings;

type Pairs = Vec<(String, String)>;

/// A switch kept in the settings file.
#[derive(Debug)]
pub struct Switch {
    key: &'static str,
    default: bool,
    /// 0 unread, 1 off, 2 on.
    state: AtomicU8,
}

/// Whether programs may be run with `--help`. Off unless chosen.
pub static ASK_HELP: Switch = Switch::new("ask_help", false);
/// Whether the shell's own history is used for suggestions.
pub static SHELL_HISTORY: Switch = Switch::new("shell_history", true);
/// Whether the menu opens while typing.
pub static AUTO_MENU: Switch = Switch::new("auto_menu", true);

/// Whether grey text suggests how the command goes on.
pub static GHOST: Switch = Switch::new("suggestions", true);
/// Whether names starting with a dot are listed without typing the dot.
pub static HIDDEN_FILES: Switch = Switch::new("hidden_files", false);
/// Whether a search in the output tells capitals from small letters.
pub static FIND_CASE: Switch = Switch::new("find_case", false);
/// Whether a search in the output takes regular expressions.
pub static FIND_REGEX: Switch = Switch::new("find_regex", true);
/// Whether the desktop is told when a long command ends out of sight.
pub static NOTIFY: Switch = Switch::new("notify", false);
/// Whether what looks like a password or token is covered on screen.
pub static HIDE_SECRETS: Switch = Switch::new("hide_secrets", false);
/// Whether the theme follows the system between light and dark.
pub static FOLLOW_SYSTEM: Switch = Switch::new("follow_system", false);
/// Whether hypr-dock's colours are used, where it is installed.
pub static MATCH_DOCK: Switch = Switch::new("match_dock", true);

/// A command as it may be shown.
pub fn covered(command: &str) -> String {
    if HIDE_SECRETS.get() { super::secrets::mask(command) } else { command.into() }
}

impl Switch {
    pub fn is_default(&self) -> bool {
        self.get() == self.default
    }

    const fn new(key: &'static str, default: bool) -> Self {
        Self { key, default, state: AtomicU8::new(0) }
    }

    pub fn get(&self) -> bool {
        match self.state.load(Ordering::Relaxed) {
            0 => {
                let stored = (!cfg!(test)).then(|| settings::load(self.key)).flatten();
                let on = stored.map_or(self.default, |value| value == "on");
                self.state.store(1 + u8::from(on), Ordering::Relaxed);
                on
            },
            state => state == 2,
        }
    }

    pub fn set(&self, on: bool) {
        self.state.store(1 + u8::from(on), Ordering::Relaxed);
        if !cfg!(test) {
            if let Err(err) = settings::save(self.key, if on { "on" } else { "off" }) {
                log::warn!("Could not save {}: {err}", self.key);
            }
        }
    }
}

/// Completion folders reported by the running shell, which include plugins'.
static FOLDERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub fn add_folders(folders: &[PathBuf]) {
    let mut known = FOLDERS.lock().unwrap_or_else(|e| e.into_inner());
    for folder in folders {
        if folder.is_absolute() && !known.contains(folder) && known.len() < 200 {
            known.push(folder.clone());
        }
    }
}

/// Completion folders of the running shell.
pub fn folders() -> Vec<PathBuf> {
    FOLDERS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn zsh_folders() -> Vec<PathBuf> {
    let mut folders = folders();
    for dir in ["/usr/local/share/zsh/site-functions", "/opt/homebrew/share/zsh/site-functions",
        "/usr/share/zsh/site-functions", "/usr/share/zsh/vendor-completions"]
    {
        folders.push(dir.into());
    }
    if let Ok(versions) = std::fs::read_dir("/usr/share/zsh") {
        folders.extend(versions.flatten().map(|v| v.path().join("functions")));
    }
    folders.push("/usr/share/zsh/functions".into());
    folders
}

fn plain_name(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c))
}

/// Options described in the zsh completion file `_name`. The file is only read.
pub fn zsh_options(name: &str) -> Pairs {
    if !plain_name(name) {
        return Vec::new();
    }
    let file = format!("_{name}");
    zsh_folders()
        .iter()
        .find_map(|dir| read_capped(&dir.join(&file)))
        .map(|text| parse_zsh(&text))
        .unwrap_or_default()
}

fn read_capped(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    (meta.is_file() && meta.len() < 1 << 20).then(|| std::fs::read_to_string(path).ok())?
}

/// Entries written as `'--name[what it does]'` or `{-n,--name}'[...]'`.
fn parse_zsh(text: &str) -> Pairs {
    let mut out = Pairs::new();
    for line in text.lines().filter(|line| !line.trim_start().starts_with('#')) {
        for (at, _) in line.match_indices('[') {
            let Some(end) = line[at + 1..].find(']') else { continue };
            let about: String = line[at + 1..at + 1 + end].replace('\\', "");
            let about: String = about.chars().take(64).collect();
            let before = &line[..at];
            let spec = before.rsplit(char::is_whitespace).next().unwrap_or_default();
            // `'(-a --all)'{-a,--all}'[...]'` lists the names in braces.
            let names = match (spec.rfind('{'), spec.rfind('}')) {
                (Some(open), Some(close)) if open < close => &spec[open + 1..close],
                _ => spec.rsplit([')', '\'', '"']).find(|s| !s.is_empty()).unwrap_or_default(),
            };
            for name in names.split(',') {
                let name = name.trim_start_matches(['*', '!', '\'', '"']);
                let name = name.trim_end_matches(['=', '-', '+', '\'', '"']);
                let flag = name.trim_start_matches('-');
                let valid = name.starts_with('-')
                    && !flag.is_empty()
                    && flag.chars().all(|c| c.is_ascii_alphanumeric() || "-_?".contains(c));
                if valid && !out.iter().any(|(o, _)| o == name) {
                    out.push((name.to_string(), about.clone()));
                }
            }
        }
    }
    out
}

/// A compiled program on `PATH`. Scripts are left alone: many ignore `--help`
/// and simply do their work.
fn binary(name: &str) -> Option<PathBuf> {
    // Never these, whatever they promise to do with `--help`.
    const NEVER: [&str; 8] =
        ["reboot", "shutdown", "poweroff", "halt", "init", "telinit", "kexec", "wipefs"];
    if NEVER.contains(&name) || name.starts_with("mkfs") {
        return None;
    }
    let path = std::env::var_os("PATH")?;
    let found = std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|file| file.is_file())?;
    let mut magic = [0; 4];
    std::fs::File::open(&found).ok()?.read_exact(&mut magic).ok()?;
    let compiled = magic == *b"\x7fELF" || matches!(magic, [0xcf, 0xfa, 0xed, 0xfe] | [0xca, 0xfe, ..]);
    compiled.then_some(found)
}

/// What `program sub… --help` prints, given a second to do it.
pub fn help_text(path: &[String]) -> String {
    if !ASK_HELP.get() || path.is_empty() || !path.iter().all(|part| plain_name(part)) {
        return String::new();
    }
    let Some(program) = binary(&path[0]) else { return String::new() };
    let child = Command::new(program)
        .args(&path[1..])
        .arg("--help")
        .current_dir("/")
        .env("PAGER", "cat")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return String::new() };
    let Some(mut out) = child.stdout.take() else { return String::new() };
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        _ = out.by_ref().take(1 << 18).read_to_end(&mut bytes);
        _ = send.send(bytes);
    });
    let bytes = receive.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    _ = child.kill();
    _ = child.wait();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Indented `name  what it does` lines under a "Commands" heading.
pub fn parse_subcommands(text: &str) -> Pairs {
    let mut out = Pairs::new();
    let mut inside = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if !line.starts_with(char::is_whitespace) && !trimmed.is_empty() {
            inside = trimmed.to_lowercase().contains("command");
        } else if inside && !trimmed.is_empty() {
            let (name, about) = trimmed.split_once("  ").unwrap_or((trimmed, ""));
            let name = name.split([',', ' ']).next().unwrap_or_default();
            if plain_name(name) && !out.iter().any(|(n, _)| n == name) {
                out.push((name.to_string(), about.trim().chars().take(64).collect()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_zsh_and_help_listings() {
        let zsh = "_arguments \\\n  '(-v --verbose)'{-v,--verbose}'[say more]' \\\n  '--color=-[when to colour]:when:(a b)' \\\n  '-h[help]' \\\n# '--no[comment]'\n";
        let names: Vec<String> = parse_zsh(zsh).into_iter().map(|o| o.0).collect();
        assert_eq!(names, ["-v", "--verbose", "--color", "-h"]);
        let help = "Usage: x\n\nCommands:\n  build    Compile it\n  run, r   Run it\n\nOptions:\n  -q  Quiet\n";
        let found = parse_subcommands(help);
        assert_eq!(found[0], ("build".into(), "Compile it".into()));
        assert_eq!(found[1].0, "run");
        assert_eq!(found.len(), 2);
        assert!(help_text(&["ls".into()]).is_empty(), "running programs is off by default");
    }
}
