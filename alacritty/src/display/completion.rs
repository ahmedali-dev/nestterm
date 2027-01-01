//! What can complete a line, and what to offer after it.

use super::*;

/// Subcommands of the most used programs.
pub(super) fn subcommands(program: &str) -> &'static [&'static str] {
    match program {
        "git" => &[
            "status", "add", "commit", "push", "pull", "checkout", "switch", "branch", "log",
            "diff", "clone", "merge", "rebase", "stash", "fetch", "remote", "restore", "reset",
            "show", "tag", "init", "revert", "cherry-pick", "blame",
        ],
        "cargo" => &[
            "build", "run", "test", "check", "clippy", "fmt", "add", "update", "clean", "new",
            "init", "doc", "install", "remove", "tree",
        ],
        "docker" => &[
            "ps", "images", "build", "run", "exec", "logs", "stop", "rm", "compose", "pull",
            "push", "start", "restart", "inspect", "volume", "network",
        ],
        "brew" => &["install", "uninstall", "update", "upgrade", "list", "search", "info"],
        "npm" => &["install", "run", "start", "test", "init", "update"],
        _ => &[],
    }
}

/// Commands of the shell itself, which are in no folder.
pub(super) const BUILTINS: [&str; 57] = [
    "alias", "bg", "bind", "break", "builtin", "case", "cd", "command", "continue", "declare",
    "dirs", "disown", "do", "done", "echo", "eval", "exec", "exit", "export", "fc", "fg", "for",
    "function", "getopts", "hash", "help", "history", "if", "jobs", "kill", "let", "local",
    "logout", "popd", "printf", "pushd", "pwd", "read", "readonly", "return", "select", "set",
    "shift", "shopt", "source", "test", "time", "times", "trap", "type", "ulimit", "umask",
    "unalias", "unset", "until", "wait", "while",
];

/// Whether the shell would find something to run under this name.
pub(super) fn known_command(name: &str, shell: &paths::ShellInfo) -> bool {
    // Paths, assignments, brackets and the like cannot be looked up by name.
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
    if name.contains('/') || !name.chars().all(plain) || BUILTINS.contains(&name) {
        return true;
    }
    let programs = if shell.commands.is_empty() { path_commands() } else { &shell.commands };
    programs.iter().any(|program| program == name)
        || shell.functions.iter().any(|function| function == name)
        || shell.aliases.iter().any(|(alias, _)| alias == name)
        || shell.abbreviations.iter().any(|(short, _)| short == name)
}

/// Words given to the same command before, in the order they were typed.
pub(super) fn used_words(history: &[String], line: &[String]) -> Vec<String> {
    let Some(program) = line.first() else { return Vec::new() };
    // After `git checkout`, what was given to `git add` is of no interest.
    let sub = line.get(1).filter(|word| !word.starts_with('-'));
    let mut found = Vec::new();
    // Quoted text would fall into words which mean nothing alone.
    for command in history.iter().filter(|command| !command.contains(['"', '\'', '\\', '\n'])) {
        let mut words = command.split_whitespace();
        if words.next() != Some(program) || sub.is_some_and(|sub| words.next() != Some(sub)) {
            continue;
        }
        found.extend(words.take_while(|word| !["|", "&&", "||", ";", ">"].contains(word)));
    }
    found.into_iter().map(str::to_string).collect()
}

/// Whether a word from an earlier command makes sense by itself. Files are
/// listed from the folder, where it is known that they exist.
pub(super) fn worth_offering(name: &str, line: &[&str]) -> bool {
    let remote = matches!(
        line.first(),
        Some(&("ssh" | "scp" | "ping" | "curl" | "wget" | "dig" | "rsync" | "mosh"))
    );
    let folders = matches!(line.first(), Some(&("cd" | "pushd" | "rmdir" | "z")));
    // These take files, which are listed when they exist.
    let files = [
        "cat", "less", "more", "head", "tail", "bat", "ls", "rm", "cp", "mv", "touch", "mkdir",
        "vim", "vi", "nvim", "nano", "code", "open", "xdg-open", "chmod", "chown", "grep", "wc",
        "stat", "file", "source", "sort", "diff", "tar", "unzip", "zip",
    ];
    !folders
        && !line.first().is_some_and(|program| files.contains(program))
        && name.chars().count() > 1
        && !line.contains(&name)
        && !name.starts_with(['-', '~', '$', '.', '/'])
        && !name.contains([';', '&', '|', '<', '>', '*', '(', ')', '`', '$'])
        && !name.chars().all(|c| c.is_ascii_digit())
        && (remote || !name.contains(['.', '/']))
}

/// What was probably meant by a command which failed for a slip of the finger.
pub(super) fn correction(
    command: &str,
    code: i32,
    history: &[String],
    cwd: Option<&str>,
    shell: &paths::ShellInfo,
) -> Option<String> {
    if command.contains(['|', '&', ';', '\n', '"', '\'']) {
        return None;
    }
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let used = complete::by_use(history.iter().filter_map(|h| h.split_whitespace().next()));
    // The one used most; else swapped letters, the commonest slip.
    let best = |names: &mut dyn Iterator<Item = &str>, typed: &str| -> Option<String> {
        let letters = |word: &str| {
            let mut letters: Vec<char> = word.chars().collect();
            letters.sort_unstable();
            letters
        };
        names
            .filter(|name| complete::one_slip(name, typed))
            .min_by_key(|name| {
                let place = used.iter().position(|word| word == name).unwrap_or(usize::MAX);
                (place, letters(name) != letters(typed), name.len())
            })
            .map(str::to_string)
    };
    if code == 127 {
        if known_command(program, shell) {
            return None;
        }
        let programs = if shell.commands.is_empty() { path_commands() } else { &shell.commands };
        let mut names = programs
            .iter()
            .chain(&shell.functions)
            .chain(shell.aliases.iter().map(|(name, _)| name))
            .map(String::as_str)
            .chain(BUILTINS);
        let fixed = best(&mut names, program)?;
        return Some(command.replacen(program, &fixed, 1));
    }
    let word = words.next().filter(|_| code != 0)?;
    if program == "cd" && words.next().is_none() && !word.contains(['/', '~', '$', '\\']) {
        let names: Vec<String> = std::fs::read_dir(cwd?)
            .ok()?
            .flatten()
            .take(2000)
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        let fixed = best(&mut names.iter().map(String::as_str), word)?;
        return Some(format!("cd {}", paths::escape(&fixed, None)));
    }
    let subs = subcommands(program);
    if subs.is_empty() || subs.contains(&word) {
        return None;
    }
    let fixed = best(&mut subs.iter().copied(), word)?;
    let (head, rest) = command.split_at(command.find(program)? + program.len());
    Some(head.to_string() + &rest.replacen(word, &fixed, 1))
}

