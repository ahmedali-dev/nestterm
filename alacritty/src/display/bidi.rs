//! Right-to-left text in rows of cells.
//!
//! Lines read from left to right, as a shell prints them, and runs of Arabic or
//! Hebrew within them from right to left. Arabic letters take the form which
//! joins their neighbours. This is a simple part of the Unicode rules: control
//! characters for direction are not followed.

/// How a line looks: what stands at each place, and which character it was.
#[derive(Debug, PartialEq)]
pub struct Line {
    pub glyphs: Vec<char>,
    /// For each place on screen, the character there.
    pub from: Vec<usize>,
    /// For each character, its place on screen.
    pub to: Vec<usize>,
}

impl Line {
    /// Whether the text at this place runs from right to left.
    pub fn turns(&self, place: usize) -> bool {
        let here = self.from[place];
        let after = self.from.get(place + 1).is_some_and(|&next| next + 1 == here);
        after || (place > 0 && self.from[place - 1] == here + 1) || is_rtl_form(self.glyphs[place])
    }
}

fn is_rtl_form(c: char) -> bool {
    is_rtl(c) || matches!(c, '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Letters with their first form (standing alone) and the number of forms: two
/// for letters which join only the one before them, four for the rest.
const LETTERS: [(char, u32, u8); 49] = [
    ('\u{621}', 0xfe80, 1),
    ('\u{622}', 0xfe81, 2),
    ('\u{623}', 0xfe83, 2),
    ('\u{624}', 0xfe85, 2),
    ('\u{625}', 0xfe87, 2),
    ('\u{626}', 0xfe89, 4),
    ('\u{627}', 0xfe8d, 2),
    ('\u{628}', 0xfe8f, 4),
    ('\u{629}', 0xfe93, 2),
    ('\u{62a}', 0xfe95, 4),
    ('\u{62b}', 0xfe99, 4),
    ('\u{62c}', 0xfe9d, 4),
    ('\u{62d}', 0xfea1, 4),
    ('\u{62e}', 0xfea5, 4),
    ('\u{62f}', 0xfea9, 2),
    ('\u{630}', 0xfeab, 2),
    ('\u{631}', 0xfead, 2),
    ('\u{632}', 0xfeaf, 2),
    ('\u{633}', 0xfeb1, 4),
    ('\u{634}', 0xfeb5, 4),
    ('\u{635}', 0xfeb9, 4),
    ('\u{636}', 0xfebd, 4),
    ('\u{637}', 0xfec1, 4),
    ('\u{638}', 0xfec5, 4),
    ('\u{639}', 0xfec9, 4),
    ('\u{63a}', 0xfecd, 4),
    ('\u{641}', 0xfed1, 4),
    ('\u{642}', 0xfed5, 4),
    ('\u{643}', 0xfed9, 4),
    ('\u{644}', 0xfedd, 4),
    ('\u{645}', 0xfee1, 4),
    ('\u{646}', 0xfee5, 4),
    ('\u{647}', 0xfee9, 4),
    ('\u{648}', 0xfeed, 2),
    ('\u{649}', 0xfeef, 2),
    ('\u{64a}', 0xfef1, 4),
    // Persian and Urdu.
    ('\u{679}', 0xfb66, 4),
    ('\u{67e}', 0xfb56, 4),
    ('\u{686}', 0xfb7a, 4),
    ('\u{688}', 0xfb88, 2),
    ('\u{691}', 0xfb8c, 2),
    ('\u{698}', 0xfb8a, 2),
    ('\u{6a9}', 0xfb8e, 4),
    ('\u{6af}', 0xfb92, 4),
    ('\u{6ba}', 0xfb9e, 2),
    ('\u{6be}', 0xfbaa, 4),
    ('\u{6c1}', 0xfba6, 4),
    ('\u{6cc}', 0xfbfc, 4),
    ('\u{6d2}', 0xfbae, 2),
];

/// A line which only makes the word before it longer.
const TATWEEL: char = '\u{640}';

/// Whether `c` is written from right to left. Ready-made Arabic forms are not
/// counted: who prints them has put them in order already.
#[inline]
pub fn is_rtl(c: char) -> bool {
    matches!(c, '\u{5be}'..='\u{5ff}' | '\u{608}'..='\u{6ef}' | '\u{6fa}'..='\u{8ff}')
        && !is_digit(c)
}

fn is_digit(c: char) -> bool {
    matches!(c, '0'..='9' | '\u{660}'..='\u{669}' | '\u{6f0}'..='\u{6f9}')
}

fn letter(c: char) -> Option<(u32, u8)> {
    let at = LETTERS.binary_search_by_key(&c, |letter| letter.0).ok()?;
    Some((LETTERS[at].1, LETTERS[at].2))
}

/// The form of the character at `i`, which depends on its neighbours.
fn shaped(chars: &[char], i: usize) -> char {
    let Some((first, forms)) = letter(chars[i]) else { return chars[i] };
    let joins_next = |c: char| c == TATWEEL || letter(c).is_some_and(|(_, forms)| forms == 4);
    let joins_last = |c: char| c == TATWEEL || letter(c).is_some_and(|(_, forms)| forms > 1);
    let before = forms > 1 && i > 0 && joins_next(chars[i - 1]);
    let after = forms == 4 && chars.get(i + 1).is_some_and(|&c| joins_last(c));
    let form = match (before, after) {
        (false, false) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (true, true) => 3,
    };
    char::from_u32(first + form).unwrap_or(chars[i])
}

fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        c => c,
    }
}

