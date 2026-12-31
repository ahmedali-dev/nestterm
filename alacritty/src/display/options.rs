//! Options offered after a `-`: a built-in list for everyday commands, and the
//! manual page for the rest. The command being completed is never run.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::Duration;

type Options = Vec<(String, String)>;

/// Commands whose first argument picks a subcommand with its own options.
const NESTED: [&str; 7] = ["git", "cargo", "docker", "npm", "composer", "brew", "kubectl"];

/// The program and subcommand which decide the options, from the words before
/// the one being typed. `None` when the options belong to a user's own script.
pub fn command_path(words: &[String]) -> Option<Vec<String>> {
    let mut words = words
        .iter()
        .map(String::as_str)
        .skip_while(|w| matches!(*w, "sudo" | "time" | "nohup") || w.contains('='));
    let program = words.next()?;
    let program = program.rsplit('/').next().unwrap_or(program);
    let python = program.starts_with("python")
        && program[6..].chars().all(|c| c.is_ascii_digit() || c == '.');
    let program = if python { "python" } else { program };
    let rest: Vec<&str> = words.collect();
    let mut path = vec![program.to_string()];

    if python {
        let mut args = rest.iter();
        while let Some(&arg) = args.next() {
            match arg {
                "-m" => {
                    // `python -m pip -` has the options of pip.
                    return match args.next() {
                        Some(&"pip") => {
                            let mut path = vec!["pip".to_string()];
                            path.extend(args.find(|a| !a.starts_with('-')).map(|a| a.to_string()));
                            Some(path)
                        },
                        _ => None,
                    };
                },
                "-W" | "-X" => _ = args.next(),
                _ if arg.starts_with('-') => (),
                _ => return None,
            }
        }
        return Some(path);
    }

    let mut positional = rest.iter().filter(|w| !w.starts_with('-'));
    if program == "php" {
        match positional.next() {
            Some(&"artisan") => {
                path.push("artisan".into());
                path.extend(positional.next().map(|w| w.to_string()));
            },
            Some(_) => return None,
            None => (),
        }
    } else if program == "node" {
        if positional.next().is_some() {
            return None;
        }
    } else if NESTED.contains(&program) || program == "pip" || program == "pip3" {
        if program == "pip3" {
            path[0] = "pip".into();
        }
        if let Some(&sub) = positional.next() {
            path.push(sub.to_string());
            if sub == "compose" {
                path.extend(positional.next().map(|w| w.to_string()));
            }
        }
    }
    Some(path)
}

/// Modules worth offering after `python -m`.
pub const PYTHON_MODULES: [(&str, &str); 8] = [
    ("venv", "Create a virtual environment"),
    ("pip", "Install packages"),
    ("http.server", "Serve this folder over HTTP"),
    ("unittest", "Run tests"),
    ("pytest", "Run tests with pytest"),
    ("json.tool", "Format JSON"),
    ("timeit", "Time a small piece of code"),
    ("zipfile", "Make or read zip files"),
];

