//! Commands typed in the input, kept between runs in
//! `~/.config/nestterm/history`, one per line.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// How many commands are kept.
pub const LIMIT: usize = 1000;

/// A command on one line; new lines inside it are escaped.
pub fn encode(command: &str) -> String {
    command.replace('\\', "\\\\").replace('\n', "\\n")
}

pub fn decode(line: &str) -> String {
    let mut command = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (c, c == '\\') {
            (_, true) => match chars.next() {
                Some('n') => command.push('\n'),
                Some(other) => command.push(other),
                None => command.push('\\'),
            },
            (c, false) => command.push(c),
        }
    }
    command
}

/// Only the owner may read what was typed.
fn open(path: &Path, append: bool) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.create(true).write(true).append(append).truncate(!append);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Replace a file which only the owner may read.
pub fn write_private(path: &Path, content: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    open(path, false)?.write_all(content.as_bytes())
}

fn write_all(path: &Path, commands: &[String]) -> io::Result<()> {
    let mut file = open(path, false)?;
    for command in commands {
        writeln!(file, "{}", encode(command))?;
    }
    Ok(())
}

fn load_from(path: &Path) -> Vec<String> {
    let Ok(content) = fs::read_to_string(path) else { return Vec::new() };
    let mut commands: Vec<String> =
        content.lines().filter(|line| !line.is_empty()).map(decode).collect();
    if commands.len() > LIMIT {
        commands.drain(..commands.len() - LIMIT);
        if let Err(err) = write_all(path, &commands) {
            log::warn!("Could not trim history: {err}");
        }
    }
    commands
}

fn append_to(path: &Path, command: &str) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    writeln!(open(path, true)?, "{}", encode(command))
}

fn path() -> Option<std::path::PathBuf> {
    alacritty_terminal::settings::directory().map(|dir| dir.join("history"))
}

pub fn load() -> Vec<String> {
    path().map(|path| load_from(&path)).unwrap_or_default()
}

pub fn append(command: &str) {
    if let Some(Err(err)) = path().map(|path| append_to(&path, command)) {
        log::warn!("Could not save history: {err}");
    }
}

pub fn clear() {
    if let Some(Err(err)) = path().map(|path| write_all(&path, &[])) {
        log::warn!("Could not clear history: {err}");
    }
    with_places(Vec::clear);
    with_runs(Runs::clear);
    for path in [places_path(), runs_path()].into_iter().flatten().filter(|path| path.exists()) {
        _ = fs::remove_file(path);
    }
}

/// Commands which went well, with the folder they ran in, oldest first.
static PLACES: std::sync::Mutex<Option<Vec<(String, String)>>> = std::sync::Mutex::new(None);
const MAX_PLACES: usize = 3000;

fn places_path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    alacritty_terminal::settings::directory().map(|dir| dir.join("places"))
}

fn parse_places(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        .map(|(folder, command)| (folder.to_string(), decode(command)))
        .collect()
}

fn place_line(folder: &str, command: &str) -> String {
    format!("{folder}\t{}", encode(command))
}

fn with_places<T>(f: impl FnOnce(&mut Vec<(String, String)>) -> T) -> T {
    let mut places = PLACES.lock().unwrap_or_else(|e| e.into_inner());
    f(places.get_or_insert_with(|| {
        let Some(path) = places_path() else { return Vec::new() };
        let mut found = parse_places(&fs::read_to_string(&path).unwrap_or_default());
        // The file only grows while running, so it is cut here.
        if found.len() > MAX_PLACES {
            found.drain(..found.len() - MAX_PLACES);
            let lines: Vec<String> = found.iter().map(|(f, c)| place_line(f, c)).collect();
            if let Ok(mut file) = open(&path, false) {
                _ = file.write_all((lines.join("\n") + "\n").as_bytes());
            }
        }
        found
    }))
}

/// The latest run of a command.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    /// Seconds since 1970.
    when: u64,
    exit: i32,
    folder: String,
}

