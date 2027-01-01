//! The size of the window, its cells and the space around them.

use super::*;

/// Terminal size info.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub struct SizeInfo<T = f32> {
    /// Terminal window width.
    pub(super) width: T,

    /// Terminal window height.
    pub(super) height: T,

    /// Width of individual cell.
    pub(super) cell_width: T,

    /// Height of individual cell.
    pub(super) cell_height: T,

    /// Offset of the first grid column: the padding plus any tab sidebar.
    pub(super) padding_x: T,

    /// Padding right of the grid.
    pub(super) padding_right: T,

    /// Left edge of what belongs to this grid: the width of the tab sidebar, or
    /// where a pane starts.
    pub(super) sidebar: T,

    /// Upper edge of the same: the height of the tab bar, or where a pane starts.
    pub(super) top: T,

    /// What the window has below `height`, which is the lower edge of a pane.
    pub(super) below: T,

    /// Vertical window padding.
    pub(super) padding_bottom: T,

    /// Number of lines in the viewport.
    /// Height above the grid: the padding plus the tab bar.
    pub(super) padding_top: T,

    pub(super) screen_lines: usize,

    /// Number of columns in the viewport.
    pub(super) columns: usize,
}

/// The narrowest grid. Below this, line editors break: bash, for one, divides by
/// zero at two columns, and its end closes the window.
pub(super) const LEAST_COLUMNS: usize = if MIN_COLUMNS > 10 { MIN_COLUMNS } else { 10 };

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct DisplayUpdate {
    pub dirty: bool,

    pub(super) dimensions: Option<PhysicalSize<u32>>,
    pub(super) cursor_dirty: bool,
    pub(super) font: Option<Font>,
}

impl DisplayUpdate {
    pub fn dimensions(&self) -> Option<PhysicalSize<u32>> {
        self.dimensions
    }

    pub fn font(&self) -> Option<&Font> {
        self.font.as_ref()
    }

    pub fn cursor_dirty(&self) -> bool {
        self.cursor_dirty
    }

    pub fn set_dimensions(&mut self, dimensions: PhysicalSize<u32>) {
        self.dimensions = Some(dimensions);
        self.dirty = true;
    }

    pub fn set_font(&mut self, font: Font) {
        self.font = Some(font);
        self.dirty = true;
    }

    pub fn set_cursor_dirty(&mut self) {
        self.cursor_dirty = true;
        self.dirty = true;
    }
}

/// Calculate the cell dimensions based on font metrics.
///
/// This will return a tuple of the cell width and height.
#[inline]
pub(super) fn compute_cell_size(config: &UiConfig, metrics: &crossfont::Metrics) -> (f32, f32) {
    let offset_x = f64::from(config.font.offset.x);
    let offset_y = f64::from(config.font.offset.y);
    (
        (metrics.average_advance + offset_x).floor().max(1.) as f32,
        (metrics.line_height + offset_y).floor().max(1.) as f32,
    )
}

/// Calculate the size of the window given padding, terminal dimensions and cell size.
pub(super) fn window_size(
    config: &UiConfig,
    dimensions: Dimensions,
    cell_width: f32,
    cell_height: f32,
    scale_factor: f32,
) -> PhysicalSize<u32> {
    let padding = grid_padding(config, scale_factor);

    let grid_width = cell_width * dimensions.columns.max(MIN_COLUMNS) as f32;
    let grid_height = cell_height * dimensions.lines.max(MIN_SCREEN_LINES) as f32;

    let width = (padding.0).mul_add(2., grid_width).floor();
    let height = (padding.1).mul_add(2., grid_height).floor();

    PhysicalSize::new(width as u32, height as u32)
}

impl From<SizeInfo<f32>> for SizeInfo<u32> {
    fn from(size_info: SizeInfo<f32>) -> Self {
        Self {
            width: size_info.width as u32,
            height: size_info.height as u32,
            cell_width: size_info.cell_width as u32,
            cell_height: size_info.cell_height as u32,
            padding_x: size_info.padding_x as u32,
            padding_right: size_info.padding_right as u32,
            sidebar: size_info.sidebar as u32,
            top: size_info.top as u32,
            below: size_info.below as u32,
            padding_bottom: size_info.padding_bottom as u32,
            padding_top: size_info.padding_top as u32,
            screen_lines: size_info.screen_lines,
            columns: size_info.columns,
        }
    }
}

