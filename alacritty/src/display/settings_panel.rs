//! The settings panel: pages, controls, keys and geometry. The display applies
//! the changes and draws it.

use crate::display::SizeInfo;
use crate::display::shape::Field;
use crate::display::tabs::Area;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    #[default]
    Appearance,
    Input,
    Completion,
    Layout,
    Shortcuts,
}

impl Page {
    pub const ALL: [Self; 5] =
        [Self::Appearance, Self::Input, Self::Completion, Self::Layout, Self::Shortcuts];

    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Input => "Input",
            Self::Completion => "Completion",
            Self::Layout => "Layout",
            Self::Shortcuts => "Shortcuts",
        }
    }

    pub fn rows(self) -> &'static [Row] {
        match self {
            Self::Appearance => &[
                Row::FollowSystem,
                Row::MatchDock,
                Row::Theme,
                Row::ThemeActions,
                Row::ThemeName,
                Row::Colors,
                Row::ThemeImport,
                Row::Background,
                Row::Strength,
                Row::ImagePath,
            ],
            Self::Input => &[
                Row::InputPosition,
                Row::InputStyle,
                Row::Prompt,
                Row::Number(Field::InputPadding),
                Row::Number(Field::InputBottom),
                Row::Number(Field::InputRadius),
            ],
            Self::Completion => &[
                Row::AutoMenu,
                Row::Ghost,
                Row::ShellHistory,
                Row::HiddenFiles,
                Row::AskHelp,
                Row::Number(Field::MenuRows),
                Row::Number(Field::MenuRadius),
            ],
            Self::Layout => &[
                Row::Density,
                Row::Animations,
                Row::Tabs,
                Row::SidebarWidth,
                Row::Number(Field::TabRadius),
                Row::Notify,
                Row::Restore,
                Row::BlockStyle,
                Row::HideSecrets,
                Row::Number(Field::BlockGap),
                Row::Number(Field::BlockPadding),
                Row::Number(Field::BlockRadius),
                Row::Number(Field::Margin),
                Row::Number(Field::SidePadding),
                Row::Files,
            ],
            Self::Shortcuts => &[],
        }
    }

    /// What the page is about, under its title.
    pub fn about(self) -> &'static str {
        match self {
            Self::Appearance => "Themes, your own colours and the background",
            Self::Input => "Where you type, and how it looks",
            Self::Completion => "Suggestions while you type",
            Self::Layout => "Tabs, output blocks, spacing and motion",
            Self::Shortcuts => "Keys that work anywhere in NestTerm",
        }
    }

    /// Whether a sample shows what the page changes.
    fn previews(self) -> bool {
        matches!(self, Self::Input | Self::Layout)
    }

    fn step(self, step: isize) -> Self {
        let at = Self::ALL.iter().position(|&p| p == self).unwrap_or(0) as isize;
        Self::ALL[(at + step).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Theme,
    InputStyle,
    BlockStyle,
    ThemeActions,
    ThemeName,
    Colors,
    ThemeImport,
    Number(Field),
    Tabs,
    SidebarWidth,
    InputPosition,
    Prompt,
    Animations,
    AutoMenu,
    ShellHistory,
    AskHelp,
    Ghost,
    HiddenFiles,
    FollowSystem,
    MatchDock,
    Notify,
    HideSecrets,
    Restore,
    Files,
    Density,
    Background,
    Strength,
    ImagePath,
}

impl Row {
    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => "Theme",
            Self::InputStyle => "Input style",
            Self::BlockStyle => "Output blocks",
            Self::ThemeActions => "This theme",
            Self::ThemeName => "Name",
            Self::Colors => "Colours",
            Self::Ghost => "Grey suggestions",
            Self::HiddenFiles => "Hidden files",
            Self::FollowSystem => "Match the system",
            Self::MatchDock => "Match the dock",
            Self::Notify => "Tell me when done",
            Self::HideSecrets => "Hide secrets",
            Self::Restore => "After a restart",
            Self::Files => "Open",
            Self::Density => "Density",
            Self::ThemeImport => "Import file",
            Self::Number(field) => field.label(),
            Self::Tabs => "Tabs",
            Self::SidebarWidth => "Sidebar width",
            Self::InputPosition => "Command input",
            Self::Prompt => "Prompt (new tabs)",
            Self::Animations => "Animations",
            Self::AutoMenu => "Menu while typing",
            Self::ShellHistory => "Shell history",
            Self::AskHelp => "Ask with --help",
            Self::Background => "Background",
            Self::Strength => "Image strength",
            Self::ImagePath => "Image file",
        }
    }
}

