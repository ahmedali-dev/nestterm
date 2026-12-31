//! Names found on this computer: installed packages, services, processes,
//! folders visited before and the shell's history.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

pub type Entry = (String, &'static str, String);

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

fn entries(dir: impl AsRef<Path>) -> Vec<String> {
    let Ok(found) = std::fs::read_dir(dir) else { return Vec::new() };
    found.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

/// The package list of an RPM system, which only `rpm` can read. It takes a
/// moment, so it is kept for a minute and finished in the background if slow.
fn rpm() -> Vec<String> {
    type Kept = Mutex<Option<(Instant, Vec<String>)>>;
    static KEPT: Kept = Mutex::new(None);
    let kept = KEPT.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some((_, names)) = kept.as_ref().filter(|k| k.0.elapsed() < Duration::from_secs(60)) {
        return names.clone();
    }
    if !Path::new("/usr/bin/rpm").exists() {
        return Vec::new();
    }
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let output = Command::new("/usr/bin/rpm")
            .args(["-qa", "--qf", "%{NAME}\n"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        let text = output.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let names: Vec<String> = text.unwrap_or_default().lines().map(str::to_string).collect();
        *KEPT.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), names.clone()));
        _ = send.send(names);
    });
    receive.recv_timeout(Duration::from_millis(700)).unwrap_or_default()
}

fn dpkg() -> Vec<String> {
    parse_dpkg(&read("/var/lib/dpkg/status"))
}

fn parse_dpkg(status: &str) -> Vec<String> {
    status
        .split("\n\n")
        .filter(|block| block.contains("Status: install ok installed"))
        .filter_map(|block| block.lines().find_map(|l| l.strip_prefix("Package: ")))
        .map(str::to_string)
        .collect()
}

/// `name-version-release` folders.
fn pacman() -> Vec<String> {
    entries("/var/lib/pacman/local")
        .iter()
        .filter_map(|dir| dir.rsplitn(3, '-').nth(2).map(str::to_string))
        .collect()
}

fn brew() -> Vec<String> {
    ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"]
        .iter()
        .flat_map(|root| {
            let mut found = entries(format!("{root}/Cellar"));
            found.extend(entries(format!("{root}/Caskroom")));
            found
        })
        .collect()
}

fn flatpak() -> Vec<String> {
    let mut found = entries("/var/lib/flatpak/app");
    found.extend(entries(home().join(".local/share/flatpak/app")));
    found
}

fn pip(cwd: &Path) -> Vec<String> {
    let mut roots: Vec<PathBuf> = ["/usr/lib", "/usr/lib64", "/usr/local/lib"]
        .iter()
        .map(PathBuf::from)
        .collect();
    roots.push(home().join(".local/lib"));
    // A virtual environment replaces the system's packages.
    let local = [".venv", "venv"].iter().map(|v| cwd.join(v)).find(|v| v.is_dir());
    if let Some(venv) = std::env::var_os("VIRTUAL_ENV").map(PathBuf::from).or(local) {
        roots = vec![venv.join("lib")];
    }
    roots
        .iter()
        .flat_map(|root| entries(root).into_iter().map(move |python| root.join(python)))
        .filter(|python| python.to_string_lossy().contains("python"))
        .flat_map(|python| {
            let mut found = entries(python.join("site-packages"));
            found.extend(entries(python.join("dist-packages")));
            found
        })
        .filter_map(|name| {
            let name = name.strip_suffix(".dist-info").or_else(|| name.strip_suffix(".egg-info"))?;
            Some(name.split('-').next()?.to_string())
        })
        .collect()
}

/// The keys of some objects in a project's JSON manifest.
fn manifest(cwd: &Path, file: &str, sections: &[&str]) -> Vec<String> {
    let Some(path) = cwd.ancestors().map(|d| d.join(file)).find(|p| p.is_file()) else {
        return Vec::new();
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&read(path)) else {
        return Vec::new();
    };
    sections
        .iter()
        .filter_map(|section| json.get(section)?.as_object())
        .flat_map(|map| map.keys().cloned())
        .collect()
}

fn node_global() -> Vec<String> {
    let mut found = entries("/usr/lib/node_modules");
    found.extend(entries("/usr/local/lib/node_modules"));
    found.extend(entries(home().join(".npm-global/lib/node_modules")));
    found.retain(|name| !name.starts_with('.'));
    found
}