impl From<SizeInfo<f32>> for WindowSize {
    fn from(size_info: SizeInfo<f32>) -> Self {
        Self {
            num_cols: size_info.columns() as u16,
            num_lines: size_info.screen_lines() as u16,
            cell_width: size_info.cell_width() as u16,
            cell_height: size_info.cell_height() as u16,
        }
    }
}

impl<T: Clone + Copy> SizeInfo<T> {
    #[inline]
    pub fn width(&self) -> T {
        self.width
    }

    #[inline]
    pub fn height(&self) -> T {
        self.height
    }

    #[inline]
    pub fn cell_width(&self) -> T {
        self.cell_width
    }

    #[inline]
    pub fn cell_height(&self) -> T {
        self.cell_height
    }

    #[inline]
    pub fn padding_x(&self) -> T {
        self.padding_x
    }

    #[inline]
    pub fn padding_right(&self) -> T {
        self.padding_right
    }

    #[inline]
    pub fn sidebar(&self) -> T {
        self.sidebar
    }

    #[inline]
    pub fn top(&self) -> T {
        self.top
    }

    #[inline]
    pub fn below(&self) -> T {
        self.below
    }

    /// Offset of the first grid row from the top of the window.
    #[inline]
    pub fn padding_y(&self) -> T {
        self.padding_top
    }

    #[inline]
    pub fn padding_bottom(&self) -> T {
        self.padding_bottom
    }
}

