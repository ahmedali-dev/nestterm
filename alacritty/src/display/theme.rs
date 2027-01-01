//! NestTerm colour themes.

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::{fs, io};

use crate::config::color::Colors;
use crate::display::color::Rgb;
use crate::display::dock;

/// Theme used when none has been chosen.
pub const INITIAL: &str = "nest-midnight";

/// Used for the system's light mode when no other was chosen.
pub const INITIAL_LIGHT: &str = "catppuccin-latte";

/// Theme that keeps the colours from the configuration file.
pub const DEFAULT: &str = "default";

/// Colours of NestTerm's own interface.
#[derive(Debug, Clone, Copy)]
pub struct UiColors {
    pub accent: Rgb,
    pub success: Rgb,
    pub error: Rgb,
    pub muted: Rgb,
}

impl UiColors {
    pub fn blend(&self, to: &Self, t: f32) -> Self {
        let mix = crate::display::design::mix;
        Self {
            accent: mix(self.accent, to.accent, t),
            success: mix(self.success, to.success, t),
            error: mix(self.error, to.error, t),
            muted: mix(self.muted, to.muted, t),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    background: u32,
    foreground: u32,
    /// The eight normal colours, then the eight bright ones.
    ansi: [u32; 16],
    accent: u32,
    muted: u32,
}

#[rustfmt::skip]
const BUILTIN: &[Theme] = &[
    Theme {
        id: "nest-midnight", name: "Nest Midnight",
        background: 0x10121b, foreground: 0xdfe3f4, accent: 0x8b7cf6, muted: 0x7c829e,
        ansi: [0x2a2e42, 0xfb7185, 0x4ade9f, 0xfbcf6b, 0x6ea8fe, 0xd29bff, 0x52d6e8, 0xc9cee4,
               0x565c7a, 0xfda4af, 0x86efbf, 0xfde29b, 0x9cc4ff, 0xe4c2ff, 0x93e9f4, 0xffffff],
    },
    Theme {
        id: "rose-pine", name: "Rosé Pine",
        background: 0x191724, foreground: 0xe0def4, accent: 0xc4a7e7, muted: 0x908caa,
        ansi: [0x26233a, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x3e8fb0, 0xc4a7e7, 0xebbcba, 0xe0def4,
               0x6e6a86, 0xeb6f92, 0x9ccfd8, 0xf6c177, 0x3e8fb0, 0xc4a7e7, 0xebbcba, 0xffffff],
    },
    Theme {
        id: "one-dark", name: "One Dark",
        background: 0x282c34, foreground: 0xd7dae0, accent: 0x61afef, muted: 0x8b92a0,
        ansi: [0x3f4451, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf,
               0x5c6370, 0xff7a85, 0xb5e890, 0xffd68a, 0x7cc0ff, 0xe08bf7, 0x6fd8e5, 0xffffff],
    },
    Theme {
        id: "github-dark", name: "GitHub Dark",
        background: 0x0d1117, foreground: 0xe6edf3, accent: 0x2f81f7, muted: 0x7d8590,
        ansi: [0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4,
               0x6e7681, 0xffa198, 0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xffffff],
    },
    Theme {
        id: "warp-dark", name: "Warp Dark",
        background: 0x222525, foreground: 0xe6e6e6, accent: 0x16b8c4, muted: 0x80868a,
        ansi: [0x3a3d3d, 0xff7b7b, 0x3ee88f, 0xf6f7a8, 0x6fa8ff, 0xf7a1f0, 0x22c7c9, 0xd5d5d5,
               0x6b6f70, 0xff9a9a, 0x6ff2ad, 0xfbfcc4, 0xaecbfa, 0xfbc0f6, 0x6fe3e4, 0xffffff],
    },
    Theme {
        id: "warp-teal", name: "Warp Teal",
        background: 0x0b1a21, foreground: 0xd9ccb0, accent: 0x3f8f9f, muted: 0x8a8373,
        ansi: [0x1d333d, 0xe8737a, 0x8fbf8a, 0xe0c58f, 0x3d8fb0, 0xb58fc4, 0x56b9b0, 0xd9ccb0,
               0x4f6670, 0xf29096, 0xa9d6a3, 0xf0d9a8, 0x5fb3d4, 0xcfabde, 0x7fd8cf, 0xf5ecd9],
    },
    Theme {
        id: "catppuccin-mocha", name: "Catppuccin Mocha",
        background: 0x1e1e2e, foreground: 0xcdd6f4, accent: 0xcba6f7, muted: 0x9399b2,
        ansi: [0x45475a, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xbac2de,
               0x585b70, 0xf38ba8, 0xa6e3a1, 0xf9e2af, 0x89b4fa, 0xf5c2e7, 0x94e2d5, 0xa6adc8],
    },
    Theme {
        id: "tokyo-night", name: "Tokyo Night",
        background: 0x1a1b26, foreground: 0xc0caf5, accent: 0x7aa2f7, muted: 0x737aa2,
        ansi: [0x15161e, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xa9b1d6,
               0x414868, 0xf7768e, 0x9ece6a, 0xe0af68, 0x7aa2f7, 0xbb9af7, 0x7dcfff, 0xc0caf5],
    },
    Theme {
        id: "dracula", name: "Dracula",
        background: 0x282a36, foreground: 0xf8f8f2, accent: 0xbd93f9, muted: 0x8b95c9,
        ansi: [0x21222c, 0xff5555, 0x50fa7b, 0xf1fa8c, 0xbd93f9, 0xff79c6, 0x8be9fd, 0xf8f8f2,
               0x6272a4, 0xff6e6e, 0x69ff94, 0xffffa5, 0xd6acff, 0xff92df, 0xa4ffff, 0xffffff],
    },
    Theme {
        id: "nord", name: "Nord",
        background: 0x2e3440, foreground: 0xd8dee9, accent: 0x88c0d0, muted: 0x8f9bb3,
        ansi: [0x3b4252, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x88c0d0, 0xe5e9f0,
               0x4c566a, 0xbf616a, 0xa3be8c, 0xebcb8b, 0x81a1c1, 0xb48ead, 0x8fbcbb, 0xeceff4],
    },
    Theme {
        id: "gruvbox-dark", name: "Gruvbox Dark",
        background: 0x282828, foreground: 0xebdbb2, accent: 0xfe8019, muted: 0xa89984,
        ansi: [0x282828, 0xcc241d, 0x98971a, 0xd79921, 0x458588, 0xb16286, 0x689d6a, 0xa89984,
               0x928374, 0xfb4934, 0xb8bb26, 0xfabd2f, 0x83a598, 0xd3869b, 0x8ec07c, 0xebdbb2],
    },
    Theme {
        id: "catppuccin-latte", name: "Catppuccin Latte",
        background: 0xeff1f5, foreground: 0x4c4f69, accent: 0x8839ef, muted: 0x6c6f85,
        ansi: [0x5c5f77, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xacb0be,
               0x6c6f85, 0xd20f39, 0x40a02b, 0xdf8e1d, 0x1e66f5, 0xea76cb, 0x179299, 0xbcc0cc],
    },
];

/// Warp's own theme files, see `themes/warp/NOTICE`.
const BUNDLED: &[(&str, &str)] = &[
    ("warp_dark", include_str!("../../themes/warp/warp_dark.yaml")),
    ("warp_light", include_str!("../../themes/warp/warp_light.yaml")),
    ("warp", include_str!("../../themes/warp/warp.yaml")),
    ("ayu_dark", include_str!("../../themes/warp/ayu_dark.yaml")),
    ("cyber_wave", include_str!("../../themes/warp/cyber_wave.yaml")),
    ("dark_city", include_str!("../../themes/warp/dark_city.yaml")),
    ("everforest_hard", include_str!("../../themes/warp/everforest_hard.yaml")),
    ("fancy_dracula", include_str!("../../themes/warp/fancy_dracula.yaml")),
    ("jellyfish", include_str!("../../themes/warp/jellyfish.yaml")),
    ("kanagawa", include_str!("../../themes/warp/kanagawa.yaml")),
    ("koi", include_str!("../../themes/warp/koi.yaml")),
    ("leafy", include_str!("../../themes/warp/leafy.yaml")),
    ("marble", include_str!("../../themes/warp/marble.yaml")),
    ("monokai_pro", include_str!("../../themes/warp/monokai_pro.yaml")),
    ("night_owl", include_str!("../../themes/warp/night_owl.yaml")),
    ("pink_city", include_str!("../../themes/warp/pink_city.yaml")),
    ("red_rock", include_str!("../../themes/warp/red_rock.yaml")),
    ("snowy", include_str!("../../themes/warp/snowy.yaml")),
    ("solarized_dark", include_str!("../../themes/warp/solarized_dark.yaml")),
    ("solarized_light", include_str!("../../themes/warp/solarized_light.yaml")),
    ("synthwave_84", include_str!("../../themes/warp/synthwave_84.yaml")),
    ("willow_dream", include_str!("../../themes/warp/willow_dream.yaml")),
];

/// Most theme files read from the user's folder.
const MAX_USER_THEMES: usize = 200;

/// Built-in themes, then Warp's, then the files in `~/.config/nestterm/themes`.
/// A later theme replaces an earlier one with the same name.
pub fn all() -> &'static [Theme] {
    if let Some(themes) = *ALL.read().unwrap_or_else(|e| e.into_inner()) {
        return themes;
    }
    reload()
}

static ALL: RwLock<Option<&'static [Theme]>> = RwLock::new(None);

/// Read the themes again after a file changed.
///
/// The old list is leaked as others may still borrow it; files only change when
/// a theme is edited by hand on the settings page.
fn reload() -> &'static [Theme] {
    let mut themes: Vec<Theme> = BUILTIN.to_vec();
    for &(stem, text) in BUNDLED {
        add(&mut themes, stem, text);
    }
    if !cfg!(test) {
        for (_, stem, text) in folder().map(|dir| user_files(&dir)).unwrap_or_default() {
            add(&mut themes, &stem, &text);
        }
    }
    let themes: &'static [Theme] = themes.leak();
    *ALL.write().unwrap_or_else(|e| e.into_inner()) = Some(themes);
    themes
}

