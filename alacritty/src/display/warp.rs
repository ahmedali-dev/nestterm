//! Layout helpers for the Warp-like command input.

/// How a part of the typed command is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Subcommand,
    Flag,
    Text,
    Operator,
    Arg,
}

/// Programs whose first argument is a subcommand.
const WITH_SUBCOMMANDS: &[&str] =
    &["git", "docker", "cargo", "npm", "php", "composer", "brew", "kubectl", "gh", "artisan"];

/// Words of a command line as `(first char, length in chars, kind)`.
pub fn highlight(line: &str) -> Vec<(usize, usize, Kind)> {
    let chars: Vec<char> = line.chars().collect();
    let mut words = Vec::new();
    // Words of the current command seen so far, and whether it takes subcommands.
    let (mut seen, mut has_sub) = (0, false);
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let mut quote = None;
        while i < chars.len() && (quote.is_some() || !chars[i].is_whitespace()) {
            match (quote, chars[i]) {
                // `My\ File` is one word; only single quotes take `\` as it is.
                (None | Some('"'), '\\') if i + 1 < chars.len() => i += 1,
                (None, '"' | '\'') => quote = Some(chars[i]),
                (Some(open), c) if c == open => quote = None,
                _ => (),
            }
            i += 1;
        }
        let word: String = chars[start..i].iter().collect();
        let kind = if ["|", "&&", "||", ";", ">", ">>", "<"].contains(&word.as_str()) {
            seen = 0;
            Kind::Operator
        } else if seen == 0 && crate::display::paths::is_keyword(&word) {
            // `do`, `then` and the like have a command after them.
            let more = crate::display::paths::BEFORE_COMMAND.contains(&word.as_str());
            seen = usize::from(!more);
            Kind::Operator
        } else {
            seen += 1;
            if seen == 1 {
                has_sub = WITH_SUBCOMMANDS.contains(&word.as_str());
                Kind::Command
            } else if word.starts_with('-') {
                Kind::Flag
            } else if word.starts_with(['"', '\'']) {
                Kind::Text
            } else if seen == 2 && has_sub {
                Kind::Subcommand
            } else {
                Kind::Arg
            }
        };
        // `make;` ends a command without a space in between.
        if quote.is_none() && word.len() > 1 && word.ends_with(';') && !word.ends_with("\\;") {
            seen = 0;
        }
        words.push((start, i - start, kind));
    }
    words
}

/// `850ms` is shown as `0.850s`; long runs as minutes and seconds.
pub fn duration_label(millis: u64) -> String {
    if millis < 1000 {
        format!("{millis} ms")
    } else if millis < 60_000 {
        format!("{:.2} s", millis as f64 / 1000.)
    } else {
        format!("{}m {}s", millis / 60_000, millis / 1000 % 60)
    }
}

/// Time on a clock which is still running, in whole seconds.
pub fn clock_label(millis: u64) -> String {
    let seconds = millis / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, seconds / 60 % 60),
    }
}

/// `path` with the home directory written as `~`.
pub fn tilde(path: &str, home: &str) -> String {
    match path.strip_prefix(home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        },
        _ => path.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_spaces_stay_in_one_word() {
        let line = r"cat Report\ 2026\ -\ final.pdf -n";
        let words: Vec<(String, Kind)> = highlight(line)
            .into_iter()
            .map(|(at, len, kind)| (line.chars().skip(at).take(len).collect(), kind))
            .collect();
        assert_eq!(words.len(), 3);
        assert_eq!(words[1], (r"Report\ 2026\ -\ final.pdf".to_string(), Kind::Arg));
        assert_eq!(words[2].1, Kind::Flag);
        // A lone backslash at the end is still a word.
        assert_eq!(highlight(r"cat a\").len(), 2);
    }

    #[test]
    fn highlights_commands_flags_and_strings() {
        use Kind::*;
        let kinds = |line| highlight(line).into_iter().map(|w| w.2).collect::<Vec<_>>();
        assert_eq!(kinds("git branch -D feature-1"), [Command, Subcommand, Flag, Arg]);
        assert_eq!(kinds("echo \"a b\" | grep a"), [Command, Text, Operator, Command, Arg]);
        assert_eq!(
            kinds("for i in 1 2; do echo $i; done"),
            [Operator, Arg, Arg, Arg, Arg, Operator, Command, Arg, Operator]
        );
        assert_eq!(kinds("find . -exec rm {} \\; -print")[6], Flag);
        assert_eq!(highlight("ls  -la"), [(0, 2, Command), (4, 3, Flag)]);
    }

    #[test]
    fn formats_labels() {
        assert_eq!(duration_label(2), "2 ms");
        assert_eq!(duration_label(2_500), "2.50 s");
        assert_eq!(duration_label(125_000), "2m 5s");
        assert_eq!(clock_label(75_400), "1m 15s");
        assert_eq!(clock_label(3_720_000), "1h 02m");
        assert_eq!(tilde("/home/a/x", "/home/a"), "~/x");
        assert_eq!(tilde("/home/ab", "/home/a"), "/home/ab");
    }
}