type Runs = std::collections::HashMap<String, Run>;
static RUNS: std::sync::Mutex<Option<Runs>> = std::sync::Mutex::new(None);
const MAX_RUNS: usize = 3000;

fn runs_path() -> Option<std::path::PathBuf> {
    if cfg!(test) {
        return None;
    }
    alacritty_terminal::settings::directory().map(|dir| dir.join("runs"))
}

fn parse_runs(text: &str) -> Runs {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\t');
            let (when, exit) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
            let folder = parts.next()?.to_string();
            Some((decode(parts.next()?), Run { when, exit, folder }))
        })
        .collect()
}

fn run_line(command: &str, run: &Run) -> String {
    format!("{}\t{}\t{}\t{}", run.when, run.exit, run.folder, encode(command))
}

fn with_runs<T>(f: impl FnOnce(&mut Runs) -> T) -> T {
    let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
    f(runs.get_or_insert_with(|| {
        let Some(path) = runs_path() else { return Runs::new() };
        let text = fs::read_to_string(&path).unwrap_or_default();
        let mut found = parse_runs(&text);
        // The file only grows while running, so it is cut here.
        if text.lines().count() > 2 * MAX_RUNS {
            let mut kept: Vec<_> = found.into_iter().collect();
            kept.sort_by_key(|(_, run)| std::cmp::Reverse(run.when));
            kept.truncate(MAX_RUNS);
            if let Ok(mut file) = open(&path, false) {
                let lines: Vec<String> = kept.iter().map(|(c, run)| run_line(c, run)).collect();
                _ = file.write_all((lines.join("\n") + "\n").as_bytes());
            }
            found = kept.into_iter().collect();
        }
        found
    }))
}

fn now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}

/// Remember where and when a command ran, and how it went.
pub fn ran(folder: &str, command: &str, exit: i32) {
    if folder.contains(['\t', '\n']) || command.starts_with(' ') || command.trim().is_empty() {
        return;
    }
    let run = Run { when: now(), exit, folder: folder.to_string() };
    if let Some(Ok(mut file)) = runs_path().map(|path| open(&path, true)) {
        _ = writeln!(file, "{}", run_line(command, &run));
    }
    with_runs(|runs| runs.insert(command.to_string(), run));
}

/// How long ago something was, in words.
pub fn ago(seconds: u64) -> String {
    match seconds {
        0..=59 => "now".to_string(),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s @ 3600..=86_399 => format!("{} h ago", s / 3600),
        s @ 86_400..=172_799 => format!("{} day ago", s / 86_400),
        s => format!("{} days ago", s / 86_400),
    }
}

/// Where a command last ran, how it went and how long ago.
pub fn describe(command: &str, home: &str) -> String {
    let Some(run) = with_runs(|runs| runs.get(command).cloned()) else { return String::new() };
    describe_run(&run, home, now())
}

fn describe_run(run: &Run, home: &str, now: u64) -> String {
    let ago = ago(now.saturating_sub(run.when));
    let failed = match run.exit {
        0 => String::new(),
        super::design::STOPPED => "stopped · ".into(),
        code => format!("exit {code} · "),
    };
    format!("{failed}{} · {ago}", super::warp::tilde(&run.folder, home))
}

/// Remember that `command` was of use in `folder`.
pub fn worked(folder: &str, command: &str) {
    if folder.contains(['\t', '\n']) || command.starts_with(' ') || command.trim().is_empty() {
        return;
    }
    with_places(|places| {
        let entry = (folder.to_string(), command.to_string());
        if places.last() != Some(&entry) {
            places.push(entry);
            if let Some(Ok(mut file)) = places_path().map(|path| open(&path, true)) {
                _ = writeln!(file, "{}", place_line(folder, command));
            }
        }
    });
}

/// Commands which went well in `folder`, newest last.
pub fn here(folder: &str) -> Vec<String> {
    with_places(|places| {
        places.iter().filter(|(place, _)| place == folder).map(|(_, c)| c.clone()).collect()
    })
}

