//! Completion matching and the sources that come from the project itself.
//! Everything here only reads files; no program is run.

use std::path::{Path, PathBuf};

/// How well `candidate` matches what was typed; lower is better.
///
/// Prefixes come first, then matches at the start of a word, then letters in
/// order. The first letter must match unless a whole word does.
pub fn score(candidate: &str, typed: &str) -> Option<u8> {
    if candidate.starts_with(typed) {
        return Some(0);
    }
    let candidate = candidate.to_lowercase();
    let typed = typed.to_lowercase();
    if candidate.starts_with(&typed) {
        return Some(1);
    }
    // Single letters would match nearly everything.
    if typed.chars().count() < 2 {
        return None;
    }
    let separators = ['-', '_', ':', '.', '/', ' ', '(', '[', ','];
    if candidate.split(separators).any(|word| word.starts_with(&typed)) {
        return Some(2);
    }
    let bare = |text: &str| text.trim_start_matches('-').to_string();
    let (candidate, typed) = (bare(&candidate), bare(&typed));
    if typed.is_empty() || candidate.chars().next() != typed.chars().next() {
        return None;
    }
    let mut rest = candidate.chars();
    typed.chars().all(|c| rest.any(|x| x == c)).then_some(3)
}

/// Words by how much they are used, most first. `words` are in the order they
/// were typed; one from long ago counts less than a recent one.
pub fn by_use<'a>(words: impl DoubleEndedIterator<Item = &'a str>) -> Vec<String> {
    let mut weights: std::collections::HashMap<&str, f32> = Default::default();
    for (age, word) in words.rev().enumerate() {
        *weights.entry(word).or_default() += 1. / (1. + age as f32 / 40.);
    }
    let mut found: Vec<(&str, f32)> = weights.into_iter().collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    found.into_iter().map(|(word, _)| word.to_string()).collect()
}

/// Scores from here on are loose: letters in order, or one slip.
pub const LOOSE: u8 = 10;

/// How well a title matches a search; lower is better.
pub fn fuzzy(title: &str, query: &str) -> Option<u8> {
    let (title, query) = (title.to_lowercase(), query.to_lowercase());
    let words = || title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let mut parts = query.split_whitespace().peekable();
    parts.peek()?;
    if title.starts_with(&query) {
        return Some(0);
    }
    if words().any(|word| word.starts_with(&query)) {
        return Some(1);
    }
    if title.contains(&query) {
        return Some(2);
    }
    if parts.clone().all(|part| title.contains(part)) {
        return Some(3);
    }
    if parts.clone().all(|part| words().any(|w| w.starts_with(part) || one_slip(w, part))) {
        return Some(LOOSE);
    }
    let mut rest = title.chars();
    let mut letters = query.chars().filter(|c| !c.is_whitespace());
    letters.all(|c| rest.any(|x| x == c)).then_some(LOOSE + 1)
}

/// Whether one missing, extra, wrong or swapped letter separates two words.
pub fn one_slip(name: &str, typed: &str) -> bool {
    let a: Vec<char> = name.chars().collect();
    let b: Vec<char> = typed.chars().collect();
    if b.len() < 3 || a.len().abs_diff(b.len()) > 1 || a == b {
        return false;
    }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    match a.len() as isize - b.len() as isize {
        1 => a[1..] == *b,
        -1 => *a == b[1..],
        _ => {
            a[1..] == b[1..]
                || (a.len() > 1 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
        },
    }
}

/// Columns and letters of `name` which matched, for highlighting.
pub fn matched(name: &str, typed: &str) -> Vec<(usize, char)> {
    let lower: Vec<char> = name.chars().map(|c| c.to_ascii_lowercase()).collect();
    let typed: Vec<char> = typed.chars().map(|c| c.to_ascii_lowercase()).collect();
    if typed.is_empty() {
        return Vec::new();
    }
    // A contiguous run reads better than scattered letters.
    let run = lower.windows(typed.len()).position(|window| window == typed);
    let columns: Vec<usize> = match run {
        Some(start) => (start..start + typed.len()).collect(),
        None => {
            let mut next = 0;
            typed
                .iter()
                .filter_map(|t| {
                    let found = lower[next..].iter().position(|c| c == t)? + next;
                    next = found + 1;
                    Some(found)
                })
                .collect()
        },
    };
    name.chars().enumerate().filter(|(i, _)| columns.contains(i)).collect()
}

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "dir" => "folder",
        "recent" => "recent",
        "pkg" => "installed",
        "file" => "file",
        "exec" => "program",
        "alias" => "alias",
        "func" => "function",
        "hist" => "history",
        "none" => "",
        "used" => "used before",
        "option" => "option",
        "branch" => "branch",
        "script" => "script",
        "cmd" => "command",
        "var" => "variable",
        "host" => "host",
        "theme" => "theme",
        "style" => "style",
        "blocks" => "blocks",
        "image" => "image",
        "tabs" => "tabs",
        _ => "action",
    }
}