/// Whether only a folder can come next, right after `cd `.
pub(super) fn wants_folder(line: &str) -> bool {
    let segment = line.rsplit(['|', '&', ';']).next().unwrap_or_default().trim_start();
    segment.ends_with(' ') && matches!(segment.trim_end(), "cd" | "pushd" | "rmdir")
}

/// Actions matching what was typed, best first. Loose matches are only shown
/// when nothing matches well.
pub(super) fn find_actions(all: Vec<paths::Entry>, query: &str) -> Vec<paths::Entry> {
    let query = query.trim();
    if query.is_empty() {
        return all;
    }
    let mut found: Vec<(u8, paths::Entry)> = all
        .into_iter()
        .filter_map(|entry| {
            let title = complete::fuzzy(&entry.0, query);
            let about = complete::fuzzy(&entry.2, query).filter(|&s| s < complete::LOOSE);
            Some((title.into_iter().chain(about.map(|s| s + 3)).min()?, entry))
        })
        .collect();
    let best = found.iter().map(|(score, _)| *score).min().unwrap_or_default();
    found.retain(|(score, _)| *score < complete::LOOSE || best >= complete::LOOSE);
    found.sort_by_key(|(score, _)| *score);
    found.into_iter().map(|(_, entry)| entry).collect()
}

/// Whether the files a command only reads are in this folder. Anything which is
/// not a plain name is trusted.
pub(super) fn files_exist(command: &str, cwd: Option<&str>) -> bool {
    let Some(cwd) = cwd.map(std::path::Path::new).filter(|cwd| cwd.is_dir()) else { return true };
    let mut words = command.split_whitespace();
    let reads = ["cat", "less", "more", "head", "tail", "bat", "wc", "stat", "file", "source"];
    if !words.next().is_some_and(|program| reads.contains(&program)) {
        return true;
    }
    let special = |c: char| "\"'\\$*?[]{}()<>|&;`~=".contains(c);
    words
        .take_while(|word| !word.contains(special))
        .filter(|word| !word.starts_with(['-', '+']) && !word.chars().all(|c| c.is_ascii_digit()))
        .all(|word| cwd.join(word).exists())
}

pub fn palette_actions() -> Vec<(String, &'static str, String)> {
    let mut actions = Vec::new();
    actions.extend([
        ("New tab".to_string(), "action", "Open a new tab".to_string()),
        ("Close tab".to_string(), "action", "Close this tab".to_string()),
        ("Split right".to_string(), "tabs", "Another shell beside this one".to_string()),
        ("Split down".to_string(), "tabs", "Another shell below this one".to_string()),
        ("Zoom pane".to_string(), "tabs", "Give it the whole tab, or back".to_string()),
        ("Close pane".to_string(), "tabs", "Close the one in use".to_string()),
        ("Rename tab".to_string(), "tabs", "Or double click it".to_string()),
        ("Settings".to_string(), "action", "Open the settings panel".to_string()),
        ("Open settings file".to_string(), "action", "In your text editor".to_string()),
        ("Keyboard shortcuts".to_string(), "action", "See every shortcut".to_string()),
        ("Input: Center or bottom".to_string(), "action", "Move the command input".to_string()),
        ("Tabs: Top".to_string(), "tabs", "Tabs across the top".to_string()),
        ("Tabs: Side".to_string(), "tabs", "Vertical tabs".to_string()),
        ("Tabs: Hidden".to_string(), "tabs", "Show them again with the corner button".to_string()),
        ("Background: Aurora".to_string(), "image", "Built-in gradient".to_string()),
        ("Background: Dusk".to_string(), "image", "Built-in gradient".to_string()),
        ("Background: Image path in input".to_string(), "image", "Type a PNG or JPEG path first".to_string()),
        ("Background: Stronger".to_string(), "image", "Show more of the image".to_string()),
        ("Background: Fainter".to_string(), "image", "Show less of the image".to_string()),
        ("Background: None".to_string(), "image", "Remove the image".to_string()),
        ("New window".to_string(), "action", "Open a new window".to_string()),
        ("Search output".to_string(), "action", "Find in terminal output".to_string()),
        ("Go to last failed command".to_string(), "blocks", "Again for the one before".to_string()),
        ("Select last block".to_string(), "blocks", "Then Enter lists what it can do".to_string()),
        ("Clear history".to_string(), "action", "Clear scrollback".to_string()),
        ("Forget typed commands".to_string(), "action", "Empty the saved history".to_string()),
        ("Save this command".to_string(), "saved", "Or the last one, under a name".to_string()),
        ("Edit saved commands".to_string(), "saved", "Change or remove them".to_string()),
        ("Search history".to_string(), "action", "Find an earlier command".to_string()),
        ("Toggle command input".to_string(), "action", "Show or hide the editor".to_string()),
        ("Copy last command".to_string(), "action", "Copy the latest command".to_string()),
        ("Rerun last command".to_string(), "action", "Insert the latest command".to_string()),
        ("Style: Warp".to_string(), "style", "Flat input like Warp".to_string()),
        ("Style: Lean".to_string(), "style", "Starship-like prompt".to_string()),
        ("Style: Powerline".to_string(), "style", "Filled segments".to_string()),
        ("Style: Arrow".to_string(), "style", "robbyrussell-like".to_string()),
        ("Style: Boxed".to_string(), "style", "Box frame prompt".to_string()),
        ("Style: Connected".to_string(), "style", "Two-line connected".to_string()),
        ("Style: Shell".to_string(), "style", "Your shell prompt (restart to restore)".to_string()),
        ("Prompt: Starship".to_string(), "prompt", "For new windows".to_string()),
        ("Prompt: NestTerm".to_string(), "prompt", "For new windows".to_string()),
        ("Prompt: My shell".to_string(), "prompt", "For new windows".to_string()),
        ("Theme: Default".to_string(), "theme", "Colours from your config".to_string()),
        ("Blocks: Flat".to_string(), "blocks", "Quiet panels, red on failure".to_string()),
        ("Blocks: Warp".to_string(), "blocks", "Divider and header".to_string()),
        ("Blocks: Rail".to_string(), "blocks", "Left rail border".to_string()),
        ("Blocks: Card".to_string(), "blocks", "Card border".to_string()),
        ("Blocks: Tab".to_string(), "blocks", "Tab border".to_string()),
        ("Blocks: Divider".to_string(), "blocks", "Divider line".to_string()),
        ("Blocks: None".to_string(), "blocks", "No block borders".to_string()),
        ("Copy last output".to_string(), "blocks", "Copy the latest output".to_string()),
        ("Bookmark last block".to_string(), "blocks", "Toggle bookmark".to_string()),
    ]);
    actions.extend(
        theme::all()
            .iter()
            .map(|t| (format!("Theme: {}", t.name), "theme", "Colour theme".to_string())),
    );
    actions
}

