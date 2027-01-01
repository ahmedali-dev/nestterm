//! Finds text which looks like a password or an access token. It knows common
//! forms only, so it cannot find all of them.

use std::ops::Range;

/// Names whose value is likely secret.
const NAMES: [&str; 11] = [
    "password", "passwd", "passphrase", "secret", "token", "api_key", "apikey", "api-key",
    "access_key", "private_key", "credential",
];

/// How tokens of well-known services start, and how long they are at least.
const PREFIXES: [(&str, usize); 17] = [
    ("ghp_", 30),
    ("gho_", 30),
    ("ghs_", 30),
    ("ghu_", 30),
    ("github_pat_", 30),
    ("glpat-", 20),
    ("sk-", 24),
    ("sk_live_", 20),
    ("rk_live_", 20),
    ("xoxb-", 20),
    ("xoxp-", 20),
    ("AKIA", 20),
    ("ASIA", 20),
    ("AIza", 35),
    ("npm_", 30),
    ("hf_", 30),
    ("eyJ", 40),
];

const BEGIN: &str = "-----BEGIN ";
const END: &str = "-----END ";

fn is_value(c: char) -> bool {
    !c.is_whitespace() && !matches!(c, '"' | '\'' | '`' | ',' | ';' | ')' | '}' | '&' | '|' | '<')
}

/// Character ranges in `line` which look secret, in order and apart.
pub fn find(line: &str) -> Vec<Range<usize>> {
    // Most lines have none of the marks which the searches below start from.
    let chars: Vec<char> = line.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| c.to_ascii_lowercase()).collect();
    let mut found: Vec<Range<usize>> = Vec::new();
    let value_end = |from: usize| {
        chars[from..].iter().position(|&c| !is_value(c)).map_or(chars.len(), |n| from + n)
    };
    let at = |from: usize, text: &str, in_text: &[char]| {
        let mut rest = in_text[from..].iter();
        text.chars().all(|c| rest.next() == Some(&c))
    };

    for i in 0..chars.len() {
        if found.last().is_some_and(|last| i < last.end) {
            continue;
        }
        let word_start = i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');

        // A token of a known service.
        if word_start {
            for (prefix, least) in PREFIXES {
                if at(i, prefix, &chars) {
                    let token = |c: &&char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
                    let end = i + chars[i..].iter().take_while(token).count();
                    if end - i >= least {
                        found.push(i..end);
                        break;
                    }
                }
            }
            if found.last().is_some_and(|last| i < last.end) {
                continue;
            }
            if at(i, "bearer ", &lower) {
                let end = value_end(i + 7);
                if end - (i + 7) >= 12 {
                    found.push(i + 7..end);
                    continue;
                }
            }
        }

        // user:password@host in an address.
        if at(i, "://", &chars) {
            let end = value_end(i + 3);
            let part = &chars[i + 3..end];
            let host = part.iter().position(|&c| c == '/').unwrap_or(part.len());
            if let Some(stop) = part[..host].iter().rposition(|&c| c == '@') {
                if let Some(colon) = part[..stop].iter().position(|&c| c == ':') {
                    if colon + 1 < stop {
                        found.push(i + 3 + colon + 1..i + 3 + stop);
                    }
                }
            }
            continue;
        }

        // name = value, name: value and --name value.
        let Some(name) = NAMES.iter().find(|name| at(i, name, &lower)) else { continue };
        let mut next = i + name.len();
        while next < chars.len() && (chars[next].is_alphanumeric() || matches!(chars[next], '_' | '-')) {
            next += 1;
        }
        let word = chars[..i].iter().rposition(|&c| c.is_whitespace()).map_or(0, |n| n + 1);
        let option = at(word, "--", &chars);
        if chars.get(next).is_some_and(|c| matches!(c, '"' | '\'')) {
            next += 1;
        }
        let spaced = next;
        while chars.get(next) == Some(&' ') {
            next += 1;
        }
        let marked = chars.get(next).is_some_and(|c| matches!(c, '=' | ':'));
        if marked {
            next += 1;
        } else if !(option && next > spaced) {
            continue;
        }
        while chars.get(next).is_some_and(|c| matches!(c, ' ' | '"' | '\'')) {
            next += 1;
        }
        let end = value_end(next);
        // A variable's name is not its value, and an option is no value.
        if end - next >= 4 && !matches!(chars[next], '$' | '-' | '/') {
            found.push(next..end);
        }
    }
    found
}