/// The nearest folder at or above `dir` which holds `name`.
fn above(dir: &Path, name: &str) -> Option<PathBuf> {
    dir.ancestors().map(|dir| dir.join(name)).find(|path| path.exists())
}

/// Local branch names of the repository around `dir`.
pub fn git_branches(dir: &Path) -> Vec<String> {
    let Some(mut git) = above(dir, ".git") else { return Vec::new() };
    // Worktrees and submodules point elsewhere with a file.
    if git.is_file() {
        let Ok(text) = std::fs::read_to_string(&git) else { return Vec::new() };
        let Some(target) = text.trim().strip_prefix("gitdir: ") else { return Vec::new() };
        git = git.parent().unwrap_or(dir).join(target);
        if let Ok(common) = std::fs::read_to_string(git.join("commondir")) {
            git = git.join(common.trim());
        }
    }

    fn walk(folder: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(folder) else { return };
        for entry in entries.flatten() {
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.path().is_dir() {
                if depth < 4 {
                    walk(&entry.path(), &format!("{name}/"), depth + 1, out);
                }
            } else {
                out.push(name);
            }
        }
    }
    let mut out = Vec::new();
    walk(&git.join("refs/heads"), "", 0, &mut out);
    if let Ok(packed) = std::fs::read_to_string(git.join("packed-refs")) {
        out.extend(
            packed.lines().filter_map(|l| l.split_once(" refs/heads/")).map(|(_, b)| b.into()),
        );
    }
    out.sort();
    out.dedup();
    out
}

/// Script names from the nearest `package.json` or `composer.json`.
pub fn scripts(dir: &Path, manifest: &str) -> Vec<(String, String)> {
    let Some(path) = above(dir, manifest) else { return Vec::new() };
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new() };
    let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) else {
        return Vec::new();
    };
    scripts
        .iter()
        .map(|(name, value)| {
            let command = value.as_str().unwrap_or_default();
            (name.clone(), command.chars().take(64).collect())
        })
        .collect()
}