/// `option|what it does`, one per line.
fn table(key: &str) -> Option<&'static str> {
    Some(match key {
        "python" => "-m|Run a library module as a script\n-c|Run the code given as a string\n-i|Stay interactive after running\n-u|Unbuffered output\n-V|Print the version\n--version|Print the version\n-h|Show help\n--help|Show help\n-B|Do not write .pyc files\n-O|Remove assert statements\n-OO|Also remove docstrings\n-E|Ignore PYTHON* variables\n-I|Isolated mode\n-q|Skip the version banner\n-s|No user site directory\n-S|Do not import site\n-v|Trace imports\n-W|Warning control\n-X|Implementation option\n-b|Warn about bytes/str mixing\n-d|Parser debug output\n-x|Skip the first line",
        "pip" => "-h|Show help\n--help|Show help\n-V|Print the version\n--version|Print the version\n-v|More output\n-q|Less output\n--proxy|Use a proxy\n--no-cache-dir|Do not use the cache\n--require-virtualenv|Only run in a virtualenv",
        "pip install" => "-r|Install from a requirements file\n-U|Upgrade\n--upgrade|Upgrade\n-e|Editable install\n--user|Install for this user\n--no-cache-dir|Do not use the cache\n--no-deps|Skip dependencies\n--force-reinstall|Reinstall everything\n--index-url|Package index address\n--break-system-packages|Change a system Python",
        "node" => "-v|Print the version\n--version|Print the version\n-h|Show help\n--help|Show help\n-e|Run the code given as a string\n-p|Run code and print the result\n-r|Preload a module\n-i|Stay interactive\n-c|Check syntax only\n--watch|Restart when files change\n--inspect|Start the debugger\n--env-file|Load variables from a file\n--test|Run tests",
        "npm" => "-h|Show help\n--help|Show help\n-v|Print the version\n--version|Print the version\n-g|Work on global packages",
        "npm install" => "-D|Save as a dev dependency\n--save-dev|Save as a dev dependency\n-g|Install globally\n--omit=dev|Skip dev dependencies\n--legacy-peer-deps|Ignore peer conflicts\n-f|Force\n--no-save|Do not edit package.json",
        "git" => "--version|Print the version\n--help|Show help\n-C|Run in another folder\n-c|Set a config value\n--no-pager|Do not page output",
        "git add" => "-A|Stage every change\n-p|Choose hunks\n-u|Stage tracked files\n-n|Dry run\n-f|Add ignored files\n-v|List what is added",
        "git commit" => "-m|Commit message\n-a|Stage tracked changes first\n--amend|Replace the last commit\n--no-edit|Keep the message\n-s|Add a sign-off\n--no-verify|Skip hooks\n-v|Show the diff\n--fixup|Fix an earlier commit\n--allow-empty|Commit with no changes",
        "git push" => "-u|Set the upstream branch\n-f|Force\n--force-with-lease|Force unless others pushed\n--tags|Push tags too\n-d|Delete a remote branch\n-n|Dry run\n--no-verify|Skip hooks",
        "git pull" => "--rebase|Rebase instead of merge\n--ff-only|Only fast-forward\n--no-rebase|Merge\n--autostash|Stash around the pull\n--prune|Drop gone branches",
        "git fetch" => "--all|Every remote\n--prune|Drop gone branches\n--tags|Fetch tags\n--depth|Limit history",
        "git checkout" => "-b|Create a branch\n-B|Create or reset a branch\n-f|Discard local changes\n--|Treat the rest as files\n-p|Choose hunks\n--track|Follow a remote branch",
        "git switch" => "-c|Create a branch\n-C|Create or reset a branch\n-d|Detach\n--track|Follow a remote branch",
        "git branch" => "-d|Delete a merged branch\n-D|Delete a branch anyway\n-m|Rename\n-a|List local and remote\n-r|List remote\n-v|Show last commits\n--merged|Only merged branches\n--show-current|Print the current branch",
        "git status" => "-s|Short format\n-b|Show the branch\n-u|Show untracked files\n--porcelain|Stable script output",
        "git diff" => "--staged|Staged changes\n--stat|Summary per file\n--name-only|File names only\n--cached|Staged changes\n-w|Ignore whitespace",
        "git log" => "--oneline|One line per commit\n--graph|Draw branches\n--all|Every branch\n--stat|Files changed\n-p|Show patches\n-n|Limit the count\n--author|Filter by author\n--since|Filter by date\n--grep|Search messages",
        "git clone" => "--depth|Limit history\n-b|Check out this branch\n--recurse-submodules|Clone submodules too\n--single-branch|One branch only",
        "git merge" => "--no-ff|Always make a merge commit\n--ff-only|Only fast-forward\n--squash|Squash into one change\n--abort|Give up the merge\n--continue|Finish after conflicts",
        "git rebase" => "-i|Edit the commits\n--continue|Go on after conflicts\n--abort|Give up\n--skip|Skip this commit\n--onto|Move onto another base\n--autosquash|Apply fixups",
        "git reset" => "--soft|Keep changes staged\n--mixed|Keep changes unstaged\n--hard|Discard changes\n-p|Choose hunks",
        "git stash" => "-u|Include untracked files\n-m|Name the stash\n-p|Choose hunks\n-k|Keep the index",
        "cargo" => "-h|Show help\n--help|Show help\n-V|Print the version\n--version|Print the version\n--list|List commands\n-v|More output\n-q|Less output",
        "cargo build" | "cargo run" | "cargo test" | "cargo check" | "cargo clippy" => "--release|Optimised build\n-p|Choose a package\n--features|Enable features\n--all-features|Enable every feature\n--workspace|Every package\n--all-targets|Tests and examples too\n--target|Build for a platform\n--bin|Choose a binary\n-j|Parallel jobs\n-v|More output\n-q|Less output",
        "docker" => "-v|Print the version\n--version|Print the version\n--help|Show help\n-H|Daemon to connect to\n--context|Context to use\n-D|Debug mode",
        "docker run" => "-d|Run in the background\n-it|Interactive terminal\n-p|Publish a port\n-v|Mount a volume\n-e|Set a variable\n--name|Name the container\n--rm|Remove when it stops\n--network|Join a network\n--env-file|Load variables from a file\n-w|Working folder",
        "docker ps" => "-a|Include stopped\n-q|Only ids\n--filter|Filter the list\n--format|Format the output",
        "docker build" => "-t|Name and tag\n-f|Dockerfile to use\n--no-cache|Build from scratch\n--build-arg|Set a build variable\n--platform|Target platform",
        "docker compose up" => "-d|Run in the background\n--build|Build images first\n--force-recreate|Recreate containers\n--remove-orphans|Drop unused services",
        "php" => "-v|Print the version\n-h|Show help\n--help|Show help\n-r|Run the code given as a string\n-S|Start the built-in server\n-t|Document root for -S\n-l|Check syntax\n-m|List modules\n-i|Show PHP info\n-d|Set an ini value\n-a|Interactive shell\n--ini|Show ini files",
        "php artisan" => "-h|Show help\n--help|Show help\n-V|Print the version\n--version|Print the version\n--env|Environment to use\n-n|Ask no questions\n-v|More output\n-q|No output",
        "php artisan migrate" => "--seed|Seed afterwards\n--force|Run in production\n--pretend|Show the SQL only\n--step|One batch per file\n--path|Choose a migration\n--database|Choose a connection",
        "php artisan serve" => "--host|Address to listen on\n--port|Port to listen on\n--no-reload|Ignore .env changes",
        "php artisan make:model" => "-m|Add a migration\n-c|Add a controller\n-f|Add a factory\n-s|Add a seeder\n-r|Resource controller\n-a|Add everything\n--api|API controller\n--policy|Add a policy",
        "composer" => "-h|Show help\n--help|Show help\n-V|Print the version\n--version|Print the version\n-v|More output\n-n|Ask no questions",
        "composer require" | "composer install" | "composer update" => "--dev|Development dependency\n--no-dev|Skip development packages\n--prefer-dist|Download archives\n-o|Optimise the autoloader\n--no-scripts|Skip scripts\n-W|Update dependencies too\n--dry-run|Change nothing",
        "ls" => "-l|Long listing\n-a|Include hidden files\n-h|Readable sizes\n-t|Newest first\n-S|Largest first\n-r|Reverse the order\n-R|Include subfolders\n-1|One per line\n-d|The folder itself\n-A|Hidden, without . and ..",
        "grep" => "-r|Search folders\n-i|Ignore case\n-n|Line numbers\n-v|Lines that do not match\n-l|File names only\n-c|Count matches\n-w|Whole words\n-E|Extended patterns\n-F|Plain text\n-o|Only the match\n-A|Lines after\n-B|Lines before\n-C|Lines around",
        "rm" => "-r|Remove folders\n-f|Do not ask\n-i|Ask first\n-v|List what is removed",
        "cp" => "-r|Copy folders\n-i|Ask before replacing\n-f|Replace\n-n|Never replace\n-p|Keep dates and modes\n-v|List copies",
        "mv" => "-i|Ask before replacing\n-f|Replace\n-n|Never replace\n-v|List moves",
        "mkdir" => "-p|Make parents too\n-m|Set the mode\n-v|List folders made",
        "curl" => "-L|Follow redirects\n-o|Write to a file\n-O|Keep the remote name\n-I|Headers only\n-X|Request method\n-H|Add a header\n-d|Send data\n-F|Send a form field\n-s|Silent\n-f|Fail on errors\n-u|User and password\n-v|Verbose",
        "tar" => "-x|Extract\n-c|Create\n-t|List\n-z|gzip\n-j|bzip2\n-J|xz\n-f|Archive file\n-v|List files\n-C|Change folder",
        "ssh" => "-p|Port\n-i|Identity file\n-L|Forward a local port\n-R|Forward a remote port\n-N|No command\n-v|Verbose\n-A|Forward the agent\n-J|Jump host",
        _ => return None,
    })
}

