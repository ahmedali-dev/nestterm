//! Colours of hypr-dock, which takes them from the wallpaper.
//!
//! With "Match the dock" on, the window has the dock's tint, accent and
//! transparency. The colours of text stay those of the theme.

use std::path::PathBuf;
use std::sync::RwLock;

use crate::display::color::Rgb;
use crate::display::design::{contrast, is_light};
use crate::display::learn::MATCH_DOCK;
use crate::display::theme::parse_color;

/// How solid cards are on the glass.
pub const PANEL: f32 = 0.4;

/// How solid the window is where the dock would be clear. The dock holds icons,
/// but small text has to be read over a bright wallpaper.
const READABLE: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub background: Rgb,
    pub accent: Rgb,
    pub opacity: f32,
}

static LOOK: RwLock<Option<Look>> = RwLock::new(None);

/// The dock's settings, if it is installed.
pub fn file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| Some(home::home_dir()?.join(".config")))?;
    let file = config.join("quickshell/hypr-dock/settings.json");
    file.is_file().then_some(file)
}

/// Read the dock's colours again. A file which makes no sense, as one being
/// written, leaves them as they are.
pub fn reload() {
    let text = file().and_then(|file| std::fs::read_to_string(file).ok());
    if let Some(look) = text.and_then(|text| parse(&text)) {
        *LOOK.write().unwrap_or_else(|e| e.into_inner()) = Some(look);
    }
}

/// The colours to match, unless that is switched off or there is no dock.
pub fn look() -> Option<Look> {
    if !MATCH_DOCK.get() {
        return None;
    }
    *LOOK.read().unwrap_or_else(|e| e.into_inner())
}

fn parse(text: &str) -> Option<Look> {
    let settings: serde_json::Value = serde_json::from_str(text).ok()?;
    let color = |key: &str| {
        let [_, r, g, b] = parse_color(settings.get(key)?.as_str()?)?.to_be_bytes();
        Some(Rgb::new(r, g, b))
    };
    let background = color("backgroundColor")?;
    let opacity = settings.get("backgroundOpacity").and_then(|v| v.as_f64()).unwrap_or(0.5) as f32;
    // The dock's flat theme is this much more solid.
    let flat = settings.get("themeName").and_then(|v| v.as_str()) == Some("pure-graphite");
    let opacity = opacity + if flat { 0.18 } else { 0. };
    Some(Look {
        background,
        accent: color("accentColor").unwrap_or(background),
        opacity: READABLE + (1. - READABLE) * opacity.clamp(0., 1.),
    })
}

/// The theme's text colour, or the dock's where that could not be read.
pub fn text_on(back: Rgb, text: Rgb) -> Rgb {
    if contrast(text, back) >= 4.5 {
        text
    } else if is_light(back) {
        Rgb::new(0x0b, 0x16, 0x22)
    } else {
        Rgb::new(0xf4, 0xf6, 0xf8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_of_the_dock_are_read() {
        let look = parse(
            r##"{"themeName":"liquid-glass","backgroundOpacity":0.34,
                "backgroundColor":"#332121","accentColor":"#9e4f4f"}"##,
        )
        .unwrap();
        assert_eq!(look.background, Rgb::new(0x33, 0x21, 0x21));
        assert_eq!(look.accent, Rgb::new(0x9e, 0x4f, 0x4f));
        assert!((look.opacity - 0.736).abs() < 0.001);

        let flat = r##"{"themeName":"pure-graphite","backgroundOpacity":0.9,"backgroundColor":"#101010"}"##;
        assert_eq!(parse(flat).unwrap().opacity, 1.);
        // Half written, or something else.
        assert_eq!(parse(r##"{"backgroundColor":"#33"##), None);
        assert_eq!(parse(r##"{"backgroundColor":"red"}"##), None);
        assert_eq!(parse("[]"), None);
    }

    #[test]
    fn text_can_be_read_on_the_tint() {
        let dark = Rgb::new(0x33, 0x21, 0x21);
        let cream = Rgb::new(0xeb, 0xdb, 0xb2);
        assert_eq!(text_on(dark, cream), cream);
        // The text of a light theme.
        assert!(contrast(text_on(dark, Rgb::new(0x4c, 0x4f, 0x69)), dark) >= 4.5);
        assert!(contrast(text_on(cream, cream), cream) >= 4.5);

        // Over a nearly white part of the wallpaper.
        let bright = Rgb::new(0xe0, 0xe0, 0xe0);
        let solid = READABLE + (1. - READABLE) * 0.34;
        let seen = crate::display::design::mix(bright, dark, solid);
        assert!(contrast(cream, seen) >= 4.5);
    }
}