/// Where the user's theme files are.
fn folder() -> Option<PathBuf> {
    alacritty_terminal::settings::directory().map(|dir| dir.join("themes"))
}

fn id_of(stem: &str) -> String {
    stem.to_lowercase().replace(['_', ' '], "-")
}

/// Path, stem and text of every theme file in a folder.
fn user_files(dir: &Path) -> Vec<(PathBuf, String, String)> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "yaml" || e == "yml"))
        .filter(|path| path.metadata().is_ok_and(|m| m.is_file() && m.len() < MAX_FILE))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .take(MAX_USER_THEMES)
        .filter_map(|path| {
            let stem = path.file_stem()?.to_str()?.to_owned();
            let text = fs::read_to_string(&path).ok()?;
            Some((path, stem, text))
        })
        .collect()
}

const MAX_FILE: u64 = 64 * 1024;

/// The colours which can be edited, in the order of [`Theme::color`].
pub const SLOTS: [&str; 12] = [
    "Background", "Text", "Accent", "Muted", "Black", "Red", "Green", "Yellow", "Blue",
    "Magenta", "Cyan", "White",
];

/// `#rrggbb` with the `#` optional, as typed on the settings page.
pub fn parse_color(text: &str) -> Option<u32> {
    let digits = text.trim().trim_start_matches('#');
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(digits, 16).ok())?
}