/// Dependencies named in `Cargo.toml`.
fn crates(cwd: &Path) -> Vec<String> {
    let Some(path) = cwd.ancestors().map(|d| d.join("Cargo.toml")).find(|p| p.is_file()) else {
        return Vec::new();
    };
    let mut inside = false;
    let mut out = Vec::new();
    for line in read(path).lines() {
        if line.starts_with('[') {
            inside = line.contains("dependencies");
        } else if let Some((name, _)) = line.split_once('=').filter(|_| inside) {
            let name = name.trim().split('.').next().unwrap_or_default();
            if !name.is_empty() && !name.starts_with('#') {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// Programs added with `cargo install`.
fn cargo_installed() -> Vec<String> {
    read(home().join(".cargo/.crates.toml"))
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split_once(' ').map(|(n, _)| n.to_string()))
        .collect()
}

fn services(user: bool) -> Vec<String> {
    let dirs = if user {
        vec![home().join(".config/systemd/user"), "/usr/lib/systemd/user".into()]
    } else {
        vec!["/etc/systemd/system".into(), "/usr/lib/systemd/system".into()]
    };
    dirs.iter()
        .flat_map(entries)
        .filter(|name| name.ends_with(".service") || name.ends_with(".timer"))
        .filter(|name| !name.contains('@'))
        .collect()
}

/// Process id and name of everything running (Linux).
fn processes() -> Vec<(String, String)> {
    entries("/proc")
        .into_iter()
        .filter(|name| name.bytes().all(|b| b.is_ascii_digit()))
        .filter_map(|pid| {
            // Kernel threads have no command line.
            if read(format!("/proc/{pid}/cmdline")).is_empty() {
                return None;
            }
            let name = read(format!("/proc/{pid}/comm")).trim().to_string();
            (!name.is_empty()).then_some((pid, name))
        })
        .collect()
}

/// Names which can follow `words`, for commands which act on what is installed.
pub fn installed(words: &[&str], cwd: &Path) -> Vec<Entry> {
    let Some((&program, rest)) = words.split_first() else { return Vec::new() };
    let action = rest.iter().find(|w| !w.starts_with('-')).copied().unwrap_or_default();
    let flag = rest.iter().find(|w| w.starts_with('-')).copied().unwrap_or_default();
    let global = rest.iter().any(|w| matches!(*w, "-g" | "--global"));
    let removes = matches!(action, "remove" | "uninstall" | "rm" | "erase" | "purge");
    let touches = removes || matches!(action, "reinstall" | "upgrade" | "update" | "info" | "show");
    let (names, about) = match program {
        "dnf" | "yum" if touches || action == "downgrade" => (rpm(), "installed package"),
        "rpm" if flag.starts_with("-q") || flag.starts_with("-e") => (rpm(), "installed package"),
        "apt" | "apt-get" if touches => (dpkg(), "installed package"),
        "pacman" if flag.starts_with("-R") || flag.starts_with("-Q") => {
            (pacman(), "installed package")
        },
        "brew" if touches => (brew(), "installed formula"),
        "flatpak" if touches || action == "run" => (flatpak(), "installed app"),
        "pip" | "pip3" if removes || action == "show" => (pip(cwd), "Python package"),
        "npm" | "pnpm" | "yarn" | "bun" if touches => {
            let names = if global {
                node_global()
            } else {
                manifest(cwd, "package.json", &["dependencies", "devDependencies"])
            };
            (names, "package")
        },
        "composer" if touches => {
            (manifest(cwd, "composer.json", &["require", "require-dev"]), "package")
        },
        "cargo" if action == "remove" => (crates(cwd), "dependency"),
        "cargo" if action == "uninstall" => (cargo_installed(), "installed program"),
        "systemctl"
            if matches!(
                action,
                "start" | "stop" | "restart" | "reload" | "status" | "enable" | "disable"
            ) =>
        {
            (services(rest.contains(&"--user")), "service")
        },
        "pkill" | "killall" | "pgrep" => {
            (processes().into_iter().map(|p| p.1).collect(), "process")
        },
        "kill" => {
            let found = processes().into_iter();
            return found.map(|(pid, name)| (pid, "pkg", name)).collect();
        },
        _ => return Vec::new(),
    };
    let mut names = names;
    names.sort();
    names.dedup();
    names.into_iter().map(|name| (name, "pkg", about.to_string())).collect()
}

fn state_file(name: &str) -> Option<PathBuf> {
    alacritty_terminal::settings::directory().map(|dir| dir.join(name))
}

static FOLDERS: Mutex<Option<Vec<String>>> = Mutex::new(None);
const MAX_FOLDERS: usize = 300;

/// Folders the shell has been in, the latest last.
pub fn visited() -> Vec<String> {
    let mut folders = FOLDERS.lock().unwrap_or_else(|e| e.into_inner());
    folders
        .get_or_insert_with(|| {
            if cfg!(test) {
                return Vec::new();
            }
            let text = state_file("folders").map(read).unwrap_or_default();
            text.lines().map(str::to_string).collect()
        })
        .clone()
}

/// Remember that the shell is in `dir`.
pub fn visit(dir: &str) {
    if cfg!(test) || dir == "/" || dir.contains('\n') || Path::new(dir) == home() {
        return;
    }
    let mut folders = visited();
    if folders.last().is_some_and(|last| last == dir) {
        return;
    }
    folders.retain(|folder| folder != dir);
    folders.push(dir.to_string());
    folders.drain(..folders.len().saturating_sub(MAX_FOLDERS));
    if let Some(path) = state_file("folders") {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        if let Ok(mut file) = options.open(path) {
            _ = file.write_all(folders.join("\n").as_bytes());
        }
    }
    *FOLDERS.lock().unwrap_or_else(|e| e.into_inner()) = Some(folders);
}

/// The last part of a file, without reading all of a long one.
fn tail(path: &Path) -> Vec<u8> {
    use std::io::{Read, Seek, SeekFrom};
    let mut bytes = Vec::new();
    if let Ok(mut file) = std::fs::File::open(path) {
        let length = file.metadata().map_or(0, |m| m.len());
        _ = file.seek(SeekFrom::Start(length.saturating_sub(512 * 1024)));
        _ = file.take(512 * 1024).read_to_end(&mut bytes);
    }
    bytes
}

/// zsh stores some bytes as a marker followed by the byte with a bit flipped.
fn parse_zsh_history(bytes: &[u8]) -> Vec<String> {
    let mut plain = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter();
    while let Some(&b) = iter.next() {
        match b {
            0x83 => plain.extend(iter.next().map(|&next| next ^ 32)),
            _ => plain.push(b),
        }
    }
    String::from_utf8_lossy(&plain)
        .lines()
        .map(|line| match line.strip_prefix(": ").and_then(|l| l.split_once(';')) {
            Some((_, command)) => command.to_string(),
            None => line.to_string(),
        })
        // Commands over several lines are left out.
        .filter(|line| !line.ends_with('\\'))
        .collect()
}

fn parse_fish_history(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("- cmd: "))
        .filter(|command| !command.contains("\\n"))
        .map(|command| command.replace("\\\\", "\\"))
        .collect()
}

/// Commands from the history files of zsh, bash and fish.
pub fn shell_history() -> Vec<String> {
    let home = home();
    let mut out = parse_zsh_history(&tail(&home.join(".zsh_history")));
    let bash = tail(&home.join(".bash_history"));
    out.extend(
        String::from_utf8_lossy(&bash).lines().filter(|l| !l.starts_with('#')).map(str::to_string),
    );
    let fish = tail(&home.join(".local/share/fish/fish_history"));
    out.extend(parse_fish_history(&String::from_utf8_lossy(&fish)));
    out
}

/// One list from the shells' history and the terminal's own, newest last,
/// without repeats.
pub fn merge_history(shells: Vec<String>, own: Vec<String>) -> Vec<String> {
    let mut seen = HashMap::new();
    let all: Vec<String> = shells.into_iter().chain(own).collect();
    for (i, command) in all.iter().enumerate() {
        seen.insert(command.as_str(), i);
    }
    let mut out: Vec<String> = all
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.trim().is_empty() && !c.starts_with(' ') && seen[c.as_str()] == *i)
        .map(|(_, c)| c.clone())
        .collect();
    out.drain(..out.len().saturating_sub(3000));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_histories_and_packages() {
        assert_eq!(parse_zsh_history(b": 17:0;ls -a\ncd x\n"), ["ls -a", "cd x"]);
        // U+0645 is D9 85; zsh writes the second byte as 83 A5.
        assert_eq!(parse_zsh_history(b"echo \xd9\x83\xa5\n"), ["echo \u{645}"]);
        assert_eq!(parse_fish_history("- cmd: git status\n  when: 1\n"), ["git status"]);
        let merged = merge_history(vec!["a".into(), "b".into()], vec!["a".into(), " x".into()]);
        assert_eq!(merged, ["b", "a"]);
        let status = "Package: a\nStatus: install ok installed\n\nPackage: b\nStatus: deinstall\n";
        assert_eq!(parse_dpkg(status), ["a"]);

        let dir = tempfile::tempdir().unwrap();
        let json = r#"{"require":{"laravel/framework":"^11"},"require-dev":{"pestphp/pest":"^3"}}"#;
        std::fs::write(dir.path().join("composer.json"), json).unwrap();
        let found = installed(&["composer", "remove"], dir.path());
        assert_eq!(found.len(), 2);
        assert!(installed(&["composer", "require"], dir.path()).is_empty());
    }
}