impl Row {
    /// A line of help under the label.
    pub fn hint(self) -> &'static str {
        match self {
            Self::Theme => "",
            Self::InputStyle => "Look of the prompt",
            Self::BlockStyle => "How results are framed",
            Self::ThemeActions => "Copy it to make your own",
            Self::ThemeName => "Of your own theme",
            Self::Colors => "",
            Self::Ghost => "Right takes them",
            Self::HiddenFiles => "List names starting with a dot",
            Self::FollowSystem => "Light and dark keep their own theme",
            Self::MatchDock => "Glass in the wallpaper's colour, as hypr-dock",
            Self::Notify => "Long commands out of sight",
            Self::HideSecrets => "Likely ones only; copying works",
            Self::Restore => "What comes back",
            Self::Files => "In your text editor",
            Self::Density => "Sets all the spacing at once",
            Self::ThemeImport => "A Warp .yaml theme",
            Self::Number(field) => field.hint(),
            Self::Tabs => "Where the tab list is",
            Self::SidebarWidth => "For vertical tabs",
            Self::InputPosition => "Where you type",
            Self::Prompt => "Applies to new tabs",
            Self::Animations => "Speed of transitions",
            Self::AutoMenu => "Or only on Tab",
            Self::ShellHistory => "Suggest from zsh, bash, fish",
            Self::AskHelp => "Runs programs to list options",
            Self::Background => "Picture or gradient",
            Self::Strength => "How much shows through",
            Self::ImagePath => "PNG or JPEG",
        }
    }
}

impl Row {
    /// The heading it belongs under.
    pub fn section(self) -> &'static str {
        match self {
            Self::FollowSystem | Self::MatchDock | Self::Theme => "Theme",
            Self::ThemeActions | Self::ThemeName | Self::Colors | Self::ThemeImport => {
                "Your own themes"
            },
            Self::Background | Self::Strength | Self::ImagePath => "Background",
            Self::InputPosition | Self::InputStyle | Self::Prompt => "Command input",
            Self::Number(Field::InputPadding | Field::InputBottom | Field::InputRadius) => {
                "Its size"
            },
            Self::AutoMenu | Self::Ghost => "While typing",
            Self::ShellHistory | Self::HiddenFiles | Self::AskHelp => "What is suggested",
            Self::Number(Field::MenuRows | Field::MenuRadius) => "Menus",
            Self::Density | Self::Animations => "Everything",
            Self::Tabs | Self::SidebarWidth | Self::Notify | Self::Restore => "Tabs",
            Self::Number(Field::TabRadius) => "Tabs",
            Self::BlockStyle | Self::HideSecrets => "Output blocks",
            Self::Number(Field::BlockGap | Field::BlockPadding | Field::BlockRadius) => {
                "Output blocks"
            },
            Self::Number(Field::Margin | Field::SidePadding) => "Window",
            Self::Files => "Settings files",
        }
    }

    /// Whether a value can be typed into this row.
    fn takes_text(self) -> bool {
        matches!(
            self,
            Self::ImagePath | Self::ThemeName | Self::ThemeImport | Self::Colors | Self::Number(_)
        )
    }

    /// Whether typing starts from the value shown, not from nothing.
    fn keeps_text(self) -> bool {
        matches!(self, Self::ImagePath | Self::ThemeName)
    }

    /// Buttons or swatches which the arrows move between.
    fn choices_within(self) -> usize {
        match self {
            Self::ThemeActions | Self::Files => 2,
            Self::Colors => crate::display::theme::SLOTS.len(),
            _ => 0,
        }
    }
}