/// Letters and digits of a theme's name, joined by `-`; safe as a file name.
fn slug(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("-").chars().take(48).collect()
}

/// The file behind a theme the user made.
fn file_of(dir: &Path, id: &str) -> Option<PathBuf> {
    user_files(dir).into_iter().rev().find(|(_, stem, _)| id_of(stem) == id).map(|f| f.0)
}

/// Whether a theme comes from the user's folder and can be changed.
pub fn is_custom(id: &str) -> bool {
    folder().is_some_and(|dir| file_of(&dir, id).is_some())
}

/// A name and id which no theme has yet.
fn free_name(wanted: &str) -> (String, String) {
    let base = if slug(wanted).is_empty() { "My theme" } else { wanted.trim() };
    (1..)
        .map(|n| if n == 1 { base.to_owned() } else { format!("{base} {n}") })
        .map(|name| (slug(&name), name))
        .find(|(id, _)| id != DEFAULT && find(id).is_none())
        .map(|(id, name)| (name, id))
        .unwrap()
}

fn write(dir: &Path, path: Option<PathBuf>, id: &str, theme: &Theme) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = path.unwrap_or_else(|| dir.join(format!("{id}.yaml")));
    fs::write(path, theme.to_yaml())
}

fn no_folder() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "no home folder")
}

