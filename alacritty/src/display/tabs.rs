//! Geometry of the tab bar, across the top or down the side.

use crate::display::SizeInfo;

/// What the input layer asks the window to do with its tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabRequest {
    New,
    /// Show or hide the list of shells.
    ShellMenu,
    /// A new tab running the shell at this place in the list.
    NewWith(usize),
    Close(usize),
    CloseActive,
    /// Close the window with every tab in it.
    CloseWindow,
    /// Answers to "a command is still running".
    ConfirmClose,
    KeepOpen,
    Shortcuts,
    InputPosition,
    NextTheme,
    Select(usize),
    Next,
    Previous,
    /// Open or close the settings panel.
    Settings,
    /// Hide or show the tabs.
    ToggleHidden,
    /// Move the tabs between the top and the side.
    ToggleSide,
    /// Divide the pane in use, to the right or down.
    Split(bool),
    /// Go to the pane on this side.
    Focus(crate::display::panes::Direction),
    /// Give the pane in use the whole tab, or its place back.
    Zoom,
    ClosePane,
    /// Move the tab on screen to this place.
    Move(usize),
}

/// Where the tabs are drawn.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TabLayout {
    #[default]
    Top,
    Side,
    Hidden,
}

impl TabLayout {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "top" => Some(Self::Top),
            "side" => Some(Self::Side),
            "hidden" => Some(Self::Hidden),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Side => "side",
            Self::Hidden => "hidden",
        }
    }
}

/// What a tab's shell is doing, shown by its icon.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TabState {
    #[default]
    Idle,
    Running,
    Succeeded,
    Failed,
}

/// Height of the top bar for a cell height.
/// What a tab says besides its folder.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TabNote {
    /// The command which is running.
    pub command: Option<String>,
    /// A command finished here while another tab was on screen.
    pub unseen: bool,
}

pub fn bar_height(cell_height: f32) -> f32 {
    (cell_height * 1.9).floor()
}

/// A rectangle in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Area {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// Where every tab and button sits. Drawing and clicks share it.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    /// The bar itself; `None` when hidden.
    pub bar: Option<Area>,
    pub tabs: Vec<Area>,
    /// Close marks; empty with a single tab.
    pub close: Vec<Area>,
    pub new_tab: Option<Area>,
    /// The chevron which lists the shells.
    pub shells: Option<Area>,
    pub switch_side: Option<Area>,
    pub settings: Option<Area>,
    /// Hides the bar, or shows it again.
    pub toggle: Area,
    /// The side bar's scroll track and thumb, when not every tab fits.
    pub scrollbar: Option<(Area, Area)>,
}

/// Height of one tab in the side bar, and of the room for them.
fn side_rows(size: &SizeInfo) -> (f32, f32) {
    let ch = size.cell_height();
    let view = size.height() - bar_height(ch) - (3. * ch).floor();
    ((3.4 * ch).floor().min(view).max(ch), view)
}

/// How many tabs the side bar shows at once.
pub fn side_capacity(size: &SizeInfo) -> usize {
    let (row, view) = side_rows(size);
    ((view / row) as usize).max(1)
}

/// Columns of the side bar until it is dragged.
pub const SIDE_COLUMNS: f32 = 22.;

/// Width of the side bar in pixels: at least room for its buttons, at most
/// half the window.
pub fn side_width(cell_width: f32, window_width: f32, columns: f32) -> f32 {
    (cell_width * columns).max(cell_width * 12.).min(window_width / 2.).floor()
}

impl Geometry {
    /// An unscrolled bar.
    #[cfg(test)]
    pub fn new(layout: TabLayout, count: usize, size: &SizeInfo) -> Self {
        Self::scrolled(layout, count, size, 0)
    }