/// How a row is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Control {
    /// A card for every theme.
    /// `scroll` is the first line shown once the wheel has moved the list.
    Themes { names: Vec<String>, current: Option<usize>, scroll: Option<usize> },
    /// On or off.
    Switch(bool),
    /// Segments, one per value.
    Choices { options: Vec<String>, current: usize },
    /// `‹ value ›`.
    Stepper(String),
    /// The same after a track to drag along; `at` is in thousandths of it.
    Slider { value: String, at: u32 },
    /// A text field: its value, and what to show while it is empty.
    Field { value: String, placeholder: String },
    /// Buttons which do something rather than hold a value.
    Buttons(Vec<String>),
    /// A card per colour, as `#rrggbb`.
    Swatches(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Page(Page),
    Row(usize),
    Set(usize, usize),
    Step(usize, i32),
    Slide(usize),
    Edit(usize),
    Swatch(usize, usize),
    Search,
    Reset(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelKey {
    Up,
    Down,
    Left,
    Right,
    Tab,
    Enter,
    Escape,
    Backspace,
    Delete,
    /// Typed or pasted text.
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PanelInput {
    Key(PanelKey),
    Click(usize, usize),
}

/// What the display should do after an input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    Close,
    /// Step a setting forward (1) or back (-1).
    Change(Row, i32),
    /// Take the value at this place among a row's choices.
    Set(Row, usize),
    /// Take the value at this place of the track, in thousandths.
    Slide(Row, u32),
    /// Go back to what it was at first.
    Reset(Row),
    /// Use the typed text. The number is the colour it is for.
    Apply(Row, usize, String),
}

#[derive(Debug, Default)]
pub struct SettingsPanel {
    pub page: Page,
    pub selected: usize,
    /// Text while it is being typed.
    pub editing: Option<String>,
    pub message: Option<String>,
    /// First line of theme cards after scrolling; `None` follows the chosen one.
    pub theme_scroll: Option<usize>,
    /// The button or colour chosen within a row.
    pub item: usize,
    /// Delete was pressed once and waits to be pressed again.
    pub confirm_delete: bool,
    /// What is searched for, on every page.
    pub query: String,
    /// Typing goes to the search.
    pub searching: bool,
    /// First row shown.
    pub scroll: usize,
    /// The row whose track is being dragged along.
    pub sliding: Option<usize>,
    /// The wheel moved the page away from the chosen row.
    pub wheeled: bool,
}

impl SettingsPanel {
    pub fn on(page: Page) -> Self {
        Self { page, ..Default::default() }
    }

    pub fn row(&self) -> Option<Row> {
        self.rows().get(self.selected).copied()
    }

    /// The rows on show: those of the page, or those the search finds.
    pub fn rows(&self) -> Vec<Row> {
        let query = self.query.trim();
        if query.is_empty() {
            return self.page.rows().to_vec();
        }
        let mut found: Vec<(u8, Row)> = Page::ALL
            .iter()
            .flat_map(|page| page.rows().iter().map(move |&row| (page, row)))
            .filter_map(|(page, row)| {
                let score = |text: &str| crate::display::complete::fuzzy(text, query);
                let label = score(row.label());
                let rest = score(row.hint()).into_iter().chain(score(page.label()));
                let rest = rest.filter(|&s| s < crate::display::complete::LOOSE).map(|s| s + 4);
                Some((label.into_iter().chain(rest).min()?, row))
            })
            .collect();
        found.sort_by_key(|(score, _)| *score);
        found.into_iter().map(|(_, row)| row).collect()
    }

    fn search(&mut self, query: String) {
        self.searching = true;
        self.query = query;
        self.selected = 0;
        self.item = 0;
        self.scroll = 0;
        self.editing = None;
        self.confirm_delete = false;
    }

    fn show(&mut self, page: Page, selected: usize) {
        self.page = page;
        self.selected = selected;
        self.editing = None;
        self.item = 0;
        self.scroll = 0;
        self.query.clear();
        self.searching = false;
        self.confirm_delete = false;
    }

    /// Move through the rows, carrying on into the neighbouring page.
    fn walk(&mut self, step: isize) {
        let at = self.selected as isize + step;
        let count = self.rows().len();
        // The results of a search are a page of their own.
        if !self.query.is_empty() {
            self.selected = at.clamp(0, count.saturating_sub(1) as isize) as usize;
            self.item = 0;
        } else if at >= 0 && (at as usize) < count {
            self.selected = at as usize;
            self.editing = None;
            self.item = 0;
        } else {
            let page = self.page.step(step);
            let last = page.rows().len().saturating_sub(1);
            self.show(page, if step < 0 { last } else { 0 });
        }
    }

    fn typed(row: Row, text: &str) -> String {
        let number = matches!(row, Row::Number(_));
        text.chars().filter(|c| !c.is_control() && (!number || c.is_ascii_digit())).collect()
    }

    /// `initial` is the value of the chosen row, offered when editing starts.
    pub fn key(&mut self, key: PanelKey, initial: &str) -> Effect {
        self.message = None;
        let row = self.row();
        if let (Some(text), Some(row)) = (&mut self.editing, row) {
            match key {
                PanelKey::Text(typed) => text.push_str(&Self::typed(row, &typed)),
                PanelKey::Backspace => {
                    text.pop();
                },
                PanelKey::Escape => self.editing = None,
                PanelKey::Enter => {
                    let text = text.trim().to_string();
                    self.editing = None;
                    if !text.is_empty() {
                        return Effect::Apply(row, self.item, text);
                    }
                },
                // Moving away leaves the field.
                PanelKey::Up | PanelKey::Down | PanelKey::Tab => {
                    self.editing = None;
                    return self.key(key, initial);
                },
                PanelKey::Left | PanelKey::Right | PanelKey::Delete => (),
            }
            return Effect::None;
        }

        if self.searching {
            match key {
                PanelKey::Text(typed) => {
                    let typed: String = typed.chars().filter(|c| !c.is_control()).collect();
                    self.search(format!("{}{typed}", self.query));
                    return Effect::None;
                },
                PanelKey::Backspace => {
                    let mut query = std::mem::take(&mut self.query);
                    query.pop();
                    self.search(query);
                    return Effect::None;
                },
                PanelKey::Escape => {
                    self.show(self.page, 0);
                    return Effect::None;
                },
                _ => (),
            }
        }

        let text_row = row.filter(|row| row.takes_text());
        match key {
            PanelKey::Up => self.walk(-1),
            PanelKey::Down => self.walk(1),
            PanelKey::Tab => self.show(self.page.step(1), 0),
            PanelKey::Escape => return Effect::Close,
            PanelKey::Backspace | PanelKey::Delete => {
                return row.map_or(Effect::None, Effect::Reset);
            },
            PanelKey::Enter if text_row.is_some() => {
                let keep = text_row.is_some_and(Row::keeps_text);
                self.editing = Some(if keep { initial.into() } else { String::new() });
            },
            // Start typing straight away on rows which take text.
            PanelKey::Text(typed) => {
                if let Some(row) = text_row {
                    self.editing = Some(Self::typed(row, &typed)).filter(|t| !t.is_empty());
                }
                // Letters which mean nothing here look for a setting.
                let wanted = typed.trim_start_matches('/').trim_start();
                if self.editing.is_none() && (typed == "/" || !wanted.is_empty()) {
                    self.search(wanted.chars().filter(|c| !c.is_control()).collect());
                }
            },
            PanelKey::Left | PanelKey::Right | PanelKey::Enter => {
                let step: i32 = if key == PanelKey::Left { -1 } else { 1 };
                let Some(row) = row else { return Effect::None };
                let items = row.choices_within();
                if items > 0 {
                    if key == PanelKey::Enter {
                        return Effect::Set(row, self.item);
                    }
                    let at = self.item as i32 + step;
                    self.item = at.rem_euclid(items as i32) as usize;
                    self.confirm_delete = false;
                } else if !matches!(row, Row::ImagePath | Row::ThemeName | Row::ThemeImport) {
                    return Effect::Change(row, step);
                }
            },
        }
        Effect::None
    }

    pub fn click(&mut self, layout: &Layout, x: f32, y: f32) -> Effect {
        if layout.close.contains(x, y) {
            return Effect::Close;
        }
        // Controls lie on top of rows, so the last match wins.
        let Some(&(_, hit)) = layout.hits.iter().rev().find(|(area, _)| area.contains(x, y))
        else {
            return Effect::None;
        };
        self.message = None;
        self.sliding = None;
        let rows = self.rows();
        match hit {
            Hit::Search => self.search(self.query.clone()),
            Hit::Reset(i) => {
                self.select(i);
                self.editing = None;
                return Effect::Reset(rows[i]);
            },
            Hit::Page(page) => self.show(page, 0),
            Hit::Row(i) => self.select(i),
            Hit::Set(i, value) => {
                self.select(i);
                self.item = value;
                return Effect::Set(rows[i], value);
            },
            Hit::Step(i, step) => {
                self.select(i);
                self.editing = None;
                return Effect::Change(rows[i], step);
            },
            Hit::Slide(i) => {
                self.select(i);
                self.editing = None;
                self.sliding = Some(i);
                return self.slide(layout, x);
            },
            Hit::Edit(i) => {
                self.select(i);
                let initial = match &layout.rows[i].control {
                    Control::Field { value, .. } if rows[i].keeps_text() => value.clone(),
                    _ => String::new(),
                };
                self.editing.get_or_insert(initial);
            },
            Hit::Swatch(i, item) => {
                self.select(i);
                if self.item != item || self.editing.is_none() {
                    self.item = item;
                    self.editing = Some(String::new());
                }
            },
        }
        Effect::None
    }

    /// Follow the pointer along the track which was pressed.
    pub fn slide(&self, layout: &Layout, x: f32) -> Effect {
        let Some(row) = self.sliding.and_then(|i| layout.rows.get(i)) else { return Effect::None };
        let Some(track) = row.parts.first().filter(|track| track.width > 0.) else {
            return Effect::None;
        };
        let at = ((x - track.x) / track.width).clamp(0., 1.);
        Effect::Slide(row.row, (at * 1000.).round() as u32)
    }

    fn select(&mut self, row: usize) {
        if row != self.selected {
            self.editing = None;
            self.selected = row;
            self.item = 0;
            self.confirm_delete = false;
        }
    }
}

/// Where one row and its control sit.
#[derive(Debug, Clone, PartialEq)]
pub struct RowLayout {
    pub row: Row,
    pub area: Area,
    /// Where the label starts.
    pub label: (f32, f32),
    /// One area per segment or theme card; the whole control otherwise.
    pub parts: Vec<Area>,
    pub control: Control,
    /// Takes the row back to its first value; only when that is another.
    pub reset: Option<Area>,
    /// The heading above it, and where that starts.
    pub heading: Option<(&'static str, f32)>,
}

/// Where everything on the page sits. Drawing and clicks share it.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    /// The whole page, beside or below the tabs.
    pub panel: Area,
    pub close: Area,
    /// Width of the page list.
    pub nav_width: f32,
    pub nav: Vec<(Page, Area)>,
    /// Left edge and width of the settings column.
    pub column: (f32, f32),
    /// Height of one layout unit; a cell, or less in a short window.
    pub unit: f32,
    pub rows: Vec<RowLayout>,
    pub hits: Vec<(Area, Hit)>,
    pub search: Area,
    /// Where a sample of the look goes.
    pub preview: Option<Area>,
    /// First row shown, and the furthest it can go.
    pub first: usize,
    pub last_first: usize,
    /// Track and thumb, when there are more rows.
    pub scrollbar: Option<(Area, Area)>,
}

/// A setting as it is now.
pub struct Entry {
    pub row: Row,
    pub control: Control,
    /// It is not what it was at first.
    pub changed: bool,
    /// The first row of its section has the heading.
    pub heading: Option<&'static str>,
}

/// Lines of theme cards shown at once.
const THEME_LINES: usize = 4;

/// First visible line, and how many lines there are.
pub fn theme_window(
    count: usize,
    per_line: usize,
    current: Option<usize>,
    scroll: Option<usize>,
) -> (usize, usize) {
    let lines = count.div_ceil(per_line);
    let last = lines.saturating_sub(THEME_LINES);
    let chosen = current.map_or(0, |n| (n / per_line + 1).saturating_sub(THEME_LINES));
    (scroll.unwrap_or(chosen).min(last), lines)
}

/// Theme cards on one line of a settings column this wide.
pub fn themes_per_line(column: f32, cw: f32) -> usize {
    let inner = column - 3. * cw;
    if inner >= 84. * cw {
        4
    } else if inner >= 54. * cw {
        3
    } else {
        2
    }
}

/// Units a comfortable page has; shorter windows get smaller ones.
const HEIGHT: f32 = 31.0;
/// Units a section's heading takes.
const HEADING: f32 = 1.7;
/// Units the sample takes.
const PREVIEW: f32 = 8.4;

/// Units a row takes, with the space below it.
fn row_height(control: &Control, content: f32, cw: f32) -> f32 {
    let inside = match control {
        Control::Themes { names, .. } => {
            let lines = names.len().div_ceil(themes_per_line(content, cw)).min(THEME_LINES);
            2.4 + lines as f32 * 2.4
        },
        Control::Swatches(values) => 2.4 + values.len().div_ceil(4) as f32 * 2.4,
        _ => 2.9,
    };
    inside + 0.35
}

impl Layout {
    /// `follow` is the row which has to be in view, whatever `scroll` says.
    pub fn new(
        size: &SizeInfo,
        panel: Area,
        page: Page,
        entries: Vec<Entry>,
        scroll: usize,
        follow: Option<usize>,
    ) -> Self {
        let (cw, ch) = (size.cell_width(), size.cell_height());
        let unit = (panel.height / (HEIGHT + 1.)).min(ch).max(ch * 0.8);
        let area = |x: f32, y: f32, width: f32, height: f32| Area { x, y, width, height };
        let close = area(panel.x + panel.width - 6. * cw, panel.y + unit, 4. * cw, 2.2 * unit);
        let nav_width = (22. * cw).min(panel.width / 4.).floor();
        let nav: Vec<_> = Page::ALL
            .iter()
            .enumerate()
            .map(|(i, &page)| {
                let y = panel.y + (6.6 + 2.7 * i as f32) * unit;
                (page, area(panel.x + 1.5 * cw, y, nav_width - 3. * cw, 2.3 * unit))
            })
            .collect();
        let search = area(panel.x + 1.5 * cw, panel.y + 3.6 * unit, nav_width - 3. * cw, 2.1 * unit);
        let mut hits: Vec<_> = nav.iter().map(|&(page, a)| (a, Hit::Page(page))).collect();
        hits.push((search, Hit::Search));

        // A readable column, centred in what the page list leaves.
        let room = (panel.width - nav_width - 6. * cw).max(20. * cw);
        let content = room.min(96. * cw).floor();
        let left = (panel.x + nav_width + 3. * cw + (room - content) / 2.).floor();
        // Where controls end, inside a row's card.
        let right = left + content - 1.5 * cw;
        let mut y = panel.y + 4. * unit;
        let bottom = panel.y + panel.height - 2.2 * ch;
        let preview = (page.previews() && bottom - y > (PREVIEW + 9.) * unit).then(|| {
            let sample = area(left, y, content, (PREVIEW - 0.6) * unit);
            y += PREVIEW * unit;
            sample
        });

        // Whole rows scroll, so that nothing is cut at the edges.
        let heights: Vec<f32> = entries
            .iter()
            .map(|entry| {
                let heading = if entry.heading.is_some() { HEADING } else { 0. };
                (row_height(&entry.control, content, cw) + heading) * unit
            })
            .collect();
        let list = y;
        let fits = |first: usize, last: usize| {
            list + heights[first..=last].iter().sum::<f32>() - 0.35 * unit <= bottom
        };
        let count = entries.len();
        let last_first = (0..count).find(|&first| fits(first, count - 1));
        let last_first = last_first.unwrap_or(count.saturating_sub(1));
        let mut first = scroll.min(last_first);
        if let Some(wanted) = follow.filter(|&row| row < count) {
            first = first.min(wanted);
            while first < wanted && !fits(first, wanted) {
                first += 1;
            }
        }
        let scrollbar = (last_first > 0).then(|| {
            let track = area(left + content + 0.8 * cw, y, (0.4 * cw).max(3.).floor(), bottom - y);
            let total: f32 = heights.iter().sum();
            let tall = (track.height * track.height / total).max(2. * unit).min(track.height);
            let at = first as f32 / last_first as f32;
            (track, area(track.x, track.y + (track.height - tall) * at, track.width, tall))
        });

        let mut rows = Vec::new();
        for (i, Entry { row, control, changed, heading }) in entries.into_iter().enumerate() {
            if i < first || (i > first && !fits(first, i)) {
                // Out of view: it takes no room and no clicks.
                let nothing = area(0., 0., 0., 0.);
                let (label, parts) = ((0., 0.), Vec::new());
                rows.push(RowLayout {
                    row,
                    area: nothing,
                    label,
                    parts,
                    control,
                    reset: None,
                    heading: None,
                });
                continue;
            }
            let heading = heading.map(|text| {
                let at = y + 0.45 * unit;
                y += HEADING * unit;
                (text, at)
            });
            let (row_area, label, parts) = match &control {
                Control::Themes { names, current, scroll } => {
                    let inner = content - 3. * cw;
                    let per_line = themes_per_line(content, cw);
                    let (first, lines) =
                        theme_window(names.len(), per_line, *current, *scroll);
                    let gap = cw.floor();
                    let card_w = ((inner - gap * (per_line - 1) as f32) / per_line as f32).floor();
                    let top = y + 2.2 * unit;
                    let parts: Vec<_> = (0..names.len())
                        .map(|n| {
                            let x = left + 1.5 * cw + (n % per_line) as f32 * (card_w + gap);
                            // Cards outside the window have no size.
                            match (n / per_line).checked_sub(first) {
                                Some(line) if line < THEME_LINES => {
                                    let y = top + line as f32 * 2.4 * unit;
                                    area(x, y, card_w, 2. * unit)
                                },
                                _ => area(x, top, 0., 0.),
                            }
                        })
                        .collect();
                    let height = 2.2 * unit + lines.min(THEME_LINES) as f32 * 2.4 * unit + 0.2 * unit;
                    let label = (left + 1.5 * cw, y + 0.6 * unit);
                    (area(left, y, content, height), label, parts)
                },
                Control::Swatches(values) => {
                    let inner = content - 3. * cw;
                    let gap = cw.floor();
                    let card_w = ((inner - gap * 3.) / 4.).floor();
                    let top = y + 2.2 * unit;
                    let parts: Vec<_> = (0..values.len())
                        .map(|n| {
                            let x = left + 1.5 * cw + (n % 4) as f32 * (card_w + gap);
                            area(x, top + (n / 4) as f32 * 2.4 * unit, card_w, 2. * unit)
                        })
                        .collect();
                    let lines = values.len().div_ceil(4) as f32;
                    let height = 2.4 * unit + lines * 2.4 * unit;
                    let label = (left + 1.5 * cw, y + 0.6 * unit);
                    (area(left, y, content, height), label, parts)
                },
                _ => {
                    let row_area = area(left, y, content, 2.9 * unit);
                    let label = (left + 1.5 * cw, y + 0.15 * unit);
                    let room = (content - 20. * cw).max(10. * cw);
                    let h = (1.8 * unit).max(ch);
                    let top = y + (row_area.height - h) / 2.;
                    let parts = match &control {
                        Control::Choices { options, .. } | Control::Buttons(options) => {
                            let wide = |o: &String| (o.chars().count() + 2) as f32 * cw;
                            let wanted: f32 = options.iter().map(wide).sum();
                            // Narrow windows squeeze the segments evenly.
                            let squeeze = (room / wanted).min(1.);
                            let mut at = right - wanted * squeeze;
                            options
                                .iter()
                                .map(|o| {
                                    let w = wide(o) * squeeze;
                                    let part = area(at, top, w, h);
                                    at += w;
                                    part
                                })
                                .collect()
                        },
                        Control::Switch(_) => {
                            let w = (4.6 * cw).floor();
                            let h = (1.35 * unit).floor();
                            vec![area(right - w, y + (row_area.height - h) / 2., w, h)]
                        },
                        Control::Slider { .. } => {
                            let w = (16. * cw).min(room);
                            let stepper = area(right - w, top, w, h);
                            // Narrow windows have the arrows only.
                            let long = if content > 62. * cw { (22. * cw).floor() } else { 0. };
                            let track = area(stepper.x - long - 1.5 * cw, top, long, h);
                            let track = if long > 0. { track } else { area(stepper.x, top, 0., h) };
                            vec![track, stepper]
                        },
                        Control::Stepper(value) => {
                            let w = ((value.chars().count() + 8) as f32 * cw).min(room);
                            vec![area(right - w, top, w, h)]
                        },
                        _ => {
                            let w = room.min(46. * cw);
                            vec![area(right - w, top, w, h)]
                        },
                    };
                    (row_area, label, parts)
                },
            };
            hits.push((row_area, Hit::Row(i)));
            for (n, &part) in parts.iter().enumerate() {
                match &control {
                    Control::Themes { .. } | Control::Choices { .. } => {
                        hits.push((part, Hit::Set(i, n)))
                    },
                    Control::Slider { .. } if n == 0 => {
                        // Its ends are easier to reach with some room around them.
                        let wide = area(part.x - cw, part.y, part.width + 2. * cw, part.height);
                        if part.width > 0. {
                            hits.push((wide, Hit::Slide(i)));
                        }
                    },
                    Control::Stepper(_) | Control::Slider { .. } => {
                        let arrow = |x| area(x, part.y, 3. * cw, part.height);
                        // The middle of a number can be typed into.
                        if matches!(row, Row::Number(_)) {
                            hits.push((part, Hit::Edit(i)));
                            hits.push((arrow(part.x + part.width - 3. * cw), Hit::Step(i, 1)));
                        } else {
                            hits.push((part, Hit::Step(i, 1)));
                        }
                        hits.push((arrow(part.x), Hit::Step(i, -1)));
                    },
                    Control::Field { .. } => hits.push((part, Hit::Edit(i))),
                    Control::Switch(_) => hits.push((part, Hit::Step(i, 1))),
                    Control::Buttons(_) => hits.push((part, Hit::Set(i, n))),
                    Control::Swatches(_) => hits.push((part, Hit::Swatch(i, n))),
                }
            }
            let reset = parts.first().filter(|_| changed).map(|part| {
                let side = (1.8 * unit).max(ch);
                area(part.x - side - 0.8 * cw, y + (row_area.height - side) / 2., side, side)
            });
            hits.extend(reset.map(|area| (area, Hit::Reset(i))));
            y += row_area.height + 0.35 * unit;
            rows.push(RowLayout { row, area: row_area, label, parts, control, reset, heading });
        }
        Self {
            panel,
            close,
            nav_width,
            nav,
            column: (left, content),
            unit,
            rows,
            hits,
            search,
            preview,
            first,
            last_first,
            scrollbar,
        }
    }
}

/// Keys and what they do, for the shortcuts page and the welcome screen.
pub fn shortcuts() -> Vec<(String, &'static str)> {
    let mac = cfg!(target_os = "macos");
    let cmd = if mac { "Cmd" } else { "Ctrl+Shift" };
    let shift = if mac { "Cmd+Shift" } else { "Ctrl+Shift" };
    vec![
        (format!("{cmd}+,"), "Open or close the settings tab"),
        (format!("{cmd}+/"), "Show these shortcuts"),
        (if mac { "Cmd+B".into() } else { "Ctrl+Shift+E".into() }, "Show or hide tabs"),
        (format!("{shift}+B"), "Vertical or top tabs"),
        (format!("{cmd}+T / +W"), "New tab / close tab"),
        ("Ctrl+Tab".into(), "Next tab"),
        (if mac { "Cmd+1…9".into() } else { "Alt+1…9".into() }, "Jump to a tab"),
        (format!("{cmd}+P"), "Command palette"),
        (format!("{cmd}+D / +S"), "Split right / down"),
        (if mac { "Cmd+Alt" } else { "Ctrl+Alt" }.to_string() + "+arrows", "Go to another pane"),
        (format!("{cmd}+Enter"), "Zoom a pane, or back"),
        (format!("{cmd}+J"), "Input in center or bottom"),
        (format!("{cmd}+Y"), "Next theme"),
        (format!("{cmd}+I"), "Command input on or off"),
        ("Tab / Right".into(), "Take the entry / the grey text"),
        ("Ctrl+H / Ctrl+J".into(), "Up / down in the menu"),
        ("Up".into(), "Earlier commands which start the same"),
        ("Shift+Enter".into(), "New line"),
        ("Wheel / Shift+Wheel".into(), "Scroll the input up / sideways"),
        ("Ctrl+R".into(), "Search earlier commands"),
        ("Ctrl+Shift+↑ / ↓".into(), "Select a block; Enter lists its actions"),
        ("Right click".into(), "What a block can do"),
        (format!("{cmd}+F"), "Find in the output"),
        ("Double click a tab".into(), "Rename it"),
        ("Ctrl+A".into(), "Select what you typed"),
        ("Ctrl+Right".into(), "Take one suggested word"),
        ("Ctrl+Z / Ctrl+Y".into(), "Undo / redo typing"),
        ("Ctrl+Backspace".into(), "Delete part of a word"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size() -> SizeInfo {
        SizeInfo::new(1100., 720., 10., 18., 0., 0., false)
    }

    fn page_area() -> Area {
        Area { x: 0., y: 30., width: 1100., height: 690. }
    }

    fn entry(row: Row, control: Control) -> Entry {
        Entry { row, control, changed: false, heading: None }
    }

    #[test]
    fn keys_walk_rows_and_pages() {
        let mut panel = SettingsPanel::default();
        assert_eq!(panel.key(PanelKey::Right, ""), Effect::Change(Row::FollowSystem, 1));
        panel.key(PanelKey::Up, "");
        assert_eq!(panel.page, Page::Shortcuts);
        assert_eq!(panel.key(PanelKey::Right, ""), Effect::None);
        panel = SettingsPanel { selected: 9, ..Default::default() };
        assert_eq!(panel.row(), Some(Row::ImagePath));
        assert_eq!(panel.key(PanelKey::Enter, "/a.png"), Effect::None);
        panel.key(PanelKey::Backspace, "");
        panel.key(PanelKey::Text("p\n".into()), "");
        let applied = Effect::Apply(Row::ImagePath, 0, "/a.pnp".into());
        assert_eq!(panel.key(PanelKey::Enter, ""), applied);
        for _ in Page::ALL {
            panel.key(PanelKey::Tab, "");
        }
        assert_eq!(panel.page, Page::Appearance);
        assert_eq!(panel.key(PanelKey::Escape, ""), Effect::Close);
    }

    #[test]
    fn every_row_is_on_one_page() {
        let all: Vec<Row> = Page::ALL.iter().flat_map(|page| page.rows()).copied().collect();
        for (i, row) in all.iter().enumerate() {
            assert!(!all[..i].contains(row), "{row:?}");
        }
        for field in Field::ALL {
            assert!(all.contains(&Row::Number(field)), "{field:?}");
        }
    }

    #[test]
    fn settings_are_found_by_typing() {
        let mut panel = SettingsPanel::default();
        for c in ["c", "o", "r", "n"] {
            panel.key(PanelKey::Text(c.into()), "");
        }
        assert_eq!(panel.query, "corn");
        let rows = panel.rows();
        assert!(rows.len() >= 4 && rows.contains(&Row::Number(Field::BlockRadius)), "{rows:?}");
        let first = rows[0];
        assert_eq!(panel.key(PanelKey::Right, ""), Effect::Change(first, 1));
        assert_eq!(panel.key(PanelKey::Backspace, ""), Effect::None);
        assert_eq!(panel.query, "cor");
        // Escape leaves the search first and the page after that.
        assert_eq!(panel.key(PanelKey::Escape, ""), Effect::None);
        assert_eq!((panel.rows()[0], panel.searching), (Row::FollowSystem, false));
        assert_eq!(panel.key(PanelKey::Delete, ""), Effect::Reset(Row::FollowSystem));
        panel.key(PanelKey::Text("zzzz".into()), "");
        assert!(panel.rows().is_empty());
        assert_eq!(panel.key(PanelKey::Right, ""), Effect::None);
        assert_eq!(panel.key(PanelKey::Down, ""), Effect::None);
    }

    #[test]
    fn long_pages_scroll_by_whole_rows() {
        let page = Page::Layout;
        let layout = |scroll, follow| {
            let rows = page.rows().iter().map(|&row| entry(row, Control::Switch(true))).collect();
            let area = Area { x: 0., y: 30., width: 1100., height: 430. };
            Layout::new(&size(), area, page, rows, scroll, follow)
        };
        let top = layout(0, None);
        assert!(top.last_first > 0 && top.scrollbar.is_some());
        let last = page.rows().len() - 1;
        assert_eq!(top.rows[last].area.height, 0.);
        for follow in 0..=last {
            let shown = layout(0, Some(follow));
            let area = shown.rows[follow].area;
            assert!(area.height > 0. && area.y + area.height <= 460.);
        }
        assert_eq!(layout(99, None).first, top.last_first);
        assert_eq!(layout(99, Some(0)).first, 0);
    }

    #[test]
    fn tracks_are_dragged() {
        let row = Row::Number(Field::BlockGap);
        let mut first = entry(row, Control::Slider { value: "18 px".into(), at: 125 });
        first.heading = Some("Output blocks");
        let layout = Layout::new(&size(), page_area(), Page::Completion, vec![first], 0, None);
        let shown = &layout.rows[0];
        assert!(shown.heading.unwrap().1 < shown.area.y);
        let track = shown.parts[0];
        let mut panel = SettingsPanel::default();
        panel.search("block margin".into());
        assert_eq!(panel.row(), Some(row));
        let middle = track.x + track.width / 2.;
        assert_eq!(panel.click(&layout, middle, track.y + 3.), Effect::Slide(row, 500));
        // The pointer may leave the track while it is held.
        assert_eq!(panel.slide(&layout, 5000.), Effect::Slide(row, 1000));
        panel.sliding = None;
        assert_eq!(panel.slide(&layout, middle), Effect::None);
        for value in [0, 18, 77, 144] {
            assert_eq!(Field::BlockGap.at_place(Field::BlockGap.place(value)), value);
        }
    }

    #[test]
    fn numbers_and_colours_are_typed() {
        let mut panel = SettingsPanel::on(Page::Input);
        panel.selected = 5;
        panel.key(PanelKey::Text("2x0".into()), "");
        let row = Row::Number(Field::InputRadius);
        assert_eq!(panel.key(PanelKey::Enter, ""), Effect::Apply(row, 0, "20".into()));
        assert_eq!(panel.key(PanelKey::Right, ""), Effect::Change(row, 1));

        let mut panel = SettingsPanel::on(Page::Appearance);
        panel.selected = 5;
        panel.key(PanelKey::Right, "");
        panel.key(PanelKey::Text("#fff000".into()), "");
        let typed = Effect::Apply(Row::Colors, 1, "#fff000".into());
        assert_eq!(panel.key(PanelKey::Enter, ""), typed);
    }

    #[test]
    fn clicks_pick_pages_and_values() {
        let options = vec!["Top".to_string(), "Side".into()];
        let mut width = entry(Row::Animations, Control::Stepper("22 columns".into()));
        width.changed = true;
        let entries = vec![entry(Row::Density, Control::Choices { options, current: 0 }), width];
        let layout = Layout::new(&size(), page_area(), Page::Layout, entries, 0, None);
        assert!(layout.preview.is_some());
        let mut panel = SettingsPanel::on(Page::Layout);
        let middle = |a: Area| (a.x + a.width / 2., a.y + a.height / 2.);
        let (x, y) = middle(layout.rows[0].parts[1]);
        assert_eq!(panel.click(&layout, x, y), Effect::Set(Row::Density, 1));
        let stepper = layout.rows[1].parts[0];
        let back = panel.click(&layout, stepper.x + 2., stepper.y + 2.);
        assert_eq!(back, Effect::Change(Row::Animations, -1));
        assert!(layout.rows[0].reset.is_none());
        let (x, y) = middle(layout.rows[1].reset.unwrap());
        assert_eq!(panel.click(&layout, x, y), Effect::Reset(Row::Animations));
        let (x, y) = middle(layout.search);
        panel.click(&layout, x, y);
        assert!(panel.searching);
        let (x, y) = middle(layout.nav[0].1);
        assert_eq!(panel.click(&layout, x, y), Effect::None);
        assert_eq!((panel.page, panel.searching), (Page::Appearance, false));
        let close = layout.close;
        assert_eq!(panel.click(&layout, close.x + 2., close.y + 2.), Effect::Close);
    }
}