/// Copy a theme into the user's folder; returns the new id.
pub fn copy_of(base: &str) -> io::Result<String> {
    let dir = folder().ok_or_else(no_folder)?;
    let mut theme = *find(base).or_else(|| find(INITIAL)).ok_or_else(no_folder)?;
    let (name, id) = free_name(&format!("My {}", theme.name));
    theme.name = name.leak();
    write(&dir, None, &id, &theme)?;
    reload();
    Ok(id)
}

/// Change one colour. A theme which is not the user's own is copied first.
pub fn set_color(id: &str, slot: usize, color: u32) -> io::Result<String> {
    let dir = folder().ok_or_else(no_folder)?;
    let id = if file_of(&dir, id).is_some() { id.to_owned() } else { copy_of(id)? };
    let mut theme = *find(&id).ok_or_else(no_folder)?;
    theme.set(slot, color);
    write(&dir, file_of(&dir, &id), &id, &theme)?;
    reload();
    Ok(id)
}

/// Rename the user's theme; returns its new id.
pub fn rename(id: &str, name: &str) -> Result<String, &'static str> {
    let dir = folder().ok_or("No home folder")?;
    let old = file_of(&dir, id).ok_or("Only your own themes can be renamed")?;
    let name = name.replace(['"', '\''], "");
    let name = name.trim();
    if slug(name).is_empty() {
        return Err("Type a name with letters or digits");
    }
    let mut theme = *find(id).ok_or("That theme has gone")?;
    let (name, new_id) =
        if slug(name) == id { (name.to_owned(), id.to_owned()) } else { free_name(name) };
    theme.name = name.leak();
    let failed = "Could not write the theme file";
    if new_id == id {
        write(&dir, Some(old), &new_id, &theme).map_err(|_| failed)?;
    } else {
        write(&dir, None, &new_id, &theme).map_err(|_| failed)?;
        fs::remove_file(old).map_err(|_| "Could not remove the old file")?;
    }
    reload();
    Ok(new_id)
}

/// Add a Warp theme file to the user's folder.
pub fn import(path: &str) -> Result<String, &'static str> {
    let dir = folder().ok_or("No home folder")?;
    let path = path.trim().trim_matches(['"', '\'']);
    let path = match (path.strip_prefix("~/"), home::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    };
    let meta = fs::metadata(&path).map_err(|_| "No file at that path")?;
    if !meta.is_file() || meta.len() >= MAX_FILE {
        return Err("That is not a theme file");
    }
    let text = fs::read_to_string(&path).map_err(|_| "Could not read that file")?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("imported");
    let mut theme = parse(stem, &text).ok_or("That file is missing theme colours")?;
    let (name, id) = free_name(theme.name);
    theme.name = name.leak();
    write(&dir, None, &id, &theme).map_err(|_| "Could not save the theme")?;
    reload();
    Ok(id)
}

/// Remove a theme the user made.
pub fn delete(id: &str) -> io::Result<()> {
    let dir = folder().ok_or_else(no_folder)?;
    fs::remove_file(file_of(&dir, id).ok_or_else(no_folder)?)?;
    reload();
    Ok(())
}

fn add(themes: &mut Vec<Theme>, stem: &str, text: &str) {
    let Some(theme) = parse(stem, text) else {
        log::warn!("Theme {stem} is missing colours, skipped");
        return;
    };
    match themes.iter_mut().find(|t| t.id == theme.id) {
        Some(old) => *old = theme,
        None => themes.push(theme),
    }
}

/// Read the parts of a Warp theme file which NestTerm uses.
fn parse(stem: &str, text: &str) -> Option<Theme> {
    const NAMES: [&str; 8] =
        ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    let (mut background, mut foreground, mut accent, mut name) = (None, None, None, None);
    let mut muted = None;
    let mut ansi = [None; 16];
    let (mut section, mut shade) = ("", 0);
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(':') else { continue };
        let value = value.trim();
        if !line.starts_with([' ', '\t']) {
            section = key;
            match key {
                "background" => background = hex(value),
                "foreground" => foreground = hex(value),
                "accent" => accent = hex(value),
                "muted" => muted = hex(value),
                "name" => name = Some(value.trim_matches(['"', '\'']).to_owned()),
                _ => (),
            }
        } else if section == "accent" || section == "background" {
            // A gradient: its first colour stands for it.
            let slot = if section == "accent" { &mut accent } else { &mut background };
            *slot = slot.or_else(|| hex(value));
        } else if section == "terminal_colors" {
            match key {
                "normal" => shade = 0,
                "bright" => shade = 8,
                _ => {
                    if let Some(i) = NAMES.iter().position(|n| *n == key) {
                        ansi[shade + i] = hex(value);
                    }
                },
            }
        }
    }

    let (background, foreground) = (background?, foreground?);
    let mut colors = [0; 16];
    for (color, read) in colors.iter_mut().zip(ansi) {
        *color = read?;
    }
    let words: Vec<String> = stem
        .split(['_', '-', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        })
        .collect();
    let half = |shift: u32| (((background >> shift) & 0xff) + ((foreground >> shift) & 0xff)) / 2;
    Some(Theme {
        id: stem.to_lowercase().replace(['_', ' '], "-").leak(),
        name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| words.join(" ")).leak(),
        background,
        foreground,
        ansi: colors,
        accent: accent.unwrap_or(colors[4]),
        muted: muted.unwrap_or((half(16) << 16) | (half(8) << 8) | half(0)),
    })
}