    /// With the side bar scrolled so `first` is its top tab. Tabs out of view
    /// keep their place in the lists, with no size.
    pub fn scrolled(layout: TabLayout, count: usize, size: &SizeInfo, first: usize) -> Self {
        let count = count.max(1);
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let area = |x, y, width, height| Area { x, y, width, height };
        let button = 3. * cw;
        match layout {
            TabLayout::Top => {
                let height = bar_height(ch);
                let toggle = area(size.width() - button - cw, 0., button, height);
                let switch_side = area(toggle.x - button, 0., button, height);
                let settings = area(switch_side.x - button, 0., button, height);
                // Room for the four buttons.
                let room = (size.width() - 5. * button).max(cw);
                let width = (room / count as f32).min(28. * cw).floor();
                let tabs: Vec<_> =
                    (0..count).map(|i| area(i as f32 * width, 0., width, height)).collect();
                let close = tabs
                    .iter()
                    .filter(|_| count > 1 && width >= 8. * cw)
                    .map(|tab| area(tab.x + tab.width - button, 0., button, height))
                    .collect();
                Self {
                    bar: Some(area(0., 0., size.width(), height)),
                    new_tab: Some(area(count as f32 * width, 0., button, height)),
                    shells: Some(area(count as f32 * width + button, 0., 2. * cw, height)),
                    tabs,
                    close,
                    switch_side: Some(switch_side),
                    settings: Some(settings),
                    toggle,
                    scrollbar: None,
                }
            },
            TabLayout::Side => {
                let width = size.sidebar();
                let head = bar_height(ch);
                // "New tab" and the settings button sit at the bottom.
                let foot = (3. * ch).floor();
                let (row, view) = side_rows(size);
                let shown = side_capacity(size);
                let first = first.min(count.saturating_sub(shown));
                let tabs: Vec<_> = (0..count)
                    .map(|i| match i.checked_sub(first).filter(|&at| at < shown) {
                        Some(at) => area(0., head + at as f32 * row, width, row),
                        None => area(0., 0., 0., 0.),
                    })
                    .collect();
                let scrollbar = (count > shown).then(|| {
                    let thick = (0.3 * cw).max(3.).floor();
                    let track = area(width - thick - 1., head, thick, view);
                    let tall = (view * shown as f32 / count as f32).max(ch);
                    let at = first as f32 / (count - shown) as f32;
                    (track, area(track.x, head + at * (view - tall), thick, tall))
                });
                // The close mark sits beside the name, on the first line.
                let close = tabs
                    .iter()
                    .filter(|_| count > 1)
                    .map(|tab| match tab.height {
                        0. => area(0., 0., 0., 0.),
                        tall => area(width - button - cw, tab.y, button, tall / 2.),
                    })
                    .collect();
                let gap = (0.8 * cw).floor();
                let (y, tall) = (size.height() - foot + 0.4 * ch, (2.1 * ch).floor());
                let gear = (4. * cw).floor();
                let chevron = (2.5 * cw).floor();
                Self {
                    bar: Some(area(0., 0., width, size.height())),
                    new_tab: Some(area(gap, y, width - gear - chevron - 3. * gap, tall)),
                    shells: Some(area(width - gear - chevron - 2. * gap, y, chevron, tall)),
                    settings: Some(area(width - gear - gap, y, gear, tall)),
                    switch_side: Some(area(width - 2. * button, 0., button, head)),
                    toggle: area(width - button, 0., button, head),
                    tabs,
                    close,
                    scrollbar,
                }
            },
            TabLayout::Hidden => Self {
                bar: None,
                tabs: Vec::new(),
                close: Vec::new(),
                new_tab: None,
                shells: None,
                switch_side: None,
                settings: None,
                toggle: area(size.width() - button, 0., button, 1.6 * ch),
                scrollbar: None,
            },
        }
    }