/// The keys of a palette action, where it has some.
pub(super) fn palette_shortcut(action: &str) -> Option<String> {
    let mac = cfg!(target_os = "macos");
    let cmd = if mac { "Cmd+" } else { "Ctrl+Shift+" };
    let key = match action {
        "New tab" => "T",
        "Close tab" => "W",
        "Settings" => ",",
        "Keyboard shortcuts" => "/",
        "Input: Center or bottom" => "J",
        "Toggle command input" => "I",
        "Search history" => return Some("Ctrl+R".into()),
        "Search output" => "F",
        "Split right" => "D",
        "Split down" => "S",
        "Zoom pane" => "Enter",
        "Select last block" => "↑",
        _ => return None,
    };
    Some(format!("{cmd}{key}"))
}

/// Shared popup scroll window: drawing and mouse clicks must agree.
pub fn popup_start(sel: usize, len: usize, visible: usize) -> usize {
    // The selection stays on screen even when only one or two entries fit.
    sel.saturating_sub(visible.saturating_sub(1).min(3)).min(len.saturating_sub(visible))
}

pub(super) fn path_commands() -> &'static Vec<String> {
    static CACHE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| paths::programs(&std::env::var("PATH").unwrap_or_default()))
}

#[cfg(test)]
pub fn completion_candidates(
    text: &str,
    history: &[String],
) -> Vec<(String, &'static str, String)> {
    completion_candidates_in(text, history, None, &Default::default())
}

