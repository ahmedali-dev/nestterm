//! The list of installed shells behind the chevron next to "New tab".

use std::path::Path;

use crate::display::tabs::Area;
use crate::display::SizeInfo;

/// One program per shell name, keeping the user's own first.
pub fn parse(listed: &str, own: Option<&str>, exists: impl Fn(&str) -> bool) -> Vec<String> {
    // Only shells the integration knows, so every tab gets blocks and completion.
    const KNOWN: [&str; 3] = ["zsh", "bash", "fish"];
    let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
    let mut shells: Vec<String> = Vec::new();
    for path in own.into_iter().chain(listed.lines().map(str::trim)) {
        if path.starts_with('/')
            && (KNOWN.contains(&name(path).as_str()) || Some(path) == own)
            && exists(path)
            && !shells.iter().any(|other| name(other) == name(path))
        {
            shells.push(path.to_owned());
        }
    }
    shells
}

pub fn installed() -> Vec<String> {
    let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let own = std::env::var("SHELL").ok();
    let path = std::env::var("PATH").unwrap_or_default();
    let listed = format!("{listed}\n{}", found_in(&path));
    parse(&listed, own.as_deref(), |path| Path::new(path).is_file())
}

/// Places a shell may sit without being in `/etc/shells`, as Homebrew's fish
/// does. An app opened from the Dock has a short `PATH`, so name those too.
fn found_in(path: &str) -> String {
    const USUAL: [&str; 4] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];
    let dirs = path.split(':').filter(|dir| !dir.is_empty()).chain(USUAL);
    dirs.flat_map(|dir| ["zsh", "bash", "fish"].map(|name| format!("{dir}/{name}\n"))).collect()
}

/// The open menu.
#[derive(Debug, Clone)]
pub struct ShellMenu {
    pub shells: Vec<String>,
    pub selected: usize,
}

impl ShellMenu {
    /// The menu card under `anchor`, and its rows.
    pub fn areas(&self, anchor: Area, size: &SizeInfo) -> (Area, Vec<Area>) {
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let width = (26. * cw).min(size.width());
        let row = (1.7 * ch).floor();
        let pad = (0.4 * ch).floor();
        let height = row * self.shells.len() as f32 + 2. * pad;
        let x = anchor.x.min(size.width() - width - cw).max(0.);
        // The side bar's button sits at the bottom, so open upwards there.
        let below = anchor.y + anchor.height;
        let y = if below + height > size.height() { anchor.y - height } else { below };
        let card = Area { x, y: y.max(0.), width, height };
        let rows = (0..self.shells.len())
            .map(|i| Area { x: x + pad, y: card.y + pad + i as f32 * row, width: width - 2. * pad, height: row })
            .collect();
        (card, rows)
    }

    pub fn step(&mut self, down: bool) {
        let count = self.shells.len().max(1);
        self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_homebrew_fish_missing_from_the_list() {
        let listed = format!("/bin/zsh\n{}", found_in(""));
        let shells = parse(&listed, None, |path| {
            path == "/bin/zsh" || path == "/opt/homebrew/bin/fish"
        });
        assert_eq!(shells, ["/bin/zsh", "/opt/homebrew/bin/fish"]);
    }

    #[test]
    fn lists_each_shell_once_with_your_own_first() {
        let listed = "# comment\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/bin/rbash\n/bin/zsh\n/bin/fish\n";
        let shells = parse(listed, Some("/usr/bin/zsh"), |path| path != "/bin/fish");
        assert_eq!(shells, ["/usr/bin/zsh", "/bin/bash"]);
    }
}