    /// `None` when the click was elsewhere; `Some(None)` when it hit bare bar.
    pub fn hit(&self, x: f32, y: f32) -> Option<Option<TabRequest>> {
        if self.toggle.contains(x, y) {
            return Some(Some(TabRequest::ToggleHidden));
        }
        if !self.bar?.contains(x, y) {
            return None;
        }
        let request = if self.new_tab.is_some_and(|a| a.contains(x, y)) {
            Some(TabRequest::New)
        } else if self.shells.is_some_and(|a| a.contains(x, y)) {
            Some(TabRequest::ShellMenu)
        } else if self.settings.is_some_and(|a| a.contains(x, y)) {
            Some(TabRequest::Settings)
        } else if self.switch_side.is_some_and(|a| a.contains(x, y)) {
            Some(TabRequest::ToggleSide)
        } else if let Some(i) = self.close.iter().position(|a| a.contains(x, y)) {
            Some(TabRequest::Close(i))
        } else {
            self.tabs.iter().position(|a| a.contains(x, y)).map(TabRequest::Select)
        };
        Some(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> SizeInfo {
        SizeInfo::new(1000., 600., 10., 20., 0., 0., false)
    }

    #[test]
    fn top_bar_clicks() {
        let bar = Geometry::new(TabLayout::Top, 2, &size());
        assert_eq!(bar.hit(30., 10.), Some(Some(TabRequest::Select(0))));
        assert_eq!(bar.hit(300., 10.), Some(Some(TabRequest::Select(1))));
        assert_eq!(bar.hit(260., 10.), Some(Some(TabRequest::Close(0))));
        assert_eq!(bar.hit(570., 10.), Some(Some(TabRequest::New)));
        assert_eq!(bar.hit(600., 10.), Some(Some(TabRequest::ShellMenu)));
        assert_eq!(bar.hit(970., 10.), Some(Some(TabRequest::ToggleHidden)));
        assert_eq!(bar.hit(30., 300.), None);
    }

    #[test]
    fn side_width_stays_usable() {
        assert_eq!(side_width(10., 1000., 30.), 300.);
        assert_eq!(side_width(10., 1000., 2.), 120.);
        assert_eq!(side_width(10., 1000., 90.), 500.);
    }

    #[test]
    fn side_bar_scrolls_instead_of_squashing() {
        let mut size = size();
        size.reserve_left(200.);
        let shown = side_capacity(&size);
        let count = shown + 5;
        let side = Geometry::scrolled(TabLayout::Side, count, &size, 3);
        let top = bar_height(20.) + 2.;
        assert_eq!(side.hit(50., top), Some(Some(TabRequest::Select(3))));
        assert_eq!(side.tabs[0].height, 0.);
        assert!(side.tabs[3].height >= 60.);
        assert!(side.scrollbar.is_some());
        // Scrolling stops with the last tab at the bottom.
        let end = Geometry::scrolled(TabLayout::Side, count, &size, 999);
        assert_eq!(end.hit(50., top), Some(Some(TabRequest::Select(5))));
        assert!(end.tabs[count - 1].height > 0.);
    }

    #[test]
    fn side_and_hidden_clicks() {
        let mut size = size();
        size.reserve_left(side_width(10., 1000., SIDE_COLUMNS));
        let side = Geometry::new(TabLayout::Side, 2, &size);
        assert_eq!(side.hit(50., 50.), Some(Some(TabRequest::Select(0))));
        let second = side.tabs[1];
        assert_eq!(side.hit(50., second.y + 2.), Some(Some(TabRequest::Select(1))));
        let new_tab = side.new_tab.unwrap();
        assert_eq!(side.hit(new_tab.x + 2., new_tab.y + 2.), Some(Some(TabRequest::New)));
        assert_eq!(side.hit(500., 50.), None);
        // A single tab has nothing to close.
        assert!(Geometry::new(TabLayout::Side, 1, &size).close.is_empty());

        let hidden = Geometry::new(TabLayout::Hidden, 3, &size);
        assert_eq!(hidden.hit(990., 5.), Some(Some(TabRequest::ToggleHidden)));
        assert_eq!(hidden.hit(30., 10.), None);
    }
}