pub fn completion_candidates_in(
    text: &str,
    history: &[String],
    shell_cwd: Option<&str>,
    shell: &paths::ShellInfo,
) -> Vec<(String, &'static str, String)> {
    let paths::Word { start, text: word, command, .. } = paths::last_word(text);
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/"));
    let cwd = shell_cwd
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| std::env::current_dir().unwrap_or(home));
    let mut out: Vec<(String, &'static str, String)> = Vec::new();
    // Words of earlier commands, the most used first.
    let mut used = complete::by_use(history.iter().filter_map(|h| h.split_whitespace().next()));
    let push_desc = |out: &mut Vec<(String, &'static str, String)>,
                     cand: String,
                     kind: &'static str,
                     desc: String| {
        if !out.iter().any(|(c, _, _)| *c == cand) && out.len() < 2000 {
            out.push((cand, kind, desc));
        }
    };
    let push = |out: &mut Vec<(String, &'static str, String)>, cand: String, kind: &'static str| {
        push_desc(out, cand, kind, String::new());
    };
    // Of another computer, only what was typed there is known.
    if shell_cwd.is_some_and(is_remote) {
        let words: Vec<String> = text[..start].split_whitespace().map(String::from).collect();
        if !command {
            let earlier = used_words(history, &words);
            used = complete::by_use(earlier.iter().map(String::as_str));
        }
        for name in used.iter().filter(|name| complete::score(name, &word).is_some()) {
            push(&mut out, name.clone(), "hist");
        }
        return ranked(out, &word, &used);
    }
    if word.starts_with('$') && !word.contains('/') {
        return paths::variables(&word);
    }
    // `./target/release/app`, `~/bin/tool`: a program named by its path.
    if command && paths::is_path(&word) {
        return paths::path_entries(&word, &cwd, paths::Wanted::Runnable);
    }
    if command {
        // `done` is finished, not the start of `dnsdomainname`.
        if paths::is_keyword(&word) {
            return out;
        }
        if word.is_empty() {
            for name in &used {
                push(&mut out, name.clone(), "hist");
            }
            for (name, value) in &shell.aliases {
                push_desc(&mut out, name.clone(), "alias", value.clone());
            }
            for b in [
                "cd", "ls", "git", "docker", "cargo", "brew", "npm", "python3", "uname", "echo",
                "cat", "grep", "find", "ssh", "curl", "open", "clear", "history",
            ] {
                push(&mut out, b.to_string(), "cmd");
            }
            return out;
        }
        let matches = |c: &str| complete::score(c, &word).is_some();
        for (name, value) in shell.aliases.iter().filter(|(n, _)| matches(n)) {
            push_desc(&mut out, name.clone(), "alias", value.clone());
        }
        for name in shell.functions.iter().filter(|n| matches(n)) {
            push(&mut out, name.clone(), "func");
        }
        // A name which is no command was a slip, and is not offered again.
        for name in used.iter().filter(|name| matches(name) && !paths::is_path(name)) {
            if known_command(name, shell) {
                push(&mut out, name.clone(), "hist");
            }
        }
        for b in [
            "cd", "ls", "echo", "export", "source", "alias", "exit", "history", "jobs", "fg", "bg",
            "kill", "pwd", "type", "which", "open", "clear",
        ] {
            if matches(b) {
                push(&mut out, b.to_string(), "cmd");
            }
        }
        // The shell's own PATH knows more than the terminal's.
        let programs =
            if shell.commands.is_empty() { path_commands() } else { &shell.commands };
        // `docker` before `docker-proxy`: the plain name is what is wanted.
        let mut found: Vec<&String> = programs.iter().filter(|c| matches(c)).collect();
        found.sort_by_key(|name| (name.len(), *name));
        for name in found {
            push(&mut out, name.clone(), "cmd");
        }
        with_typos(&mut out, programs.iter(), &word, "cmd");
        if out.is_empty() {
            return paths::path_entries(&word, &cwd, paths::Wanted::Runnable);
        }
        return ranked(out, &word, &used);
    }
    // Option completion from `<cmd> --help` (e.g. docker --help).
    let segment = text[..start].rsplit(['|', '&', ';']).next().unwrap_or_default();
    let mut before_words: Vec<String> =
        segment.split_whitespace().map(|w| w.to_string()).collect();
    // `g checkout` completes like `git checkout`.
    if let Some((_, value)) =
        before_words.first().and_then(|w| shell.aliases.iter().find(|(a, _)| a == w))
    {
        let expanded: Vec<String> = value
            .trim_matches(['\'', '"'])
            .split_whitespace()
            .map(str::to_string)
            .collect();
        before_words.splice(..1, expanded);
    }
    // `sudo git che` completes like `git che`.
    let skip = before_words
        .iter()
        .take_while(|w| {
            matches!(w.as_str(), "sudo" | "time" | "nohup" | "nice" | "env" | "command" | "exec")
                || paths::BEFORE_COMMAND.contains(&w.as_str())
                || w.split_once('=').is_some_and(|(name, _)| !name.starts_with('-'))
        })
        .count();
    before_words.drain(..skip);
    let earlier = used_words(history, &before_words);
    used = complete::by_use(earlier.iter().map(String::as_str));
    if word.starts_with('-') && !before_words.is_empty() {
        let path = options::command_path(&before_words);
        let found = path.map(|path| help_candidates(&path).0).unwrap_or_default();
        let nothing = found.is_empty();
        for (opt, desc) in found {
            // An option already on the line is not offered again.
            let there = before_words.contains(&opt);
            if !there && complete::score(&opt, &word).is_some() {
                push_desc(&mut out, opt, "option", desc);
            }
        }
        // Nearly every program knows these.
        if nothing {
            for opt in ["--help", "--version"] {
                if complete::score(opt, &word).is_some() {
                    push(&mut out, opt.to_string(), "option");
                }
            }
        }
        return ranked(out, &word, &used);
    }
    if before_words.last().is_some_and(|w| w == "-m")
        && before_words.first().is_some_and(|w| w.starts_with("python"))
    {
        for (module, desc) in options::PYTHON_MODULES {
            if complete::score(module, &word).is_some() {
                push_desc(&mut out, module.to_string(), "cmd", desc.to_string());
            }
        }
        return ranked(out, &word, &used);
    }
    // Branches, scripts and artisan commands of the project.
    let words: Vec<&str> = before_words.iter().map(String::as_str).collect();
    for (cand, kind, desc) in complete::project_candidates(&words, &cwd) {
        if complete::score(&cand, &word).is_some() {
            push_desc(&mut out, cand, kind, desc);
        }
    }
    // Packages, services and processes already on this computer.
    for (cand, kind, desc) in sources::installed(&words, &cwd) {
        if complete::score(&cand, &word).is_some() {
            push_desc(&mut out, cand, kind, desc);
        }
    }
    if out.first().is_some_and(|entry| entry.1 == "pkg") {
        return ranked(out, &word, &used);
    }
    // Only a script or artisan command can follow these.
    if !out.is_empty() && matches!(words.last(), Some(&("run" | "artisan" | "run-script"))) {
        return ranked(out, &word, &used);
    }
    // Subcommands from --help parsing.
    let known_sub = before_words.len() == 1
        || before_words.get(..2).is_some_and(|w| {
            help_candidates(&w[..1]).1.iter().any(|(name, _)| *name == w[1])
        });
    if !before_words.is_empty() && before_words.len() <= 2 && known_sub {
        let (_, commands) = help_candidates(&before_words);
        for (c, desc) in commands {
            // fish writes some arguments as code to run, such as `(__helper)`.
            // A lone `-` or an option is not a subcommand.
            let code = c.contains(['(', ')', '$']) || c.starts_with('-');
            if !code && complete::score(&c, &word).is_some() {
                push_desc(&mut out, c, "cmd", desc);
            }
        }
    }
    // Subcommands.
    let prev = words.last().copied().unwrap_or("");
    let subs = subcommands(prev);
    for s in subs {
        if complete::score(s, &word).is_some() {
            push(&mut out, s.to_string(), "cmd");
        }
    }
    let names: Vec<String> = subs.iter().map(|s| s.to_string()).collect();
    with_typos(&mut out, names.iter(), &word, "cmd");
    // Hosts, branches and other names given to the same command before.
    for name in used.iter().filter(|name| worth_offering(name, &words)).take(40) {
        let fits = complete::score(name, &word).is_some_and(|score| score < 2);
        if fits && out.iter().filter(|entry| entry.1 == "used").count() < 5 {
            push(&mut out, name.clone(), "used");
        }
    }
    // Files and folders; some commands only take folders.
    let folders = matches!(words.first(), Some(&("cd" | "rmdir" | "pushd")));
    let wanted = if folders { paths::Wanted::Folders } else { paths::Wanted::All };
    let mut found = paths::path_entries(&word, &cwd, wanted);
    // Scripts the program can run come before other files.
    let endings = words.first().map_or(&[][..], |w| complete::script_endings(w));
    if words.len() == 1 && !endings.is_empty() {
        found.sort_by_key(|(path, kind, _)| {
            *kind != "dir" && !endings.iter().any(|ending| path.ends_with(ending))
        });
        found.sort_by_key(|(_, kind, _)| *kind != "dir");
    }
    for (path, kind, _) in found {
        push(&mut out, path, kind);
    }
    // What the line names already is rarely wanted twice.
    let (again, out): (Vec<_>, Vec<_>) = out
        .into_iter()
        .partition(|(name, kind, _)| matches!(*kind, "file" | "exec") && words.contains(&name.as_str()));
    let mut out = sectioned(ranked(out, &word, &used));
    out.extend(again);
    // Folders visited before, found by name from anywhere.
    if matches!(words.first(), Some(&("cd" | "pushd" | "z"))) && !word.contains('/') {
        out.extend(recent_folders(&word, &cwd, &sources::visited(), &home_dir()));
    }
    out
}

pub fn home_dir() -> std::path::PathBuf {
    std::env::var_os("HOME").map(Into::into).unwrap_or_else(|| "/".into())
}

/// The latest folders whose name matches, written from `~` where possible.
pub(super) fn recent_folders(
    typed: &str,
    cwd: &std::path::Path,
    visited: &[String],
    home: &std::path::Path,
) -> Vec<(String, &'static str, String)> {
    visited
        .iter()
        .rev()
        .map(std::path::Path::new)
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
            typed.is_empty() || complete::score(&name, typed).is_some_and(|score| score < 3)
        })
        // What is right here is listed already.
        .filter(|path| path.parent() != Some(cwd) && *path != cwd && path.is_dir())
        .take(5)
        .map(|path| {
            let shown = match path.strip_prefix(home) {
                Ok(rest) => format!("~/{}/", rest.display()),
                Err(_) => format!("{}/", path.display()),
            };
            (shown, "recent", "visited before".to_string())
        })
        .collect()
}

