//! Spacing and corner sizes, chosen by number on the settings pages.

use std::sync::RwLock;

use alacritty_terminal::settings;
use alacritty_terminal::term::blocks::MAX_GAP;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Margin,
    SidePadding,
    BlockGap,
    BlockPadding,
    InputPadding,
    InputBottom,
    BlockRadius,
    InputRadius,
    TabRadius,
    MenuRadius,
    MenuRows,
}

impl Field {
    pub const ALL: [Self; 11] = [
        Self::Margin,
        Self::SidePadding,
        Self::BlockGap,
        Self::BlockPadding,
        Self::InputPadding,
        Self::InputBottom,
        Self::BlockRadius,
        Self::InputRadius,
        Self::TabRadius,
        Self::MenuRadius,
        Self::MenuRows,
    ];

    /// Name in the settings file.
    fn key(self) -> &'static str {
        match self {
            Self::Margin => "margin",
            Self::SidePadding => "side_padding",
            Self::BlockGap => "block_margin",
            Self::BlockPadding => "block_padding",
            Self::InputPadding => "input_padding",
            Self::InputBottom => "input_margin_bottom",
            Self::BlockRadius => "block_radius",
            Self::InputRadius => "input_radius",
            Self::TabRadius => "tab_radius",
            Self::MenuRadius => "menu_radius",
            Self::MenuRows => "menu_rows",
        }
    }

    /// Smallest, largest, default and the step of the arrows.
    fn range(self) -> (u32, u32, u32, u32) {
        match self {
            Self::Margin => (0, 48, 8, 1),
            Self::SidePadding => (12, 120, 24, 2),
            Self::BlockGap => (0, 144, 18, 1),
            Self::BlockPadding => (0, 40, 9, 1),
            Self::InputPadding => (0, 3, 0, 1),
            Self::InputBottom => (0, 200, 0, 1),
            Self::BlockRadius => (0, 32, 12, 1),
            Self::InputRadius => (0, 32, 14, 1),
            Self::TabRadius => (0, 24, 10, 1),
            Self::MenuRadius => (0, 24, 10, 1),
            Self::MenuRows => (3, 14, 7, 1),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Margin => "Outer margin",
            Self::SidePadding => "Side padding",
            Self::BlockGap => "Block margin",
            Self::BlockPadding => "Block padding",
            Self::InputPadding => "Input padding",
            Self::InputBottom => "Bottom margin",
            Self::BlockRadius => "Block corners",
            Self::InputRadius => "Input corners",
            Self::TabRadius => "Tab corners",
            Self::MenuRadius => "Menu corners",
            Self::MenuRows => "Menu size",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Margin => "Window edge to the cards",
            Self::SidePadding => "Left and right, inside",
            Self::BlockGap => "Space between blocks",
            Self::BlockPadding => "Top and bottom, inside",
            Self::InputPadding => "Extra lines, top and bottom",
            Self::InputBottom => "Space under the input",
            Self::MenuRows => "Entries shown at once",
            _ => "Corner radius",
        }
    }

    /// A value with its unit.
    pub fn show(self, value: u32) -> String {
        match self {
            Self::InputPadding | Self::MenuRows => {
                format!("{value} line{}", if value == 1 { "" } else { "s" })
            },
            _ => format!("{value} px"),
        }
    }

    pub fn clamp(self, value: u32) -> u32 {
        let (min, max, ..) = self.range();
        value.clamp(min, max)
    }

    /// Where a value is between the smallest and the largest, in thousandths.
    pub fn place(self, value: u32) -> u32 {
        let (min, max, ..) = self.range();
        (self.clamp(value) - min) * 1000 / (max - min)
    }

    /// The value at such a place.
    pub fn at_place(self, place: u32) -> u32 {
        let (min, max, ..) = self.range();
        min + (place.min(1000) * (max - min) + 500) / 1000
    }

    pub fn stepped(self, value: u32, step: i32) -> u32 {
        let by = self.range().3 as i64 * i64::from(step);
        self.clamp((i64::from(value) + by).max(0) as u32)
    }

    /// Read a stored value, including the names used by earlier versions.
    pub fn default_value(self) -> u32 {
        self.range().2
    }

    fn parse(self, text: &str) -> Option<u32> {
        let named = match (self, text) {
            (Self::SidePadding, "small") => Some(12),
            (Self::SidePadding, "normal") => Some(24),
            (Self::SidePadding, "large") => Some(44),
            (Self::SidePadding, "extra") => Some(68),
            (Self::BlockPadding, "none") => Some(0),
            (Self::BlockPadding, "normal") => Some(9),
            (Self::BlockPadding, "large") => Some(18),
            _ => None,
        };
        named.or_else(|| text.trim().parse().ok()).map(|value| self.clamp(value))
    }
}

/// The space between blocks as earlier versions kept it: under `gap`, in lines.
fn margin_from_lines(text: &str) -> Option<u32> {
    let lines = match text.trim() {
        "none" => 0,
        "normal" => 1,
        "wide" => 2,
        "extra" => 3,
        number => number.parse::<u32>().ok()?.min(6),
    };
    Some(Field::BlockGap.clamp(lines * 24))
}

/// All chosen values, indexed by [`Field`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape([u32; Field::ALL.len()]);

impl Default for Shape {
    fn default() -> Self {
        Self(Field::ALL.map(|field| field.range().2))
    }
}