/// `text` with everything which looks secret replaced by dots.
/// The same, which also knows whether the line is inside a private key.
pub fn find_in(line: &str, in_key: &mut bool) -> Vec<Range<usize>> {
    if line.contains(BEGIN) && line.contains("PRIVATE KEY") {
        *in_key = true;
        return Vec::new();
    }
    if line.contains(END) {
        *in_key = false;
        return Vec::new();
    }
    if *in_key {
        // An end which never comes must not cover everything.
        let text = line.trim_end();
        let coded = |c: char| c.is_ascii_alphanumeric() || "+/=-:, ".contains(c);
        if text.chars().all(coded) {
            return std::iter::once(0..text.chars().count()).collect();
        }
        *in_key = false;
    }
    find(line)
}

pub fn mask(text: &str) -> String {
    let mut in_key = false;
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            if line.contains(BEGIN) && line.contains("PRIVATE KEY") {
                in_key = true;
                return line.to_string();
            }
            if line.contains(END) {
                in_key = false;
                return line.to_string();
            }
            if in_key {
                return "••••••".to_string();
            }
            let found = find(line);
            if found.is_empty() {
                return line.to_string();
            }
            let chars: Vec<char> = line.chars().collect();
            let (mut masked, mut from) = (String::new(), 0);
            for range in found {
                masked.extend(&chars[from..range.start]);
                masked.push_str("••••••");
                from = range.end;
            }
            masked.extend(&chars[from..]);
            masked
        })
        .collect();
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_ends_with_its_text() {
        let mut in_key = false;
        assert!(find_in("-----BEGIN OPENSSH PRIVATE KEY-----", &mut in_key).is_empty());
        assert_eq!(find_in("b3BlbnNzaC1r  ", &mut in_key).first(), Some(&(0..12)));
        assert!(find_in("-----END OPENSSH PRIVATE KEY-----", &mut in_key).is_empty());
        assert!(!in_key);
        in_key = true;
        assert!(find_in("$ ls | wc", &mut in_key).is_empty());
        assert!(!in_key);
    }

    #[test]
    fn secrets_are_covered() {
        // Made up, and put together here so that no scanner takes them for real.
        let token = format!("ghp{}{}", '_', "a1B2".repeat(9));
        for (text, wanted) in [
            (format!("git clone with {token} now"), "git clone with •••••• now"),
            ("DB_PASSWORD=hunter22 ./run".into(), "DB_PASSWORD=•••••• ./run"),
            ("  \"api_key\": \"abcd1234\",".into(), "  \"api_key\": \"••••••\","),
            ("mysql --password s3cretpw db".into(), "mysql --password •••••• db"),
            ("psql postgres://me:pass@host/db".into(), "psql postgres://me:••••••@host/db"),
            ("Authorization: Bearer abcdefghijkl123".into(), "Authorization: Bearer ••••••"),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\nok".into(),
                "-----BEGIN RSA PRIVATE KEY-----\n••••••\n-----END RSA PRIVATE KEY-----\nok",
            ),
        ] {
            assert_eq!(mask(&text), wanted);
        }
    }

    #[test]
    fn ordinary_text_is_left_alone() {
        for text in [
            "cat tokens.txt",
            "the password is wrong",
            "echo $TOKEN",
            "export TOKEN=$OTHER",
            "sk-short",
            "https://example.com:8080/a@b",
            "git push --force-with-lease",
            "é » 漢字 secret",
            "",
        ] {
            assert_eq!(mask(text), text);
        }
    }
}
