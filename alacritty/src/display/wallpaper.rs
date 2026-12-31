//! The background picture: a file or a built-in gradient.

use std::path::Path;

/// Largest side kept; bigger pictures are scaled down.
const MAX_SIDE: u32 = 2048;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Load `name`: `aurora`, `dusk`, or the path of a PNG or JPEG file.
pub fn load(name: &str) -> Result<Picture, String> {
    match name {
        "aurora" => Ok(gradient([0x07, 0x14, 0x2b], [0x0f, 0x76, 0x6e], [0x6d, 0x28, 0xd9])),
        "dusk" => Ok(gradient([0x1b, 0x10, 0x3a], [0x9d, 0x17, 0x4d], [0xea, 0x8a, 0x2f])),
        path => {
            let path = expand(path);
            let image = image::open(Path::new(&path)).map_err(|err| format!("{path}: {err}"))?;
            let image = if image.width().max(image.height()) > MAX_SIDE {
                image.thumbnail(MAX_SIDE, MAX_SIDE)
            } else {
                image
            };
            let rgba = image.to_rgba8();
            Ok(Picture { width: rgba.width(), height: rgba.height(), pixels: rgba.into_raw() })
        },
    }
}

/// A typed or dropped path: quotes, escaped spaces and `~` removed.
fn expand(path: &str) -> String {
    let path = path.trim().trim_matches(['\'', '"']).replace("\\ ", " ");
    match (path.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => path,
    }
}

/// The absolute form to save, so new windows find the same file.
pub fn resolve(name: &str, cwd: Option<&str>) -> String {
    if matches!(name, "aurora" | "dusk" | "none") {
        return name.into();
    }
    let path = expand(name);
    match cwd {
        Some(cwd) if !Path::new(&path).is_absolute() => {
            Path::new(cwd).join(path).to_string_lossy().into_owned()
        },
        _ => path,
    }
}

/// A dark base with two soft glows.
fn gradient(base: [u8; 3], left: [u8; 3], right: [u8; 3]) -> Picture {
    let (width, height) = (320, 200);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
            let glow = |cx: f32, cy: f32| {
                (1. - ((u - cx).powi(2) + (v - cy).powi(2)).sqrt() / 0.9).max(0.).powi(2)
            };
            let (a, b) = (glow(0.1, 1.), glow(0.95, 0.05));
            for i in 0..3 {
                let base = f32::from(base[i]);
                let value =
                    base + (f32::from(left[i]) - base) * a + (f32::from(right[i]) - base) * b;
                pixels.push(value.clamp(0., 255.) as u8);
            }
            pixels.push(0xff);
        }
    }
    Picture { width: width as u32, height: height as u32, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_and_paths() {
        let picture = load("aurora").unwrap();
        assert_eq!(picture.pixels.len(), (picture.width * picture.height * 4) as usize);
        assert!(load("/no/such/file.png").is_err());
        assert_eq!(resolve("a.png", Some("/tmp")), "/tmp/a.png");
        assert_eq!(resolve("'/x/a b.png'", Some("/tmp")), "/x/a b.png");
        assert_eq!(resolve("dusk", Some("/tmp")), "dusk");
    }
}