/// `#rrggbb`, quoted or not.
fn hex(value: &str) -> Option<u32> {
    let value = value.trim_start_matches(['"', '\'']).strip_prefix('#')?;
    let digits = value.get(..6)?;
    digits.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u32::from_str_radix(digits, 16).ok())?
}

/// The colours which show what a theme looks like.
pub struct Preview {
    pub background: Rgb,
    pub foreground: Rgb,
    pub dots: [Rgb; 3],
}

impl Theme {
    /// The colour of one of the [`SLOTS`].
    pub fn color(&self, slot: usize) -> u32 {
        match slot {
            0 => self.background,
            1 => self.foreground,
            2 => self.accent,
            3 => self.muted,
            _ => self.ansi[(slot - 4).min(7)],
        }
    }

    fn set(&mut self, slot: usize, color: u32) {
        match slot {
            0 => self.background = color,
            1 => self.foreground = color,
            2 => self.accent = color,
            3 => self.muted = color,
            // The bright shade follows the normal one.
            4..12 => (self.ansi[slot - 4], self.ansi[slot + 4]) = (color, color),
            _ => (),
        }
    }

    /// A Warp theme file, with `muted` added.
    fn to_yaml(self) -> String {
        const NAMES: [&str; 8] =
            ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
        let mut text = format!(
            "name: \"{}\"\naccent: \"#{:06x}\"\nmuted: \"#{:06x}\"\nbackground: \"#{:06x}\"\n\
             foreground: \"#{:06x}\"\nterminal_colors:\n",
            self.name, self.accent, self.muted, self.background, self.foreground
        );
        for (shade, colors) in ["normal", "bright"].iter().zip(self.ansi.chunks(8)) {
            text.push_str(&format!("  {shade}:\n"));
            for (name, color) in NAMES.iter().zip(colors) {
                text.push_str(&format!("    {name}: \"#{color:06x}\"\n"));
            }
        }
        text
    }

    pub fn preview(&self) -> Preview {
        Preview {
            background: rgb(self.background),
            foreground: rgb(self.foreground),
            dots: [rgb(self.accent), rgb(self.ansi[2]), rgb(self.ansi[1])],
        }
    }
}

fn rgb(hex: u32) -> Rgb {
    let [_, r, g, b] = hex.to_be_bytes();
    Rgb::new(r, g, b)
}

pub fn find(id: &str) -> Option<&'static Theme> {
    all().iter().find(|theme| theme.id == id)
}

/// Theme from `NESTTERM_THEME` or the settings file.
pub fn saved() -> String {
    std::env::var("NESTTERM_THEME")
        .ok()
        .or_else(|| alacritty_terminal::settings::load("theme"))
        .filter(|id| id == DEFAULT || find(id).is_some())
        .unwrap_or_else(|| INITIAL.into())
}

/// The configured colours with the theme applied on top.
pub fn colors(id: &str, config: &Colors) -> Colors {
    let mut colors = themed(id, config);
    if let Some(look) = dock::look() {
        let primary = &mut colors.primary;
        primary.background = look.background;
        primary.foreground = dock::text_on(look.background, primary.foreground);
    }
    colors
}