/// Lay out a line with one character for each cell. `None` if it reads from left
/// to right throughout, as nearly all do.
pub fn lay(chars: &[char]) -> Option<Line> {
    if !chars.iter().any(|&c| is_rtl(c)) {
        return None;
    }
    let mut glyphs: Vec<char> = (0..chars.len()).map(|i| shaped(chars, i)).collect();
    let mut from: Vec<usize> = (0..chars.len()).collect();
    // Letters and wide characters of other scripts end a run.
    let wide = |c: char| unicode_width::UnicodeWidthChar::width(c) == Some(2);
    let ends = |c: char| !is_rtl(c) && !is_digit(c) && (c.is_alphabetic() || wide(c));
    let mut i = 0;
    while i < chars.len() {
        if !is_rtl(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut end = i + 1;
        while i < chars.len() && !ends(chars[i]) {
            i += 1;
            if is_rtl(chars[i - 1]) {
                end = i;
            }
        }
        // A number after the last word belongs to it.
        let space = chars[end..].iter().take_while(|&&c| c == ' ').count();
        let number = chars[end + space..].iter().take_while(|&&c| is_digit(c)).count();
        let after = chars.get(end + space + number);
        if space <= 1 && number > 0 && after.is_none_or(|&c| c == ' ') {
            end += space + number;
        }
        i = end;

        for glyph in &mut glyphs[start..end] {
            *glyph = mirrored(*glyph);
        }
        glyphs[start..end].reverse();
        from[start..end].reverse();
        // Numbers keep their direction, with the signs inside them.
        let mut at = start;
        while at < end {
            if !is_digit(glyphs[at]) {
                at += 1;
                continue;
            }
            let first = at;
            let mut last = at;
            while at < end && (is_digit(glyphs[at]) || matches!(glyphs[at], '.' | ',' | ':' | '/')) {
                if is_digit(glyphs[at]) {
                    last = at;
                }
                at += 1;
            }
            glyphs[first..=last].reverse();
            from[first..=last].reverse();
        }
    }
    let mut to = vec![0; from.len()];
    for (place, &i) in from.iter().enumerate() {
        to[i] = place;
    }
    Some(Line { glyphs, from, to })
}

/// A whole text as it looks, for menus and labels.
pub fn text(text: &str) -> Option<String> {
    // Marks over letters have no cell of their own.
    let has = |c: &char| unicode_width::UnicodeWidthChar::width(*c) != Some(0);
    text.chars().any(is_rtl).then(|| {
        let chars: Vec<char> = text.chars().filter(has).collect();
        lay(&chars).map_or_else(|| text.into(), |line| line.glyphs.into_iter().collect())
    })
}

/// For each character of a line: the column where it stands and how it looks, or
/// nothing for a mark without a cell of its own. `None` without such text.
pub fn places(line: &[char]) -> Option<Vec<Option<(usize, char)>>> {
    use unicode_width::UnicodeWidthChar;
    if !line.iter().any(|&c| is_rtl(c)) {
        return None;
    }
    let solid: Vec<usize> = (0..line.len()).filter(|&i| line[i].width() != Some(0)).collect();
    let chars: Vec<char> = solid.iter().map(|&i| line[i]).collect();
    let laid = lay(&chars)?;
    let mut places = vec![None; line.len()];
    let mut column = 0;
    for (glyph, &from) in laid.glyphs.iter().zip(&laid.from) {
        places[solid[from]] = Some((column, *glyph));
        column += glyph.width().unwrap_or(1);
    }
    Some(places)
}

/// The column of a caret in front of character `index`.
pub fn caret(line: &[char], index: usize) -> Option<usize> {
    let places = places(line)?;
    let at = |i: usize| places[i].map(|(column, _)| (column, is_rtl(line[i])));
    // In front of a letter is at its right, where the reading goes left.
    if let Some((column, rtl)) = (index..line.len()).find_map(at) {
        return Some(column + usize::from(rtl));
    }
    let (column, rtl) = (0..line.len()).rev().find_map(at)?;
    Some(column + usize::from(!rtl))
}

/// The character in front of which a click in `column` puts the caret.
pub fn index_at(line: &[char], column: usize) -> Option<usize> {
    let places = places(line)?;
    let hit = places.iter().position(|place| place.is_some_and(|(at, _)| at == column));
    Some(hit.unwrap_or(line.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(line: &str) -> String {
        text(line).unwrap_or_else(|| line.into())
    }

    #[test]
    fn letters_are_in_order_for_the_search() {
        assert!(LETTERS.is_sorted_by_key(|letter| letter.0));
    }

    #[test]
    fn plain_lines_are_left_alone() {
        assert_eq!(lay(&"ls -la | grep x".chars().collect::<Vec<_>>()), None);
        assert_eq!(text("日本語"), None);
    }

    #[test]
    fn letters_join_their_neighbours() {
        // Beh, beh, beh: first, middle and last form, from right to left.
        assert_eq!(look("\u{628}\u{628}\u{628}"), "\u{fe90}\u{fe92}\u{fe91}");
        // Alef does not join the letter after it.
        assert_eq!(look("\u{627}\u{628}"), "\u{fe8f}\u{fe8d}");
        // Alone.
        assert_eq!(look("\u{628}"), "\u{fe8f}");
    }

    #[test]
    fn only_the_run_turns_around() {
        assert_eq!(look("cd \u{5d0}\u{5d1}\u{5d2} x"), "cd \u{5d2}\u{5d1}\u{5d0} x");
        // Words of one run swap places too.
        assert_eq!(look("\u{5d0} \u{5d1}"), "\u{5d1} \u{5d0}");
        // A name of a file keeps its ending at the right.
        assert_eq!(look("\u{5d0}\u{5d1}.txt"), "\u{5d1}\u{5d0}.txt");
    }

    #[test]
    fn numbers_and_brackets_inside_a_run() {
        assert_eq!(look("\u{5d0} 12.5 \u{5d1}"), "\u{5d1} 12.5 \u{5d0}");
        assert_eq!(look("\u{5d0} (\u{5d1}) \u{5d2}"), "\u{5d2} (\u{5d1}) \u{5d0}");
        assert_eq!(look("\u{5d0} 20"), "20 \u{5d0}");
    }

    #[test]
    fn places_lead_back_to_characters() {
        let chars: Vec<char> = "a \u{5d0}\u{5d1} 7 \u{5d2}".chars().collect();
        let line = lay(&chars).unwrap();
        for i in 0..chars.len() {
            assert_eq!(line.from[line.to[i]], i);
        }
        assert_eq!(line.to[2], 7);
    }

    #[test]
    fn the_caret_follows_the_reading() {
        // "a", space, then two letters which read from right to left.
        let line: Vec<char> = "a \u{5d0}\u{5d1}".chars().collect();
        assert_eq!(caret(&line, 0), Some(0));
        assert_eq!(caret(&line, 2), Some(4));
        assert_eq!(caret(&line, 3), Some(3));
        assert_eq!(caret(&line, 4), Some(2));
        assert_eq!(index_at(&line, 3), Some(2));
        assert_eq!(index_at(&line, 9), Some(4));
        assert_eq!(caret(&['a'], 1), None);
        // A vowel mark has no cell.
        let line: Vec<char> = "\u{628}\u{64e}\u{628}".chars().collect();
        let places = places(&line).unwrap();
        assert_eq!(places, [Some((1, '\u{fe91}')), None, Some((0, '\u{fe90}'))]);
    }

    #[test]
    fn shaping_twice_changes_nothing() {
        let once = look("\u{628}\u{628} x");
        assert_eq!(look(&once), once);
    }
}