pub fn known(key: &str) -> Option<Options> {
    let lines = table(key)?.lines().filter_map(|line| line.split_once('|'));
    Some(lines.map(|(o, d)| (o.to_string(), d.to_string())).collect())
}

/// Options listed by a manual page.
pub fn parse_manual(text: &str) -> Options {
    // Bold and underline arrive as letter, backspace, letter.
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        if c == '\u{8}' {
            plain.pop();
        } else {
            plain.push(c);
        }
    }
    let lines: Vec<&str> = plain.lines().collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let mut options: Options = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let entry = line.trim();
        if indent(line) == 0 || !entry.starts_with('-') {
            continue;
        }
        let (names, mut about) = entry.split_once("  ").unwrap_or((entry, ""));
        if about.is_empty() {
            let next = lines.get(i + 1).filter(|next| indent(next) > indent(line));
            about = next.map_or("", |next| next.trim());
        }
        let about: String = about.trim().chars().take(64).collect();
        for name in names.split([' ', ',']).filter(|n| n.starts_with('-')) {
            let name = name.split(['=', '[', '<']).next().unwrap_or_default();
            let flag = name.trim_start_matches('-');
            let valid = !flag.is_empty()
                && flag.chars().all(|c| c.is_ascii_alphanumeric() || "-_?".contains(c));
            if valid && !options.iter().any(|(o, _)| o == name) {
                options.push((name.to_string(), about.clone()));
            }
        }
    }
    options
}