/// The rest of the latest command which starts with `typed`. A command which
/// once followed the one just run is preferred, and `cd` into a folder which
/// is not here is passed over.
pub(super) fn history_suggestion(
    history: &[String],
    here: &[String],
    typed: &str,
    cwd: Option<&str>,
    known: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let usable = |command: &str| {
        if command.len() <= typed.len() || !command.starts_with(typed) {
            return false;
        }
        match (command.strip_prefix("cd "), cwd) {
            // Nor is there any use in going where we are.
            (Some(dir), Some(cwd)) if dir.starts_with(['~', '/']) => {
                let dir = dir.trim_end_matches('/').replace('\\', "");
                warp::tilde(cwd, &home_dir().to_string_lossy()) != dir && cwd != dir
            },
            // Only plain relative names can be checked.
            (Some(dir), Some(cwd)) if !dir.starts_with(['~', '/', '-', '$', '"', '\'']) => {
                !std::path::Path::new(cwd).is_dir()
                    || std::path::Path::new(cwd).join(dir.replace('\\', "")).is_dir()
                    || dir.contains([' ', ';', '&'])
            },
            _ => true,
        }
    };
    // Mistyped names stay in the history, but are not suggested.
    let usable = |command: &str| {
        usable(command) && files_exist(command, cwd) && command.split_whitespace().next().is_some_and(known)
    };
    let followed = history.last().and_then(|last| {
        let at = (1..history.len())
            .rev()
            .find(|&i| history[i - 1] == *last && usable(&history[i]))?;
        Some(&history[at])
    });
    // What went well in this folder comes before what ran elsewhere.
    let found = followed
        .or_else(|| here.iter().rev().find(|command| usable(command)))
        .or_else(|| history.iter().rev().find(|command| usable(command)))?;
    Some(found[typed.len()..].to_string())
}

/// The terminal's own history, with the shells' underneath if wanted.
pub(super) fn loaded_history() -> Vec<String> {
    let own = history::load();
    if cfg!(test) || !learn::SHELL_HISTORY.get() {
        return own;
    }
    sources::merge_history(sources::shell_history(), own)
}

/// The heading a kind of entry is listed under.
pub fn section(kind: &str) -> &'static str {
    match kind {
        "dir" | "file" | "exec" => "Files and folders",
        "recent" => "Recent folders",
        "branch" => "Branches",
        "script" => "Scripts",
        "option" => "Options",
        "pkg" => "Installed",
        "host" => "Hosts",
        "used" => "Used before",
        _ => "Commands",
    }
}

/// Keep each section together, in the order of their best entries.
pub(super) fn sectioned(out: Vec<paths::Entry>) -> Vec<paths::Entry> {
    let mut order: Vec<&str> = Vec::new();
    for entry in &out {
        if !order.contains(&section(entry.1)) {
            order.push(section(entry.1));
        }
    }
    let mut out = out;
    out.sort_by_key(|entry| order.iter().position(|&s| s == section(entry.1)));
    out
}

/// Names one slip away (`gti`), when nothing starts with what was typed.
pub(super) fn with_typos<'a>(
    out: &mut Vec<paths::Entry>,
    names: impl Iterator<Item = &'a String>,
    typed: &str,
    kind: &'static str,
) {
    if out.iter().any(|entry| complete::score(&entry.0, typed).is_some_and(|s| s < 2)) {
        return;
    }
    for name in names.filter(|name| complete::one_slip(name, typed)) {
        if !out.iter().any(|entry| entry.0 == *name) {
            out.push((name.clone(), kind, String::new()));
        }
    }
}

