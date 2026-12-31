//! The user's own prompt (Oh My Zsh, Starship, …) drawn inside the command
//! input. The shell integration sends it with ESC as `\x1f` and line breaks
//! as `\x1e`.

use unicode_width::UnicodeWidthChar;

use crate::display::color::Rgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Index(u8),
    Rgb(Rgb),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub fg: Option<Paint>,
    pub bg: Option<Paint>,
    pub bold: bool,
    pub reverse: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// A prompt as the input shows it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Prompt {
    /// The lines before the last one, top to bottom.
    pub above: Vec<Vec<Span>>,
    /// The last line, in front of the command.
    pub inline: Vec<Span>,
}

pub fn width(spans: &[Span]) -> usize {
    spans.iter().flat_map(|span| span.text.chars()).map(|c| c.width().unwrap_or(0)).sum()
}

/// The part of a prompt which fits into `columns`, without its colours.
pub fn visible(prompt: &Prompt, columns: usize) -> String {
    let row = |spans: &[Span]| {
        let mut used = 0;
        let chars = spans.iter().flat_map(|span| span.text.chars());
        chars
            .take_while(|c| {
                used += c.width().unwrap_or(0);
                used <= columns
            })
            .collect::<String>()
    };
    prompt.above.iter().chain([&prompt.inline]).map(|line| row(line) + "\n").collect()
}

/// Whether a prompt names `word`, such as a folder or a branch, as a whole.
pub fn names(prompt: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    !word.is_empty()
        && prompt.match_indices(word).any(|(at, _)| {
            !prompt[..at].ends_with(part) && !prompt[at + word.len()..].starts_with(part)
        })
}

/// Whether a prompt tells how long the last command took: `53ms`, `1m2s`.
pub fn tells_time_taken(prompt: &str) -> bool {
    prompt.split(|c: char| !c.is_alphanumeric() && c != '.').any(|word| {
        word.starts_with(|c: char| c.is_ascii_digit())
            && word.ends_with('s')
            && word.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | 'd' | 'h' | 'm' | 's'))
    })
}

/// Whether a prompt shows this exit code, alone or behind a symbol.
pub fn tells_exit(prompt: &str, code: i32) -> bool {
    let code = code.to_string();
    // `+1` and `47%` count other things.
    let symbol = |c: char| !c.is_alphanumeric() && !c.is_ascii_punctuation();
    prompt.split_whitespace().any(|word| word.trim_matches(symbol) == code)
}

/// Lay a captured prompt out for an input `columns` wide.
pub fn layout(raw: &str, columns: usize) -> Prompt {
    let mut lines = parse(raw);
    lines.retain(|line| line.iter().any(|span| !span.text.trim().is_empty()));
    let Some(mut inline) = lines.pop() else { return Prompt::default() };
    // A long one-line prompt leaves too little room for the command.
    if width(&inline) > columns / 2 {
        lines.push(std::mem::take(&mut inline));
    }
    for line in &mut lines {
        squeeze(line, columns);
    }
    if inline.last().is_some_and(|span| !span.text.ends_with(' ')) {
        inline.push(Span { text: " ".into(), style: Style::default() });
    }
    Prompt { above: lines, inline }
}

/// Shorten the filler between the left and the right part of a line which was
/// made for a wider window. A line without enough of it stays as it is.
fn squeeze(line: &mut [Span], columns: usize) {
    let excess = width(line).saturating_sub(columns);
    if excess == 0 {
        return;
    }
    // The longest run of one repeated character: its span, start and length.
    let mut best = (0, 0, 0);
    for (at, span) in line.iter().enumerate() {
        let (mut last, mut start) = (None, 0);
        for (i, c) in span.text.chars().enumerate() {
            if last != Some(c) {
                (last, start) = (Some(c), i);
            }
            let filler = c.width() == Some(1) && !c.is_alphanumeric();
            if filler && i + 1 - start > best.2 {
                best = (at, start, i + 1 - start);
            }
        }
    }
    let (at, start, run) = best;
    // One is left, so that the two parts do not touch.
    if run > excess {
        let text = &mut line[at].text;
        *text = text.chars().take(start).chain(text.chars().skip(start + excess)).collect();
    }
}

/// Split into lines of equally styled text, dropping other escape sequences.
fn parse(raw: &str) -> Vec<Vec<Span>> {
    let mut lines = vec![Vec::new()];
    let mut style = Style::default();
    let mut text = String::new();
    let mut chars = raw.chars().peekable();
    let flush = |lines: &mut Vec<Vec<Span>>, text: &mut String, style: Style| {
        if !text.is_empty() {
            if let Some(line) = lines.last_mut() {
                line.push(Span { text: std::mem::take(text), style });
            }
        }
    };

    while let Some(c) = chars.next() {
        match c {
            '\x1f' | '\x1b' => match chars.next() {
                // Control sequence; only colours (`m`) matter.
                Some('[') => {
                    let mut params = String::new();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            if c == 'm' {
                                flush(&mut lines, &mut text, style);
                                apply(&mut style, &params);
                            }
                            break;
                        }
                        params.push(c);
                    }
                },
                // A title or link, ended by BEL or ESC \.
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if matches!(c, '\x1f' | '\x1b') && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                },
                // Character set selection takes one more letter.
                Some('(' | ')') => {
                    chars.next();
                },
                _ => (),
            },
            '\x1e' | '\n' => {
                flush(&mut lines, &mut text, style);
                lines.push(Vec::new());
            },
            c if c.is_control() => (),
            c => text.push(c),
        }
    }
    flush(&mut lines, &mut text, style);
    lines
}

