//! Small icons drawn from rectangles, so they need no icon font.

use crate::display::color::Rgb;
use crate::renderer::rects::RenderRect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Folder,
    File,
    Command,
    Option,
    History,
    Branch,
    Script,
    Palette,
    Image,
    Tabs,
    Package,
    Terminal,
    Plus,
    Close,
    /// Panel with a side column: move tabs to the side.
    Sidebar,
    Gear,
    /// Fold the tabs away.
    Hide,
    /// Bring the tabs back.
    Show,
    Search,
    Copy,
    Trash,
    Keyboard,
    Code,
    Bookmark,
    Rerun,
    /// Three dots: more to choose from.
    More,
}

impl Icon {
    /// The icon of a palette action, or else of its kind.
    pub fn for_entry(label: &str, kind: &str) -> Self {
        match (kind, label) {
            ("action", "New tab" | "New window") => Self::Plus,
            ("action", "Close tab") => Self::Close,
            ("action", "Settings") => Self::Gear,
            ("action", "Keyboard shortcuts") => Self::Keyboard,
            ("action", "Search output") => Self::Search,
            ("action", "Clear history") => Self::Trash,
            ("action", "Rerun last command") => Self::History,
            (_, "Copy last command" | "Copy last output") => Self::Copy,
            _ => Self::for_kind(kind),
        }
    }

    /// The icon of a file, from its ending.
    pub fn for_file(name: &str) -> Self {
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending).to_ascii_lowercase();
        match ending.as_str() {
            "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "php" | "rb" | "go" | "c"
            | "h" | "cc" | "cpp" | "hpp" | "java" | "kt" | "swift" | "html" | "css" | "scss"
            | "vue" | "svelte" | "lua" | "json" | "xml" | "sql" => Self::Code,
            "sh" | "bash" | "zsh" | "fish" => Self::Terminal,
            "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ico" | "bmp" => Self::Image,
            "zip" | "tar" | "gz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "deb" | "rpm" | "jar" => {
                Self::Package
            },
            "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "env" | "lock" => Self::Gear,
            _ => Self::File,
        }
    }

    /// The icon of a completion or palette entry.
    pub fn for_kind(kind: &str) -> Self {
        match kind {
            "dir" | "recent" => Self::Folder,
            "pkg" => Self::Package,
            "file" => Self::File,
            "exec" => Self::Terminal,
            "option" => Self::Option,
            "hist" => Self::History,
            "branch" => Self::Branch,
            "script" => Self::Script,
            "theme" | "style" | "blocks" => Self::Palette,
            "image" => Self::Image,
            "tabs" => Self::Tabs,
            _ => Self::Command,
        }
    }
}