/// Best matches first, keeping the source order among equals.
pub(super) fn ranked(
    mut out: Vec<(String, &'static str, String)>,
    typed: &str,
    used: &[String],
) -> Vec<(String, &'static str, String)> {
    let places: std::collections::HashMap<&str, usize> =
        used.iter().enumerate().map(|(i, word)| (word.as_str(), i)).collect();
    // Paths are already filtered by their last part.
    out.sort_by_cached_key(|(c, _, _)| {
        // A name still being typed is one letter short, which is no slip.
        let score = match complete::score(c, typed) {
            Some(0) => 0,
            _ if complete::one_slip(c, typed) => 1,
            score => score.unwrap_or(1),
        };
        // The very word comes first, then what is used most.
        (c != typed, score, places.get(c.as_str()).copied().unwrap_or(usize::MAX))
    });
    out.truncate(200);
    out
}

pub(super) type DescribedCandidates = (Vec<(String, String)>, Vec<(String, String)>);

pub(super) fn help_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Forget what was learnt, after a change to where it is learnt from.
pub(super) fn forget_options() {
    if let Ok(mut cache) = help_cache().lock() {
        cache.clear();
    }
}

/// Static completion specs (no process execution).
pub fn static_spec(cmd: &str) -> String {
    match cmd {
        "docker" => "Commands:\n  run         Create and run a new container from an image\n  exec        Execute a command in a running container\n  ps          List containers\n  build       Build an image from a Dockerfile\n  bake        Build from a file\n  pull        Download an image from a registry\n  push        Upload an image to a registry\n  images      List images\n  login       Authenticate to a registry\n  logout      Log out from a registry\n  search      Search Docker Hub for images\n  version     Show the Docker version information\n  info        Display system-wide information\n  compose     Docker Compose\n  container   Manage containers\n  image       Manage images\n  volume      Manage volumes\n  network     Manage networks\nOptions:\n      --help          Print usage\n      --version       Print version\n  -H, --host          Daemon socket to connect to\n      --context       Name of the context to use\n      --config        Location of client config files\n      --debug         Enable debug mode\n".to_string(),
        "uname" => "usage: uname [-amnoprsv]\n".to_string(),
        "ls" => "usage: ls [-ABCFGHLOPRSTUWabcdefghiklmnopqrstuvwxy1]\n".to_string(),
        "git" => "Commands:\n  clone       Clone a repository\n  init        Create an empty repository\n  add         Add file contents to the index\n  commit      Record changes\n  status      Show working tree status\n  push        Update remote refs\n  pull        Fetch and integrate\n  branch      List branches\n  checkout    Switch branches\n  log         Show commit logs\n  diff        Show changes\n  merge       Join histories\n  rebase      Reapply commits\n  stash       Stash changes\nOptions:\n      --help          Print usage\n      --version       Print version\n".to_string(),
        _ => String::new(),
    }
}

/// Parse fish completion file for a command: options + descriptions.
/// Covers most commands on macOS/Linux where fish is installed.
pub fn fish_candidates(cmd: &str) -> DescribedCandidates {
    // Parsed once: this is asked for on nearly every keystroke.
    if let Some(found) = fish_cache().lock().ok().and_then(|cache| cache.get(cmd).cloned()) {
        return found;
    }
    let found = read_fish_file(cmd);
    if let Ok(mut cache) = fish_cache().lock() {
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(cmd.to_string(), found.clone());
    }
    found
}

pub(super) fn fish_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, DescribedCandidates>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(super) fn read_fish_file(cmd: &str) -> DescribedCandidates {
    if cmd.is_empty() || !cmd.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c)) {
        return (Vec::new(), Vec::new());
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
    let dirs = [
        home.join(".config/fish/completions"),
        std::path::PathBuf::from("/opt/homebrew/share/fish/completions"),
        std::path::PathBuf::from("/usr/local/share/fish/completions"),
        std::path::PathBuf::from("/usr/share/fish/completions"),
        std::path::PathBuf::from("/usr/share/fish/vendor_completions.d"),
        home.join(".local/share/fish/vendor_completions.d"),
    ];
    // Folders the running fish reports, such as those its plugins added.
    let dirs = dirs.into_iter().chain(learn::folders());
    let mut options = Vec::new();
    let mut commands = Vec::new();
    for dir in dirs {
        let Ok(text) = std::fs::read_to_string(dir.join(format!("{cmd}.fish"))) else {
            continue;
        };
        // Where a file marks which arguments are subcommands, take only those;
        // the others belong after some subcommand (`git stash save`).
        let is_top_level = |line: &str| {
            line.contains("needs_command") || line.contains("__fish_use_subcommand")
        };
        let marked = text.lines().any(|line| line.contains(" -a ") && is_top_level(line));
        for line in text.lines() {
            let line = line.trim();
            if !line.starts_with("complete ") {
                continue;
            }
            let desc = line
                .split("-d ")
                .nth(1)
                .map(|d| {
                    d.trim()
                        .trim_matches(|c| c == '\'' || c == '"')
                        .chars()
                        .take(64)
                        .collect::<String>()
                })
                .unwrap_or_default();
            // Values listed for an option (`ls --format across`) are not
            // arguments of the command itself.
            let for_option = line.split_whitespace().any(|tok| {
                matches!(tok, "-s" | "-l" | "-o" | "--short-option" | "--long-option" | "--old-option")
            });
            let mut toks = line.split_whitespace().peekable();
            while let Some(tok) = toks.next() {
                match tok {
                    "-s" | "--short-option" => {
                        if let Some(v) = toks.next() {
                            options.push((format!("-{v}"), desc.clone()));
                        }
                    },
                    "-l" | "--long-option" => {
                        if let Some(v) = toks.next() {
                            options.push((format!("--{v}"), desc.clone()));
                        }
                    },
                    "-a" | "--arguments" if !for_option && (!marked || is_top_level(line)) => {
                        if let Some(v) = toks.next() {
                            let v = v.trim_matches(|c| c == '\'' || c == '"');
                            if !v.is_empty() && !v.contains('$') {
                                commands.push((v.to_string(), desc.clone()));
                            }
                        }
                    },
                    _ => {},
                }
            }
        }
        break;
    }
    options.sort();
    options.dedup();
    commands.sort();
    commands.dedup();
    (options, commands)
}

