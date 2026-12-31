//! NestTerm user settings, stored as `key=value` lines.

use std::path::PathBuf;
use std::{env, fs, io};

/// `$XDG_CONFIG_HOME/nestterm`, falling back to `~/.config`.
pub fn directory() -> Option<PathBuf> {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("nestterm"))
}

fn path() -> Option<PathBuf> {
    directory().map(|dir| dir.join("settings"))
}

fn lookup<'a>(content: &'a str, key: &str) -> Option<&'a str> {
    content.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim())
    })
}

fn replace(content: &str, key: &str, value: &str) -> String {
    let mut lines: Vec<String> = content
        .lines()
        .filter(|line| line.split_once('=').is_none_or(|(name, _)| name.trim() != key))
        .map(String::from)
        .collect();
    lines.push(format!("{key}={value}"));
    lines.join("\n") + "\n"
}

pub fn load(key: &str) -> Option<String> {
    lookup(&fs::read_to_string(path()?).ok()?, key).map(String::from)
}

pub fn save(key: &str, value: &str) -> io::Result<()> {
    let path = path().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let content = fs::read_to_string(&path).unwrap_or_default();
    fs::write(path, replace(&content, key, value))
}

/// Which prompt new shells use: `shell` (default), `starship` or `nestterm`.
pub fn prompt_mode() -> String {
    if env::var("NESTTERM_PROMPT_STYLE").as_deref() == Ok("shell") {
        return "shell".into();
    }
    env::var("NESTTERM_PROMPT")
        .ok()
        .or_else(|| load("prompt"))
        .filter(|mode| matches!(mode.as_str(), "starship" | "nestterm" | "shell"))
        .unwrap_or_else(|| "shell".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replace_keeps_other_keys() {
        let content = replace("theme=nord\nprompt=shell\n", "theme", "dracula");
        assert_eq!(lookup(&content, "theme"), Some("dracula"));
        assert_eq!(lookup(&content, "prompt"), Some("shell"));
        assert_eq!(content.matches("theme=").count(), 1);
    }
}