/// Targets of the nearest Makefile.
pub fn make_targets(dir: &Path) -> Vec<String> {
    let names = ["GNUmakefile", "makefile", "Makefile"];
    let Some(text) = names
        .iter()
        .find_map(|name| std::fs::read_to_string(dir.join(name)).ok())
    else {
        return Vec::new();
    };
    let mut out: Vec<String> = text
        .lines()
        .filter(|line| !line.starts_with([' ', '\t', '#', '.']))
        .filter_map(|line| line.split_once(':'))
        // `NAME := value` assigns; it is not a target.
        .filter(|(_, rest)| !rest.starts_with('=') && !rest.starts_with(":="))
        .flat_map(|(targets, _)| targets.split_whitespace())
        .filter(|target| !target.contains(['$', '%', '=']))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Host names from an SSH client configuration.
pub fn ssh_hosts(config: &str) -> Vec<String> {
    let mut out: Vec<String> = config
        .lines()
        .filter_map(|line| {
            let (key, value) = line.trim().split_once(char::is_whitespace)?;
            key.eq_ignore_ascii_case("host").then_some(value)
        })
        .flat_map(str::split_whitespace)
        // Patterns are not hosts.
        .filter(|host| !host.contains(['*', '?', '!']))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// File endings a program takes as its script.
pub fn script_endings(program: &str) -> &'static [&'static str] {
    match program {
        "python" | "python3" => &[".py"],
        "node" | "bun" | "deno" => &[".js", ".mjs", ".cjs", ".ts"],
        "bash" | "sh" | "zsh" | "source" | "." => &[".sh", ".bash", ".zsh"],
        "fish" => &[".fish"],
        "php" => &[".php"],
        "ruby" => &[".rb"],
        _ => &[],
    }
}

/// Common Laravel `artisan` commands.
pub const ARTISAN: &[(&str, &str)] = &[
    ("serve", "Run the development server"),
    ("migrate", "Run database migrations"),
    ("migrate:fresh", "Drop all tables and migrate"),
    ("migrate:rollback", "Undo the last migration batch"),
    ("migrate:status", "List migrations"),
    ("db:seed", "Seed the database"),
    ("make:model", "Create a model"),
    ("make:controller", "Create a controller"),
    ("make:migration", "Create a migration"),
    ("make:request", "Create a form request"),
    ("make:resource", "Create an API resource"),
    ("make:middleware", "Create middleware"),
    ("make:job", "Create a job"),
    ("make:command", "Create a console command"),
    ("make:seeder", "Create a seeder"),
    ("make:factory", "Create a factory"),
    ("make:test", "Create a test"),
    ("route:list", "List routes"),
    ("route:cache", "Cache routes"),
    ("config:cache", "Cache configuration"),
    ("config:clear", "Clear cached configuration"),
    ("cache:clear", "Clear the application cache"),
    ("view:clear", "Clear compiled views"),
    ("optimize:clear", "Clear all caches"),
    ("queue:work", "Process queued jobs"),
    ("queue:restart", "Restart queue workers"),
    ("schedule:work", "Run the scheduler"),
    ("storage:link", "Link public storage"),
    ("key:generate", "Set the application key"),
    ("tinker", "Open a REPL"),
    ("test", "Run tests"),
];

/// Entries for a later word which depend on the command before it.
pub fn project_candidates(words: &[&str], dir: &Path) -> Vec<(String, &'static str, String)> {
    let plain = |names: Vec<String>, kind: &'static str| {
        names.into_iter().map(|n| (n, kind, String::new())).collect()
    };
    let described = |list: Vec<(String, String)>| {
        list.into_iter().map(|(n, d)| (n, "script", d)).collect()
    };
    match words {
        ["make", ..] => plain(make_targets(dir), "script"),
        ["ssh" | "sftp"] => {
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            let config = std::fs::read_to_string(home.join(".ssh/config")).unwrap_or_default();
            plain(ssh_hosts(&config), "host")
        },
        ["git", "checkout" | "switch" | "merge" | "rebase" | "branch", ..] => {
            plain(git_branches(dir), "branch")
        },
        ["npm" | "pnpm" | "yarn" | "bun", "run"] => described(scripts(dir, "package.json")),
        ["composer"] | ["composer", "run" | "run-script"] => {
            described(scripts(dir, "composer.json"))
        },
        ["php", "artisan"] | ["artisan"] | ["sail", "artisan"] => ARTISAN
            .iter()
            .map(|(n, d)| (n.to_string(), "cmd", d.to_string()))
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_and_highlights() {
        assert_eq!(score("checkout", "che"), Some(0));
        assert_eq!(score("Documents/", "doc"), Some(1));
        assert_eq!(score("migrate:fresh", "fresh"), Some(2));
        assert_eq!(score("checkout", "chk"), Some(3));
        assert_eq!(score("checkout", "out"), None);
        assert_eq!(score("--verbose", "--vb"), Some(3));
        assert_eq!(matched("checkout", "chk"), [(0, 'c'), (1, 'h'), (4, 'k')]);
        assert_eq!(matched("a-fresh", "fresh").len(), 5);
    }

    #[test]
    fn every_word_of_a_title_can_be_typed() {
        let title = "Quarterly report (Riyadh) 2026 - final.pdf";
        for typed in ["quar", "riy", "2026", "final", "pdf"] {
            assert!(score(title, typed).is_some_and(|score| score <= 2), "{typed}");
        }
    }

    #[test]
    fn use_and_age_decide_the_order() {
        assert_eq!(by_use(["ls", "git", "git", "make"].into_iter()), ["git", "make", "ls"]);
        let mut words = vec!["old"; 3];
        words.extend(vec!["x"; 400]);
        words.extend(["new"; 2]);
        let order = by_use(words.into_iter());
        assert!(order.iter().position(|w| w == "new") < order.iter().position(|w| w == "old"));
    }

    #[test]
    fn finds_titles_and_slips() {
        assert_eq!(fuzzy("Blocks: Warp", "blocks"), Some(0));
        assert_eq!(fuzzy("Blocks: Warp", "warp"), Some(1));
        assert_eq!(fuzzy("Blocks: Warp", "warp blocks"), Some(3));
        assert!(fuzzy("Blocks: Warp", "blcks").is_some_and(|s| s >= LOOSE));
        assert_eq!(fuzzy("Blocks: Warp", "zzq"), None);
        for typed in ["gti", "gitt", "gjt"] {
            assert!(one_slip("git", typed), "{typed}");
        }
        assert!(!one_slip("git", "git") && !one_slip("git", "gi") && !one_slip("git", "tig"));
    }

    #[test]
    fn reads_make_targets_and_ssh_hosts() {
        let dir = tempfile::tempdir().unwrap();
        let text = "CC := gcc\nall: app\n\tcc x\n.PHONY: all\nclean test:\n%.o: %.c\n";
        std::fs::write(dir.path().join("Makefile"), text).unwrap();
        assert_eq!(make_targets(dir.path()), ["all", "clean", "test"]);
        assert_eq!(ssh_hosts("Host web db\n  User a\nHost *\nhost box"), ["box", "db", "web"]);
    }

    #[test]
    fn reads_project_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".git/refs/heads/feature")).unwrap();
        std::fs::write(root.join(".git/refs/heads/main"), "x").unwrap();
        std::fs::write(root.join(".git/refs/heads/feature/a"), "x").unwrap();
        std::fs::write(root.join(".git/packed-refs"), "abc refs/heads/old\n").unwrap();
        std::fs::write(root.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).unwrap();
        assert_eq!(git_branches(root), ["feature/a", "main", "old"]);
        let found = project_candidates(&["npm", "run"], root);
        assert_eq!(found, [("dev".to_string(), "script", "vite".to_string())]);
    }
}