/// Options from `man`, giving up if it takes more than a second.
pub fn manual(path: &[String]) -> Options {
    let safe = |part: &String| {
        part.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c))
    };
    if path.is_empty() || !path.iter().all(safe) {
        return Vec::new();
    }
    let child = Command::new("man")
        .arg(path.join("-"))
        .env("MANPAGER", "cat")
        .env("PAGER", "cat")
        .env("MANWIDTH", "100")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return Vec::new() };
    let Some(mut out) = child.stdout.take() else { return Vec::new() };
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        _ = out.by_ref().take(1 << 20).read_to_end(&mut bytes);
        _ = send.send(bytes);
    });
    let bytes = receive.recv_timeout(Duration::from_secs(1)).unwrap_or_default();
    _ = child.kill();
    _ = child.wait();
    parse_manual(&String::from_utf8_lossy(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(line: &str) -> Option<String> {
        let words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        command_path(&words).map(|path| path.join(" "))
    }

    #[test]
    fn finds_whose_options_are_wanted() {
        assert_eq!(path("python").as_deref(), Some("python"));
        assert_eq!(path("sudo /usr/bin/python3.12 -u").as_deref(), Some("python"));
        assert_eq!(path("python app.py"), None);
        assert_eq!(path("python -m pip install").as_deref(), Some("pip install"));
        assert_eq!(path("git commit").as_deref(), Some("git commit"));
        assert_eq!(path("php artisan migrate").as_deref(), Some("php artisan migrate"));
        assert_eq!(path("docker compose up").as_deref(), Some("docker compose up"));
        assert_eq!(path("ls src").as_deref(), Some("ls"));
    }

    #[test]
    fn reads_options_from_a_manual_page() {
        let page = "OPTIONS\n       -a, --all\n              Show everything.\n\n       -\u{8}-d    Debug.\n       --color[=WHEN]  Colour.\n";
        let options = parse_manual(page);
        let names: Vec<&str> = options.iter().map(|o| o.0.as_str()).collect();
        assert_eq!(names, ["-a", "--all", "-d", "--color"]);
        assert_eq!(options[0].1, "Show everything.");
        assert!(manual(&["-P".to_string()]).is_empty());
    }

    #[test]
    fn everyday_commands_need_no_manual() {
        let python = known("python").unwrap();
        assert!(python.len() > 15 && python[0].0 == "-m");
    }
}