impl Shape {
    pub fn get(&self, field: Field) -> u32 {
        self.0[field as usize]
    }

    /// A value in pixels at this scale factor.
    pub fn px(&self, field: Field, scale: f32) -> f32 {
        self.get(field) as f32 * scale
    }

    /// Room above and below a block's text, in rows of this height. The grid
    /// only has whole rows, so the padding takes up what the margin leaves of
    /// them: the margin is then exact to the pixel.
    pub fn padding_rows(&self, cell_height: f32, scale: f32) -> f32 {
        let rows = f32::from(self.gap_rows(cell_height, scale));
        ((rows - self.margin_rows(cell_height, scale)) / 2.).max(0.)
    }

    /// The space between two blocks, in rows of this height.
    pub fn margin_rows(&self, cell_height: f32, scale: f32) -> f32 {
        self.px(Field::BlockGap, scale) / cell_height.max(1.)
    }

    /// Empty rows kept between two blocks: the margin and both paddings.
    pub fn gap_rows(&self, cell_height: f32, scale: f32) -> u8 {
        let margin = self.margin_rows(cell_height, scale);
        let padding = self.px(Field::BlockPadding, scale) / cell_height.max(1.);
        // Padding may lose a little when that saves a row, the margin may not.
        let rows = (margin + 2. * padding - 0.25).max(margin).ceil();
        rows.min(f32::from(MAX_GAP)) as u8
    }
}

static CURRENT: RwLock<Option<Shape>> = RwLock::new(None);

/// The values in use, read from the settings file the first time.
pub fn current() -> Shape {
    if let Some(shape) = *CURRENT.read().unwrap_or_else(|e| e.into_inner()) {
        return shape;
    }
    let mut shape = Shape::default();
    if !cfg!(test) {
        for field in Field::ALL {
            let mut stored = settings::load(field.key()).and_then(|text| field.parse(&text));
            if stored.is_none() && field == Field::BlockGap {
                stored = settings::load("gap").and_then(|text| margin_from_lines(&text));
            }
            if let Some(value) = stored {
                shape.0[field as usize] = value;
            }
        }
    }
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(shape);
    shape
}

/// Spacing presets: a name, and a value for each of [`DENSITY_FIELDS`].
pub const DENSITIES: [(&str, [u32; 5]); 3] = [
    ("compact", [4, 14, 4, 4, 0]),
    ("normal", [8, 24, 18, 9, 0]),
    ("roomy", [14, 36, 24, 16, 1]),
];
pub const DENSITY_FIELDS: [Field; 5] = [
    Field::Margin,
    Field::SidePadding,
    Field::BlockGap,
    Field::BlockPadding,
    Field::InputPadding,
];

/// The preset in use, unless a number was changed by hand.
pub fn density() -> Option<usize> {
    let shape = current();
    let now = DENSITY_FIELDS.map(|field| shape.get(field));
    DENSITIES.iter().position(|(_, values)| *values == now)
}

/// Use a new value, and remember it.
pub fn set(field: Field, value: u32) {
    let mut shape = current();
    let value = field.clamp(value);
    shape.0[field as usize] = value;
    *CURRENT.write().unwrap_or_else(|e| e.into_inner()) = Some(shape);
    if !cfg!(test) {
        if let Err(err) = settings::save(field.key(), &value.to_string()) {
            log::warn!("Could not save {}: {err}", field.key());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_clamped_and_old_names_read() {
        assert_eq!(Field::SidePadding.parse("large"), Some(44));
        assert_eq!(Field::BlockRadius.parse("999"), Some(32));
        assert_eq!(Field::BlockRadius.parse("round"), None);
        assert_eq!(Field::BlockGap.stepped(0, -1), 0);
        assert_eq!(Field::SidePadding.stepped(24, 1), 26);
        // One of the presets is what everything starts with.
        let normal = DENSITY_FIELDS.map(Field::default_value);
        assert_eq!(DENSITIES[1], ("normal", normal));
        for (_, values) in DENSITIES {
            for (field, value) in DENSITY_FIELDS.into_iter().zip(values) {
                assert_eq!(field.clamp(value), value);
            }
        }
        // The defaults keep the spacing of earlier versions.
        assert_eq!(Shape::default().gap_rows(18., 1.), 2);
        assert_eq!(margin_from_lines("1"), Some(24));
        assert_eq!(margin_from_lines("wide"), Some(48));
        assert_eq!(margin_from_lines("x"), None);
        assert_eq!(Field::BlockGap.show(20), "20 px");
    }

    #[test]
    fn the_block_margin_is_exact_to_the_pixel() {
        for cell in [14., 18., 23., 41.] {
            for scale in [1., 1.5, 2.] {
                for padding in [0, 9, 40] {
                    let mut last = 0;
                    for margin in 0..=60 {
                        let mut shape = Shape::default();
                        shape.0[Field::BlockGap as usize] = margin;
                        shape.0[Field::BlockPadding as usize] = padding;
                        let rows = shape.gap_rows(cell, scale);
                        assert!(rows >= last, "a wider margin never takes rows away");
                        last = rows;
                        if rows == MAX_GAP {
                            continue;
                        }
                        let cards = 2. * shape.padding_rows(cell, scale) * cell;
                        let left = f32::from(rows) * cell - cards;
                        assert!((left - margin as f32 * scale).abs() < 0.01, "{margin}: {left}");
                    }
                }
            }
        }
    }
}
