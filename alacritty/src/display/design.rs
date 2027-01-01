//! One set of rules for colours, shadows and text, shared by every part of the
//! interface, so that menus, cards and settings look like one thing.

use unicode_width::UnicodeWidthChar;

use crate::display::color::Rgb;
use crate::display::tabs::Area;
use crate::renderer::rects::RenderRect;

pub const BLACK: Rgb = Rgb::new(0, 0, 0);
pub const WHITE: Rgb = Rgb::new(0xff, 0xff, 0xff);

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Rgb::new(channel(a.r, b.r), channel(a.g, b.g), channel(a.b, b.b))
}

/// Relative luminance, as WCAG defines it.
fn luminance(color: Rgb) -> f32 {
    let channel = |c: u8| {
        let c = f32::from(c) / 255.;
        if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// Contrast between two colours, from 1 to 21.
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Exit status of a command stopped with Ctrl+C, which is no failure.
pub const STOPPED: i32 = 130;

/// Whether an exit status deserves red.
pub fn failed(exit: Option<i32>) -> bool {
    exit.is_some_and(|code| code != 0 && code != STOPPED)
}

pub fn is_light(color: Rgb) -> bool {
    luminance(color) > 0.4
}

/// `color`, moved towards the text colour until it stands out from `back`.
pub fn readable(color: Rgb, back: Rgb, text: Rgb, wanted: f32) -> Rgb {
    (0..=10)
        .map(|step| mix(color, text, step as f32 / 10.))
        .find(|&color| contrast(color, back) >= wanted)
        .unwrap_or(text)
}

/// The surfaces everything is drawn on, from the back to the front.
#[derive(Debug, Clone, Copy)]
pub struct Surfaces {
    /// Menus and the palette, floating over the output.
    pub menu: Rgb,
    /// Fine outlines around floating things.
    pub edge: Rgb,
    /// A picked row.
    pub picked: Rgb,
}

impl Surfaces {
    pub fn new(bg: Rgb, fg: Rgb, accent: Rgb) -> Self {
        let menu = if is_light(bg) { mix(bg, WHITE, 0.65) } else { mix(bg, fg, 0.055) };
        Self {
            menu,
            edge: mix(menu, fg, 0.16),
            picked: mix(menu, accent, 0.24),
        }
    }
}

/// A floating card: a soft shadow, a fine outline and a surface.
pub fn card(rects: &mut Vec<RenderRect>, a: Area, surface: Rgb, edge: Rgb, radius: f32, scale: f32) {
    // Many faint layers, as a few strong ones show their edges.
    let strength = if is_light(surface) { 0.016 } else { 0.045 };
    for layer in 1..=8 {
        let (grow, alpha) = (layer as f32 * 2. * scale, strength);
        rects.push(RenderRect::rounded(
            a.x - grow,
            a.y - grow + 5. * scale,
            a.width + 2. * grow,
            a.height + 2. * grow,
            BLACK,
            alpha,
            radius + grow,
        ));
    }
    outlined(rects, a, surface, edge, radius, scale);
}

/// A surface with a fine outline.
pub fn outlined(
    rects: &mut Vec<RenderRect>,
    a: Area,
    surface: Rgb,
    edge: Rgb,
    radius: f32,
    scale: f32,
) {
    let line = scale.max(1.);
    fill(rects, a, edge, radius);
    let inner = Area {
        x: a.x + line,
        y: a.y + line,
        width: a.width - 2. * line,
        height: a.height - 2. * line,
    };
    fill(rects, inner, surface, (radius - line).max(0.));
}

pub fn fill(rects: &mut Vec<RenderRect>, a: Area, color: Rgb, radius: f32) {
    rects.push(RenderRect::rounded(a.x, a.y, a.width, a.height, color, 1., radius));
}

/// Columns a text takes: emoji and Chinese letters take two, marks none.
pub fn width(text: &str) -> usize {
    text.chars().map(|c| c.width().unwrap_or(0)).sum()
}

/// Characters in front of display column `column`.
pub fn chars_before(text: &str, column: usize) -> usize {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= column
        })
        .count()
}

/// One item for each cell: the renderer expects a blank after a wide letter.
pub fn cells(text: &str) -> impl Iterator<Item = char> + '_ {
    let turned = super::bidi::text(text);
    let plain = if turned.is_some() { "" } else { text };
    let turned: Vec<char> = turned.iter().flat_map(|text| text.chars()).collect();
    plain.chars().chain(turned).flat_map(|c| {
        let second = (c.width() == Some(2)).then_some(' ');
        (c.width() != Some(0)).then_some(c).into_iter().chain(second)
    })
}

/// `text` cut to `room` columns, ending in `…` when it was longer.
pub fn fit(text: &str, room: usize) -> String {
    if width(text) <= room {
        return text.into();
    }
    if room == 0 {
        return String::new();
    }
    let kept: String = text.chars().take(chars_before(text, room - 1)).collect();
    kept + "…"
}

/// [`fit`] for a width in pixels.
pub fn fit_px(text: &str, room: f32, cell_width: f32) -> String {
    fit(text, (room / cell_width).max(0.) as usize)
}

/// Like [`fit`], leaving out the middle: long file names mostly differ in how
/// they end.
pub fn fit_middle(text: &str, room: usize) -> String {
    if width(text) <= room || room < 8 {
        return fit(text, room);
    }
    let end = fit_end(text, room / 2);
    let start: String = text.chars().take(chars_before(text, room - width(&end))).collect();
    start + &end
}

/// Like [`fit`], keeping the end, where a path names its folder.
pub fn fit_end(text: &str, room: usize) -> String {
    let wide = width(text);
    if wide <= room {
        return text.into();
    }
    if room == 0 {
        return String::new();
    }
    let mut left = wide;
    let end: String = text
        .chars()
        .skip_while(|c| {
            let drop = left > room - 1;
            left -= if drop { c.width().unwrap_or(0) } else { 0 };
            drop
        })
        .collect();
    format!("…{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_is_kept() {
        assert!((contrast(BLACK, WHITE) - 21.).abs() < 0.01);
        let dim = Rgb::new(40, 40, 40);
        assert!(contrast(dim, BLACK) < 4.5);
        assert!(contrast(readable(dim, BLACK, WHITE, 4.5), BLACK) >= 4.5);
        assert_eq!(readable(WHITE, BLACK, WHITE, 4.5), WHITE);
    }

    #[test]
    fn wide_letters_take_two_cells() {
        assert_eq!(width("a漢🙂"), 5);
        assert_eq!(cells("a漢b").collect::<String>(), "a漢 b");
        assert_eq!(chars_before("a漢b", 3), 2);
        assert_eq!(chars_before("a漢b", 2), 1);
        assert_eq!((fit("abcdef", 4).as_str(), fit("abc", 4).as_str()), ("abc…", "abc"));
        let name = "report for the office 2026 final 2.pdf";
        assert_eq!(fit_middle(name, 20), "report for…nal 2.pdf");
        assert!(width(&fit_middle("漢字漢字漢字漢字漢字漢字.txt", 15)) <= 15);
        assert_eq!(fit_middle(name, 60), name);
        assert_eq!((fit_end("abcdef", 4).as_str(), fit_end("a漢b", 3).as_str()), ("…def", "…b"));
    }
}