/// What usually comes after the newest command: only what came after it at
/// least twice, and more often than anything else.
pub fn usual_next(history: &[String]) -> Option<String> {
    let last = history.last()?;
    let mut counts: Vec<(&String, usize)> = Vec::new();
    for pair in history.windows(2).filter(|pair| pair[0] == *last && pair[1] != *last) {
        match counts.iter_mut().find(|(command, _)| **command == pair[1]) {
            Some((_, count)) => *count += 1,
            None => counts.push((&pair[1], 1)),
        }
    }
    let (command, count) = counts.iter().max_by_key(|(_, count)| *count)?;
    let rivals = counts.iter().filter(|(_, other)| other == count).count();
    (*count >= 2 && rivals == 1).then(|| command.to_string())
}

/// Commands holding every word of `query`, newest first and each once.
pub fn search<'a>(history: &'a [String], query: &str) -> Vec<&'a String> {
    let query = query.to_lowercase();
    let mut seen = std::collections::HashSet::new();
    history
        .iter()
        .rev()
        .filter(|command| {
            let command = command.to_lowercase();
            query.split_whitespace().all(|word| command.contains(word))
        })
        .filter(|command| seen.insert(command.as_str()))
        .take(200)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_about_the_last_run() {
        let run = Run { when: 1000, exit: 0, folder: "/home/me/app".into() };
        let line = run_line("echo a\nb", &run);
        assert_eq!(parse_runs(&line).get("echo a\nb"), Some(&run));
        assert!(parse_runs("junk\n1\t2\n").is_empty());
        assert_eq!(describe_run(&run, "/home/me", 1030), "~/app · now");
        assert_eq!(describe_run(&run, "/home/me", 1000 + 7200), "~/app · 2 h ago");
        let failed = Run { exit: 2, ..run };
        assert_eq!(describe_run(&failed, "/x", 1000 + 86_400), "exit 2 · /home/me/app · 1 day ago");
    }

    #[test]
    fn learns_what_follows() {
        let run = |text: &str| usual_next(&text.split(',').map(String::from).collect::<Vec<_>>());
        assert_eq!(run("add,commit,ls,add,commit,add").as_deref(), Some("commit"));
        // Once is chance, and a tie is no habit.
        assert_eq!(run("add,commit,add"), None);
        assert_eq!(run("a,b,a,b,a,c,a,c,a"), None);
        assert_eq!(usual_next(&[]), None);
    }

    #[test]
    fn places_round_trip() {
        let line = place_line("/srv/app", "echo a\necho b\tc");
        assert_eq!(line.lines().count(), 1);
        let places = parse_places(&line);
        assert_eq!(places, [("/srv/app".to_string(), "echo a\necho b\tc".to_string())]);
        worked("/places-test", "make");
        worked("/places-test", " secret");
        assert_eq!(here("/places-test"), ["make"]);
        assert!(here("/elsewhere").is_empty());
    }

    #[test]
    fn survives_a_round_trip_and_is_trimmed() {
        let dir = std::env::temp_dir().join(format!("nestterm-history-{}", std::process::id()));
        let path = dir.join("history");
        let odd = "printf 'a\\nb'\necho two";
        append_to(&path, "ls").unwrap();
        append_to(&path, odd).unwrap();
        assert_eq!(load_from(&path), ["ls", odd]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        for i in 0..LIMIT {
            append_to(&path, &i.to_string()).unwrap();
        }
        assert_eq!(load_from(&path).len(), LIMIT);
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), LIMIT);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn search_is_newest_first_without_repeats() {
        let history: Vec<String> = ["git log", "ls", "Git status", "git log"].map(Into::into).into();
        assert_eq!(search(&history, "git"), ["git log", "Git status"]);
        assert_eq!(search(&history, "stat git"), ["Git status"]);
    }
}