/// Draw `icon` in the square at `x`, `y` with side `side`.
///
/// `back` is the colour behind the icon, used to cut shapes out.
pub fn draw(
    rects: &mut Vec<RenderRect>,
    icon: Icon,
    (x, y, side): (f32, f32, f32),
    color: Rgb,
    back: Rgb,
) {
    // Shapes are laid out on a 16 by 16 grid, as outlines with round ends.
    let mut pen = Pen { rects, x, y, unit: side / 16., color, back };
    // Two tones: a soft fill inside, the outline in full colour.
    match icon {
        Icon::Folder => {
            let behind = pen.tone(0.55);
            pen.block(1.2, 2.2, 6.6, 5., 1.6, behind);
            pen.block(1.2, 4.2, 13.6, 9.8, 2.4, color);
        },
        Icon::File => {
            let soft = pen.tone(0.25);
            pen.frame_filled(2.5, 1., 11., 14., 2.8, soft);
            pen.line((5.5, 6.), (8.5, 6.));
            pen.line((5.5, 8.8), (10.5, 8.8));
            pen.line((5.5, 11.6), (10.5, 11.6));
        },
        Icon::Command => {
            pen.path(&[(3., 3.5), (8., 8.), (3., 12.5)]);
            pen.line((9., 12.5), (13.5, 12.5));
        },
        Icon::Terminal => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1., 1.8, 14., 12.4, 3.6, soft);
            pen.path(&[(4.3, 5.5), (6.8, 8.), (4.3, 10.5)]);
            pen.line((8.5, 10.5), (11.7, 10.5));
        },
        // A pair of switches.
        Icon::Option => {
            let soft = pen.tone(0.3);
            pen.frame_filled(1., 2., 14., 5.4, 2.7, soft);
            pen.dot(12.3, 4.7, 3., color);
            pen.frame_filled(1., 8.6, 14., 5.4, 2.7, soft);
            pen.dot(3.7, 11.3, 3., color);
        },
        Icon::History => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.3, 1.3, 13.4, 13.4, 6.7, soft);
            pen.path(&[(8., 4.5), (8., 8.), (10.8, 9.6)]);
        },
        Icon::Branch => {
            pen.line((4.5, 4.), (4.5, 12.));
            pen.path(&[(11.5, 5.), (11.5, 7.), (10., 8.5), (6., 8.5), (4.5, 10.)]);
            for (cx, cy) in [(4.5, 3.5), (4.5, 12.5), (11.5, 4.5)] {
                pen.dot(cx, cy, 4.4, color);
            }
        },
        Icon::Script => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.2, 1.2, 13.6, 13.6, 4., soft);
            pen.path(&[(6., 5.), (11., 8.), (6., 11.), (6., 5.)]);
            pen.line((7.5, 7.5), (7.5, 8.5));
        },
        Icon::Palette => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.3, 1.3, 13.4, 13.4, 6.7, soft);
            for (dx, dy) in [(5.3, 6.), (8.5, 4.8), (11.1, 7.), (6., 10.3)] {
                pen.dot(dx, dy, 2.4, color);
            }
        },
        Icon::Image => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.2, 2., 13.6, 12., 3., soft);
            pen.dot(5.5, 6., 2.8, color);
            pen.path(&[(3., 12.), (7., 8.8), (9., 10.3), (11., 8.2), (13.3, 10.8)]);
        },
        Icon::Tabs => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.2, 2.2, 13.6, 11.6, 3., soft);
            pen.block(3.2, 4.2, 4.2, 2.2, 1.1, color);
            pen.line((2., 8.), (14., 8.));
        },
        // A parcel with tape across the lid.
        Icon::Package => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.8, 2.2, 12.4, 12., 2.4, soft);
            pen.line((2.4, 6.4), (13.6, 6.4));
            pen.line((8., 2.8), (8., 9.4));
        },
        Icon::Plus => {
            pen.line((8., 3.), (8., 13.));
            pen.line((3., 8.), (13., 8.));
        },
        Icon::More => {
            let dot = pen.tone(1.);
            for y in [2.4, 6.9, 11.4] {
                pen.block(6.9, y, 2.2, 2.2, 1.1, dot);
            }
        },
        Icon::Close => {
            pen.line((3.5, 3.5), (12.5, 12.5));
            pen.line((12.5, 3.5), (3.5, 12.5));
        },
        Icon::Sidebar => {
            let (soft, filled) = (pen.tone(0.12), pen.tone(0.5));
            pen.frame_filled(1., 2., 14., 12., 3., soft);
            pen.block(2.6, 3.6, 3.4, 8.8, 1.4, filled);
        },
        // Settings are sliders.
        Icon::Gear => {
            for (cy, knob) in [(3.5, 10.5), (8., 5.), (12.5, 9.)] {
                pen.line((2., cy), (14., cy));
                pen.dot(knob, cy, 4.6, color);
                pen.dot(knob, cy, 1.8, back);
            }
        },
        Icon::Search => {
            let soft = pen.tone(0.25);
            pen.frame_filled(1.8, 1.8, 10.4, 10.4, 5.2, soft);
            pen.line((11., 11.), (14., 14.));
        },
        Icon::Copy => {
            let soft = pen.tone(0.3);
            pen.block(5.5, 1.5, 9., 9., 2.4, soft);
            pen.frame_filled(1.8, 5., 9.4, 9.4, 2.4, back);
        },
        Icon::Trash => {
            let soft = pen.tone(0.25);
            pen.frame_filled(3.5, 4., 9., 10.8, 2.4, soft);
            pen.line((2., 4.), (14., 4.));
            pen.path(&[(6., 3.5), (6., 1.8), (10., 1.8), (10., 3.5)]);
            pen.line((6.6, 7.), (6.6, 11.8));
            pen.line((9.4, 7.), (9.4, 11.8));
        },
        Icon::Keyboard => {
            let soft = pen.tone(0.25);
            pen.frame_filled(0.8, 3., 14.4, 10.2, 2.8, soft);
            for x in [4.3, 8., 11.7] {
                pen.dot(x, 6.4, 1.8, color);
            }
            pen.line((5., 10.), (11., 10.));
        },
        Icon::Code => {
            pen.path(&[(5., 4.), (1.5, 8.), (5., 12.)]);
            pen.path(&[(11., 4.), (14.5, 8.), (11., 12.)]);
            pen.line((9., 3.), (7., 13.));
        },
        Icon::Bookmark => {
            pen.path(&[(4., 2.), (12., 2.), (12., 14.), (8., 10.5), (4., 14.), (4., 2.)]);
        },
        // Most of a circle, with an arrow at its end.
        Icon::Rerun => {
            let points: Vec<(f32, f32)> = (0..=14)
                .map(|i| {
                    let turn = (-40. + 300. * i as f32 / 14.).to_radians();
                    (8. + 5.6 * turn.cos(), 8.4 + 5.6 * turn.sin())
                })
                .collect();
            pen.path(&points);
            pen.path(&[(12.9, 1.4), (12.6, 5.), (9., 4.8)]);
        },
        // A chevron pointing up folds away; pointing down brings back.
        Icon::Hide => pen.path(&[(3., 10.), (8., 5.), (13., 10.)]),
        Icon::Show => pen.path(&[(3., 6.), (8., 11.), (13., 6.)]),
    }
}