fn themed(id: &str, config: &Colors) -> Colors {
    let mut colors = config.clone();
    let Some(theme) = find(id) else { return colors };

    colors.primary.background = rgb(theme.background);
    colors.primary.foreground = rgb(theme.foreground);
    colors.primary.bright_foreground = None;
    colors.primary.dim_foreground = None;
    colors.dim = None;

    let ansi = theme.ansi.map(rgb);
    let normal = &mut colors.normal;
    [
        normal.black,
        normal.red,
        normal.green,
        normal.yellow,
        normal.blue,
        normal.magenta,
        normal.cyan,
        normal.white,
    ] = ansi[..8].try_into().unwrap();
    let bright = &mut colors.bright;
    [
        bright.black,
        bright.red,
        bright.green,
        bright.yellow,
        bright.blue,
        bright.magenta,
        bright.cyan,
        bright.white,
    ] = ansi[8..].try_into().unwrap();
    colors
}

/// Whether a theme has a light background.
pub fn is_light(id: &str) -> bool {
    find(id).is_some_and(|theme| crate::display::design::is_light(rgb(theme.background)))
}

/// The interface's colours, made strong enough to read on the background.
pub fn ui_colors(id: &str) -> UiColors {
    use crate::display::design::readable;
    match find(id) {
        Some(theme) => {
            let (mut bg, mut fg) = (rgb(theme.background), rgb(theme.foreground));
            let mut accent = rgb(theme.accent);
            if let Some(look) = dock::look() {
                (bg, accent) = (look.background, look.accent);
                fg = dock::text_on(bg, fg);
            }
            UiColors {
                accent: readable(accent, bg, fg, 3.),
                success: readable(rgb(theme.ansi[2]), bg, fg, 3.),
                error: readable(rgb(theme.ansi[1]), bg, fg, 3.),
                muted: readable(rgb(theme.muted), bg, fg, 4.5),
            }
        },
        None => UiColors {
            accent: dock::look().map_or(rgb(0x34d399), |look| {
                let text = dock::text_on(look.background, rgb(0xffffff));
                readable(look.accent, look.background, text, 3.)
            }),
            success: rgb(0x4ade80),
            error: rgb(0xf87171),
            muted: rgb(0x9a9a9a),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_text_can_be_read_in_every_theme() {
        use crate::display::design::contrast;
        for theme in all() {
            let ui = ui_colors(theme.id);
            let bg = rgb(theme.background);
            // Themes whose own text is faint cannot do better than that.
            let best = contrast(rgb(theme.foreground), bg);
            assert!(contrast(ui.muted, bg) >= best.min(4.4), "{}", theme.id);
            assert!(contrast(ui.accent, bg) >= best.min(2.9), "{}", theme.id);
        }
        assert!(is_light(INITIAL_LIGHT) && !is_light(INITIAL));
    }

    #[test]
    fn every_bundled_file_is_read() {
        for (stem, text) in BUNDLED {
            assert!(parse(stem, text).is_some(), "{stem}");
        }
        let warp = find("warp-dark").unwrap();
        assert_eq!(warp.name, "Warp Dark");
        let mut ids: Vec<_> = all().iter().map(|t| t.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), all().len());
        assert!(parse("broken", "background: '#000000'").is_none());
        assert_eq!(hex("'#12g456'"), None);
    }

    #[test]
    fn edited_theme_survives_a_round_trip() {
        let mut theme = *find("nord").unwrap();
        theme.name = "My Nord";
        theme.set(0, 0x010203);
        theme.set(5, 0xabcdef);
        let read = parse("my-nord", &theme.to_yaml()).unwrap();
        for slot in 0..SLOTS.len() {
            assert_eq!(read.color(slot), theme.color(slot), "{slot}");
        }
        assert_eq!((read.name, read.id), ("My Nord", "my-nord"));
        assert_eq!(parse_color(" #AbC123 "), Some(0xabc123));
        assert_eq!(parse_color("#abc"), None);
        assert_eq!(slug("../My  Theme!"), "my-theme");
        assert_eq!(free_name("Nord"), ("Nord 2".to_string(), "nord-2".to_string()));
    }

    #[test]
    fn theme_replaces_colours_and_default_keeps_them() {
        let config = Colors::default();
        let nord = colors("nord", &config);
        assert_eq!(nord.primary.background, rgb(0x2e3440));
        assert_eq!(nord.normal.red, rgb(0xbf616a));
        assert_eq!(nord.bright.white, rgb(0xeceff4));

        let kept = colors(DEFAULT, &config);
        assert_eq!(kept.primary.background, config.primary.background);
    }
}