/// Parse `<cmd> --help` (fallback `-h`) for options/subcommands + descriptions.
pub fn help_candidates(cmd_path: &[String]) -> DescribedCandidates {
    if cmd_path.is_empty() || cmd_path.len() > 4 {
        return (Vec::new(), Vec::new());
    }
    let key = cmd_path.join(" ");
    let kept = || help_cache().lock().ok().and_then(|cache| cache.get(&key).cloned());
    if let Some(found) = kept() {
        return found;
    }
    // Keys typed while a manual is being read wait for the same one.
    static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _reading = READING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = kept() {
        return found;
    }
    // Safety: never execute commands for completion. Static specs + fish files only.
    // They describe the program itself, not what follows `git add`.
    let text = if cmd_path.len() == 1 { static_spec(&cmd_path[0]) } else { String::new() };
    let mut options: Vec<(String, String)> = Vec::new();
    let mut commands: Vec<(String, String)> = Vec::new();
    let mut in_commands = false;
    let clean_desc = |d: &str| -> String {
        d.trim().trim_start_matches(|c| "-: ".contains(c)).chars().take(64).collect()
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.ends_with("Commands:") || trimmed == "Commands:" {
            in_commands = true;
            continue;
        }
        if in_commands && line.starts_with(char::is_whitespace) && !trimmed.is_empty() {
            let mut parts = trimmed.splitn(2, "  ");
            let word = parts.next().unwrap_or("").trim();
            let desc = clean_desc(parts.next().unwrap_or(""));
            if !word.is_empty()
                && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !commands.iter().any(|(c, _)| c == word)
            {
                commands.push((word.to_string(), desc));
            }
            continue;
        }
        if in_commands && !trimmed.is_empty() && !line.starts_with(char::is_whitespace) {
            in_commands = false;
        }
        // Description: text after 2+ spaces following the option area.
        let desc = line.split_once("  ").map(|(_, d)| clean_desc(d)).unwrap_or_default();
        for tok in line.split(|c: char| c.is_whitespace() || c == ',' || c == '=') {
            let tok = tok.trim_matches(|c| "[]()<>|".contains(c));
            if tok.starts_with("--") && tok.len() > 2 {
                if !options.iter().any(|(o, _)| o == tok) {
                    options.push((tok.to_string(), desc.clone()));
                }
            } else if tok.starts_with('-')
                && tok.len() >= 2
                && tok[1..].chars().all(|c| c.is_ascii_alphabetic())
            {
                for c in tok[1..].chars() {
                    let opt = format!("-{c}");
                    if !options.iter().any(|(o, _)| *o == opt) {
                        options.push((opt, desc.clone()));
                    }
                }
            }
        }
    }
    // Fish lists every option of a program under its name, so they only stand
    // in for a subcommand when nothing better is known.
    let (fish_opts, fish_cmds) = fish_candidates(&cmd_path[0]);
    let listed = options::known(&key);
    let complete = listed.is_some();
    if let Some(listed) = listed {
        options = listed;
    } else if cmd_path.len() > 1 || (options.is_empty() && fish_opts.is_empty()) {
        options = options::manual(cmd_path);
    }
    // Completion files of zsh, then the program's own help if allowed.
    if !complete && cfg!(not(test)) {
        let zsh = if cmd_path.len() == 1 { learn::zsh_options(&cmd_path[0]) } else { Vec::new() };
        let help = learn::help_text(cmd_path);
        for (opt, desc) in zsh.into_iter().chain(options::parse_manual(&help)) {
            match options.iter_mut().find(|(o, _)| *o == opt) {
                Some((_, d)) if d.is_empty() => *d = desc,
                None => options.push((opt, desc)),
                _ => (),
            }
        }
        for (c, desc) in learn::parse_subcommands(&help) {
            if !commands.iter().any(|(o, _)| *o == c) {
                commands.push((c, desc));
            }
        }
    }
    let fish_opts = if options.is_empty() || cmd_path.len() == 1 { fish_opts } else { Vec::new() };
    for (opt, desc) in fish_opts {
        match options.iter_mut().find(|(o, _)| *o == opt) {
            Some((_, d)) if d.is_empty() => *d = desc,
            None => options.push((opt, desc)),
            _ => {},
        }
    }
    // Subcommands of the program itself don't apply after one of them.
    for (c, desc) in fish_cmds.into_iter().filter(|_| cmd_path.len() == 1) {
        match commands.iter_mut().find(|(o, _)| *o == c) {
            Some((_, d)) if d.is_empty() => *d = desc,
            None => commands.push((c, desc)),
            _ => {},
        }
    }
    if let Ok(mut cache) = help_cache().lock() {
        cache.insert(key, (options.clone(), commands.clone()));
    }
    (options, commands)
}

#[cfg(test)]
mod completion_tests {
    use super::{CommandInput, PromptStyle, completion_candidates, completion_candidates_in, input_layout, popup_start};

    #[test]
    fn several_lines_move_and_edit_by_line() {
        let mut input = CommandInput::default();
        input.insert_text("git add .\r\ngit push\x1b");
        assert_eq!(input.text, "git add .\ngit push");
        assert_eq!((input.line_count(), input.line_col(input.cursor)), (2, (1, 8)));
        assert!(input.move_line(true, false));
        assert_eq!(input.line_col(input.cursor), (0, 8));
        assert_eq!((input.line_start(), input.line_end()), (0, 9));
        // At the first line, Up is left to the history.
        assert!(!input.move_line(true, false));
        input.cursor = 3;
        input.delete_to_line_end();
        assert_eq!(input.text, "git\ngit push");
        assert_eq!(input.index_at(1, 99), 12);
    }

    #[test]
    fn menu_opened_by_typing_leaves_enter_to_the_shell() {
        let mut input = CommandInput::default();
        for c in ["g", "i", "t", " ", "s"] {
            input.insert_text(c);
        }
        assert!(input.popup_open && input.tab_accepts());
        assert!(!input.enter_accepts(), "Enter must run what was typed");
        input.popup_step(true);
        assert!(input.enter_accepts());

        // Escape keeps it closed for the rest of the word.
        input.close_popup();
        input.insert_text("t");
        assert!(!input.popup_open);
        input.insert_text(" ");
        input.insert_text("-");
        input.insert_text("x");
        assert!(!input.popup_open || input.tab_accepts());

        // Pasting never opens it.
        input.clear();
        input.insert_text("git s");
        assert!(!input.popup_open);
    }

    #[test]
    fn ui_phase1_layout() {
        assert_eq!(input_layout(PromptStyle::Lean, 0, 1, 1).rows, 5);
        assert_eq!(input_layout(PromptStyle::Lean, 0, 1, 1).popup_rows, 0);
        assert_eq!(input_layout(PromptStyle::Lean, 6, 1, 1).popup_rows, 7);
        assert_eq!(input_layout(PromptStyle::Lean, 6, 1, 1).rows, 5, "popup must not resize the PTY");
    }