/// Apply the numbers of one `ESC [ … m`.
fn apply(style: &mut Style, params: &str) {
    let mut codes = params.split([';', ':']).map(|n| n.parse::<u16>().unwrap_or(0));
    while let Some(code) = codes.next() {
        let byte = |n: u16| u8::try_from(n).unwrap_or(u8::MAX);
        match code {
            0 => *style = Style::default(),
            1 => style.bold = true,
            7 => style.reverse = true,
            22 => style.bold = false,
            27 => style.reverse = false,
            30..=37 => style.fg = Some(Paint::Index(byte(code - 30))),
            40..=47 => style.bg = Some(Paint::Index(byte(code - 40))),
            90..=97 => style.fg = Some(Paint::Index(byte(code - 90 + 8))),
            100..=107 => style.bg = Some(Paint::Index(byte(code - 100 + 8))),
            39 => style.fg = None,
            49 => style.bg = None,
            38 | 48 => {
                let paint = match codes.next() {
                    Some(5) => codes.next().map(|n| Paint::Index(byte(n))),
                    Some(2) => match (codes.next(), codes.next(), codes.next()) {
                        (Some(r), Some(g), Some(b)) => {
                            Some(Paint::Rgb(Rgb::new(byte(r), byte(g), byte(b))))
                        },
                        _ => None,
                    },
                    _ => None,
                };
                if code == 38 {
                    style.fg = paint;
                } else {
                    style.bg = paint;
                }
            },
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|span| span.text.as_str()).collect()
    }

    #[test]
    fn robbyrussell_stays_in_front_of_the_command() {
        let raw = "\x1f[1m\x1f[32m➜  \x1f[36mapp\x1f[00m git:(\x1f[31mmain\x1f[34m) \x1f[00m";
        let prompt = layout(raw, 80);
        assert!(prompt.above.is_empty());
        assert_eq!(text(&prompt.inline), "➜  app git:(main) ");
        assert_eq!(prompt.inline[0].style.fg, Some(Paint::Index(2)));
    }

    #[test]
    fn two_lines_split_and_other_escapes_go() {
        let raw = "\x1e\x1f]0;title\x07\x1f(B\x1f[38;5;33mdir\x1f[0m on main\x1e\x1f[38;2;1;2;3m❯\x1f[0m ";
        let prompt = layout(raw, 80);
        assert_eq!(prompt.above.len(), 1);
        assert_eq!(text(&prompt.above[0]), "dir on main");
        assert_eq!(text(&prompt.inline), "❯ ");
        assert_eq!(prompt.inline[0].style.fg, Some(Paint::Rgb(Rgb::new(1, 2, 3))));
    }

    #[test]
    fn a_line_made_for_a_wider_window_loses_filler() {
        let raw = "\x1f[32m╭─ zsh\x1f[0m          \x1f[33m02:39 ─╮\x1e❯ ";
        assert_eq!(text(&layout(raw, 40).above[0]), "╭─ zsh          02:39 ─╮");
        assert_eq!(text(&layout(raw, 18).above[0]), "╭─ zsh    02:39 ─╮");
        // Too narrow for both parts: cut at the edge when drawn, as before.
        assert_eq!(text(&layout(raw, 10).above[0]), "╭─ zsh          02:39 ─╮");
    }

    #[test]
    fn every_line_keeps_its_own_row() {
        let raw = "\x1e╭─ zsh 47%\x1e├╌ me@host ~ ✘ 127 20ms ─╯\x1e╰─ ❯ ";
        let prompt = layout(raw, 80);
        let rows: Vec<String> = prompt.above.iter().map(|line| text(line)).collect();
        assert_eq!(rows, ["╭─ zsh 47%", "├╌ me@host ~ ✘ 127 20ms ─╯"]);
        assert_eq!(text(&prompt.inline), "╰─ ❯ ");
        let shown = visible(&prompt, 80);
        assert!(tells_exit(&shown, 127) && tells_time_taken(&shown) && names(&shown, "~"));
        assert!(!tells_exit(&shown, 47) && !tells_exit("main +1 1% 02:01", 1));
        assert!(tells_exit("\u{f071}1 ~", 1));
    }

    #[test]
    fn tells_what_a_prompt_shows() {
        let raw = "╭─ \u{f07c} ~ › Downloads › vpn-v10.0.0  v1.100.0 ── 53ms  02:10\x1e╰─❯ ";
        let shown = visible(&layout(raw, 90), 90);
        assert!(names(&shown, "vpn-v10.0.0") && names(&shown, "~"));
        // Only whole names count.
        assert!(!names(&shown, "vpn") && !names(&shown, "Down") && !names(&shown, "main"));
        assert!(tells_time_taken(&shown));
        assert!(!tells_time_taken("~ v1.100.0 02:10 files 3 docs"));
        assert!(tells_time_taken("app took 1m2s") && tells_time_taken("app 1.2s"));
        // What is cut off is not on show.
        assert!(!names(&visible(&layout(raw, 14), 14), "vpn-v10.0.0"));
    }

    #[test]
    fn a_long_line_moves_above() {
        let prompt = layout("a-very-long-directory-name $ ", 20);
        assert_eq!(text(&prompt.above[0]), "a-very-long-directory-name $ ");
        assert!(prompt.inline.is_empty());
    }
}