impl SizeInfo<f32> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        width: f32,
        height: f32,
        cell_width: f32,
        cell_height: f32,
        mut padding_x: f32,
        mut padding_y: f32,
        dynamic_padding: bool,
    ) -> SizeInfo {
        if dynamic_padding {
            padding_x = Self::dynamic_padding(padding_x.floor(), width, cell_width);
            padding_y = Self::dynamic_padding(padding_y.floor(), height, cell_height);
        }

        let lines = (height - 2. * padding_y) / cell_height;
        let screen_lines = cmp::max(lines as usize, MIN_SCREEN_LINES);

        let columns = (width - 2. * padding_x) / cell_width;
        let columns = cmp::max(columns as usize, MIN_COLUMNS);

        SizeInfo {
            width,
            height,
            cell_width,
            cell_height,
            padding_x: padding_x.floor(),
            padding_right: padding_x.floor(),
            sidebar: 0.,
            top: 0.,
            below: 0.,
            padding_bottom: padding_y.floor(),
            padding_top: padding_y.floor(),
            screen_lines,
            columns,
        }
    }

    /// The same for a real window, whose shell needs some room at any size.
    #[allow(clippy::too_many_arguments)]
    pub fn for_window(
        width: f32,
        height: f32,
        cell_width: f32,
        cell_height: f32,
        mut padding_x: f32,
        mut padding_y: f32,
        dynamic_padding: bool,
    ) -> SizeInfo {
        // Wide margins give way to the text in a small window.
        padding_x = padding_x.min(((width - 20. * cell_width) / 2.).max(0.));
        padding_y = padding_y.min(((height - 6. * cell_height) / 2.).max(0.));
        let mut size =
            Self::new(width, height, cell_width, cell_height, padding_x, padding_y, dynamic_padding);
        size.columns = cmp::max(size.columns, LEAST_COLUMNS);
        size
    }

    /// Keep room for the tab bar above the grid.
    pub fn reserve_top(&mut self, height: f32) {
        self.top = height;
        self.padding_top = self.padding_bottom + height;
        let lines = (self.height - self.padding_top - self.padding_bottom) / self.cell_height;
        self.screen_lines = cmp::max(lines as usize, MIN_SCREEN_LINES);
    }

    /// Put a grid made for a pane's size at the pane's place in the window.
    pub fn placed(mut self, x: f32, y: f32, below: f32) -> Self {
        self.width += x;
        self.padding_x += x;
        self.sidebar = x;
        self.height += y;
        self.padding_top += y;
        self.top = y;
        self.below = below;
        self
    }

    /// The area of a centred command input: `columns` narrower on both sides
    /// and lifted by `lines`.
    pub fn inset(mut self, columns: usize, lines: usize) -> Self {
        let dx = columns as f32 * self.cell_width;
        let dy = lines as f32 * self.cell_height;
        self.sidebar += dx;
        self.padding_x += dx;
        self.padding_right += dx;
        self.columns = self.columns.saturating_sub(2 * columns);
        self.padding_top -= dy;
        self.padding_bottom += dy;
        self
    }

    /// Keep room for a tab sidebar left of the grid.
    pub fn reserve_left(&mut self, width: f32) {
        self.sidebar = width;
        self.padding_x = self.padding_right + width;
        let columns = (self.width - self.padding_x - self.padding_right) / self.cell_width;
        self.columns = cmp::max(columns as usize, LEAST_COLUMNS);
    }

    #[inline]
    pub fn reserve_lines(&mut self, count: usize) {
        self.screen_lines = cmp::max(self.screen_lines.saturating_sub(count), MIN_SCREEN_LINES);
    }

    /// Keep `margin` free at the bottom, under the command input. What it leaves
    /// of a row goes to the top, so that the input moves by exactly the margin and
    /// keeps its height. Returns the margin that fits the window.
    pub fn reserve_bottom(&mut self, margin: f32) -> f32 {
        let most = (self.height - self.top) / 3.;
        let margin = margin.min(most).max(0.).floor();
        let rows = (margin / self.cell_height).ceil();
        if margin == 0. || self.total_rows() < rows as usize + 8 {
            return 0.;
        }
        self.padding_bottom += margin;
        self.padding_top += rows * self.cell_height - margin;
        self.reserve_lines(rows as usize);
        margin
    }

    /// Rows between the paddings, those of the input included.
    pub fn total_rows(&self) -> usize {
        ((self.height - self.padding_top - self.padding_bottom) / self.cell_height).max(0.) as usize
    }

    /// Check if coordinates are inside the terminal grid.
    ///
    /// The padding, message bar or search are not counted as part of the grid.
    #[inline]
    pub fn contains_point(&self, x: usize, y: usize) -> bool {
        x <= (self.padding_x + self.columns as f32 * self.cell_width) as usize
            && x > self.padding_x as usize
            && y <= (self.padding_top + self.screen_lines as f32 * self.cell_height) as usize
            && y > self.padding_top as usize
    }

    /// Calculate padding to spread it evenly around the terminal content.
    #[inline]
    fn dynamic_padding(padding: f32, dimension: f32, cell_dimension: f32) -> f32 {
        padding + ((dimension - 2. * padding) % cell_dimension) / 2.
    }
}

impl TermDimensions for SizeInfo {
    #[inline]
    fn columns(&self) -> usize {
        self.columns
    }

    #[inline]
    fn screen_lines(&self) -> usize {
        self.screen_lines
    }

    #[inline]
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_margin_under_the_input_is_exact() {
        let plain = SizeInfo::for_window(1100., 700., 9., 22., 18., 24., false);
        for margin in 0..=200 {
            let mut size = plain;
            assert_eq!(size.reserve_bottom(margin as f32), margin as f32);
            assert_eq!(size.padding_bottom, plain.padding_bottom + margin as f32);
            // Whole rows go, so that the input keeps its height.
            let (before, after) = (plain.total_rows(), size.total_rows());
            let taken = size.padding_bottom + size.padding_top - 2. * plain.padding_bottom;
            assert_eq!(taken, (before - after) as f32 * 22.);
            assert_eq!(size.screen_lines, after);
        }
        // A small window keeps its rows.
        let mut small = SizeInfo::for_window(300., 200., 9., 22., 18., 24., false);
        assert_eq!(small.reserve_bottom(60.), 0.);
    }
}