/// The NestTerm mark: a prompt and an egg resting in a nest.
pub fn logo(
    rects: &mut Vec<RenderRect>,
    (x, y, side): (f32, f32, f32),
    [prompt, egg, nest]: [Rgb; 3],
    back: Rgb,
) {
    let mut pen = Pen { rects, x, y, unit: side / 16., color: prompt, back };
    pen.path(&[(3.6, 2.6), (7., 5.6), (3.6, 8.6)]);
    pen.block(9.2, 3.6, 3.8, 4.8, 1.9, egg);
    pen.color = nest;
    // Two twigs, far enough apart to stay distinct when small.
    for (left, right, top, dip) in [(1.2, 14.8, 9.8, 2.2), (2.8, 13.2, 12.8, 3.)] {
        let points: Vec<(f32, f32)> = (0..=10)
            .map(|i| {
                let t = i as f32 / 10.;
                (left + (right - left) * t, top + 2. * t * (1. - t) * dip)
            })
            .collect();
        pen.path(&points);
    }
}

/// A ring of dots with a bright one going round; `turn` is from 0 to 1.
pub fn spinner(
    rects: &mut Vec<RenderRect>,
    (x, y, side): (f32, f32, f32),
    color: Rgb,
    back: Rgb,
    turn: f32,
) {
    const DOTS: usize = 8;
    let dot = side * 0.2;
    let ring = (side - dot) / 2.;
    for i in 0..DOTS {
        let at = i as f32 / DOTS as f32;
        // The dots behind the bright one fade out.
        let age = (turn - at).rem_euclid(1.);
        let angle = (at - 0.25) * std::f32::consts::TAU;
        let (cx, cy) = (x + side / 2. + ring * angle.cos(), y + side / 2. + ring * angle.sin());
        let shade = crate::display::design::mix(color, back, (age * 0.85).min(0.85));
        rects.push(RenderRect::rounded(cx - dot / 2., cy - dot / 2., dot, dot, shade, 1., dot / 2.));
    }
}

/// Draws on the icon grid.
struct Pen<'a> {
    rects: &'a mut Vec<RenderRect>,
    x: f32,
    y: f32,
    unit: f32,
    color: Rgb,
    back: Rgb,
}

impl Pen<'_> {
    /// Thickness of a stroke in pixels.
    fn weight(&self) -> f32 {
        (1.5 * self.unit).max(1.2)
    }

    /// The stroke colour mixed into what is behind the icon.
    fn tone(&self, amount: f32) -> Rgb {
        let blend = |from: u8, to: u8| {
            (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
        };
        Rgb::new(
            blend(self.back.r, self.color.r),
            blend(self.back.g, self.color.g),
            blend(self.back.b, self.color.b),
        )
    }

    /// A solid rounded rectangle, in grid units.
    fn block(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Rgb) {
        let u = self.unit;
        self.rect(self.x + x * u, self.y + y * u, w * u, h * u, color, radius * u);
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: Rgb, radius: f32) {
        self.rects.push(RenderRect::rounded(x, y, w, h, color, 1., radius));
    }

    /// A circle of diameter `size`, in grid units.
    fn dot(&mut self, cx: f32, cy: f32, size: f32, color: Rgb) {
        let d = (size * self.unit).max(1.2);
        let (x, y) = (self.x + cx * self.unit - d / 2., self.y + cy * self.unit - d / 2.);
        self.rect(x, y, d, d, color, d / 2.);
    }

    /// A straight stroke with round ends.
    fn line(&mut self, (x0, y0): (f32, f32), (x1, y1): (f32, f32)) {
        let weight = self.weight();
        let at = |gx: f32, gy: f32| (self.x + gx * self.unit, self.y + gy * self.unit);
        let ((ax, ay), (bx, by)) = (at(x0, y0), at(x1, y1));
        let half = weight / 2.;
        if x0 == x1 || y0 == y1 {
            // Level strokes are a single pill.
            let (x, y) = (ax.min(bx) - half, ay.min(by) - half);
            let (w, h) = ((bx - ax).abs() + weight, (by - ay).abs() + weight);
            self.rect(x, y, w, h, self.color, half);
            return;
        }
        // Slanted ones are overlapping circles, close enough to look solid.
        let steps = ((bx - ax).hypot(by - ay) / (weight / 4.)).ceil().max(1.);
        for i in 0..=steps as usize {
            let t = i as f32 / steps;
            let (x, y) = (ax + (bx - ax) * t - half, ay + (by - ay) * t - half);
            self.rect(x, y, weight, weight, self.color, half);
        }
    }

    fn path(&mut self, points: &[(f32, f32)]) {
        for pair in points.windows(2) {
            self.line(pair[0], pair[1]);
        }
    }

    /// The outline of a rounded rectangle.
    fn frame_filled(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, inside: Rgb) {
        let (u, weight) = (self.unit, self.weight());
        let (px, py, pw, ph) = (self.x + x * u, self.y + y * u, w * u, h * u);
        self.rect(px, py, pw, ph, self.color, radius * u);
        let inner = (radius * u - weight).max(0.);
        let (iw, ih) = (pw - 2. * weight, ph - 2. * weight);
        self.rect(px + weight, py + weight, iw, ih, inside, inner);
    }
}