    #[test]
    fn completes_scripts_wrappers_and_project_lists() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.txt", "run.py", "z.sh"] {
            std::fs::write(dir.path().join(name), "").unwrap();
        }
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("Makefile"), "build:\ntest:\n").unwrap();
        let cwd = dir.path().to_str().unwrap();
        let names = |line: &str| {
            completion_candidates_in(line, &[], Some(cwd), &Default::default())
                .into_iter()
                .map(|c| c.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("python3 "), ["src/", "run.py", "Makefile", "a.txt", "z.sh"]);
        assert_eq!(names("bash ")[..2], ["src/", "z.sh"]);
        assert_eq!(names("sudo make te"), ["test"]);
        assert!(names("sudo git che").contains(&"checkout".to_string()));
        assert!(names("ls --all --al").iter().all(|o| o != "--all"));
        assert!(names("echo $HO").contains(&"$HOME".to_string()));
    }

    #[test]
    fn phase0_quoting_palette_and_popup_window() {
        assert_eq!(popup_start(10, 20, 6), 7);
        assert_eq!(popup_start(19, 20, 6), 14);
        let mut ci = CommandInput {
            text: "git st".into(),
            palette_open: true,
            palette_query: "copy".into(),
            ..Default::default()
        };
        ci.refresh_palette();
        assert_eq!(ci.popup.len(), 2);
        assert_eq!(ci.popup[0].0, "Copy last command");
        assert_eq!(ci.text, "git st", "palette typing must not change draft");
        ci.refresh_popup();
        assert_eq!(ci.popup[0].0, "Copy last command", "refresh must not replace palette");
    }

    #[test]
    fn docker_subcommands_with_descriptions() {
        let out = completion_candidates("docker ", &[]);
        assert!(out.iter().any(|(c, _, d)| c == "run" && d.contains("container")));
    }

    #[test]
    fn uname_short_options() {
        let out = completion_candidates("uname -", &[]);
        assert!(out.iter().any(|(c, _, _)| c == "-a"));
    }

    #[test]
    fn selection_delete_and_replace() {
        let mut ci = CommandInput::default();
        ci.insert_text("which docker");
        ci.sel_anchor = Some(0);
        ci.cursor = 5;
        assert_eq!(ci.selected_text().as_deref(), Some("which"));
        ci.backspace();
        assert_eq!(ci.text, " docker");
        ci.sel_anchor = Some(1);
        ci.cursor = 7;
        ci.insert_text("git");
        assert_eq!(ci.text, " git");
    }

    #[test]
    fn history_draft_restored_and_undo() {
        let mut ci = CommandInput { history: vec!["ls".to_string()], ..Default::default() };
        ci.insert_text("draft");
        ci.history_move(true);
        assert_eq!(ci.text, "ls");
        ci.history_move(false);
        assert_eq!(ci.text, "draft");
        ci.undo();
        assert_eq!(ci.text, "");
        ci.redo();
        assert_eq!(ci.text, "draft");
    }

    #[test]
    fn completion_uses_shell_cwd() {
        let dir = std::env::temp_dir().join("nestterm-completion-test");
        std::fs::create_dir_all(dir.join("Downloads")).unwrap();
        let out = completion_candidates_in("cd Dow", &[], dir.to_str(), &Default::default());
        assert!(out.iter().any(|(c, _, _)| c == "Downloads/"));
    }

    #[cfg(unix)]
    #[test]
    fn tab_walks_into_a_build_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("target/release")).unwrap();
        let program = dir.path().join("target/release/my app");
        std::fs::write(&program, "").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();

        let cwd = dir.path().to_string_lossy().to_string();
        let mut ci = CommandInput { cwd: Some(cwd), ..Default::default() };
        for c in "./tar".chars() {
            ci.insert_text(&c.to_string());
        }
        ci.accept_popup();
        assert_eq!(ci.text, "./target/");
        assert!(ci.tab_accepts(), "the menu reopens inside the folder");
        ci.accept_popup();
        assert_eq!(ci.text, "./target/release/");
        ci.accept_popup();
        assert_eq!(ci.text, "./target/release/my\\ app ");
    }

    use super::{history_suggestion, recent_folders};

    #[test]
    fn suggests_what_followed_and_skips_missing_folders() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("here")).unwrap();
        let cwd = dir.path().to_str();
        let history: Vec<String> = ["make", "git push", "git pull", "cd here", "cd gone", "make"]
            .map(String::from)
            .into();
        assert_eq!(history_suggestion(&history, &[], "git", cwd, &|_| true).as_deref(), Some(" push"));
        assert_eq!(history_suggestion(&history, &[], "cd ", cwd, &|_| true).as_deref(), Some("here"));
        let there = ["cd /srv/app/".to_string()];
        assert_eq!(history_suggestion(&there, &[], "cd", Some("/srv"), &|_| true).as_deref(), Some(" /srv/app/"));
        assert_eq!(history_suggestion(&there, &[], "cd", Some("/srv/app"), &|_| true), None);
        let found = recent_folders("he", std::path::Path::new("/"), &[dir.path().join("here").display().to_string()], dir.path());
        assert_eq!(found[0].0, "~/here/");
        // Right after `cd `, every folder visited lately is worth showing.
        let visited = [dir.path().join("here").display().to_string()];
        assert_eq!(recent_folders("", std::path::Path::new("/"), &visited, dir.path()).len(), 1);
    }

    #[test]
    fn selects_all_and_expands_abbreviations() {
        let mut input = CommandInput::default();
        std::sync::Arc::make_mut(&mut input.shell).abbreviations =
            vec![("gco".into(), "git checkout".into())];
        for c in ["g", "c", "o", " "] {
            input.type_text(c);
        }
        assert_eq!((input.text.as_str(), input.cursor), ("git checkout ", 13));
        input.undo();
        assert_eq!(input.text, "gco ");
        input.select_all();
        input.type_text("x");
        assert_eq!(input.text, "x");
    }

    #[test]
    fn aliases_and_functions_complete() {
        let shell = super::paths::ShellInfo::parse("A\tgco\tgit checkout\nF\tmkcd\n");
        let kinds = |line| {
            completion_candidates_in(line, &[], None, &shell)
                .into_iter()
                .map(|(c, k, _)| (c, k))
                .collect::<Vec<_>>()
        };
        assert!(kinds("gco").contains(&("gco".into(), "alias")));
        assert!(kinds("mk").contains(&("mkcd".into(), "func")));
    }

    #[test]
    fn folders_only_after_cd() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("alpha")).unwrap();
        std::fs::write(dir.path().join("file"), "").unwrap();
        let out = completion_candidates_in("cd ", &[], dir.path().to_str(), &Default::default());
        assert_eq!(out.into_iter().map(|e| e.0).collect::<Vec<_>>(), ["alpha/"]);
    }

    #[test]
    fn typing_after_an_empty_selection_keeps_every_character() {
        let mut ci = CommandInput { sel_anchor: Some(0), ..Default::default() };
        ci.insert_text("c");
        ci.insert_text("l");
        assert_eq!(ci.text, "cl");
    }

    #[test]
    fn no_execution_for_unknown() {
        let out = completion_candidates("python3 wipe.py --", &[]);
        assert!(out.iter().all(|(c, _, _)| c == "--help" || c == "--version"));
    }
}
