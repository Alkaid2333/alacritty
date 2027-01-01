use std::cmp;

use serde::{Deserialize, Serialize};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::grid::Dimensions as TermDimensions;
use alacritty_terminal::term::{MIN_COLUMNS, MIN_SCREEN_LINES};

/// Terminal size info.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub struct SizeInfo<T = f32> {
    /// Terminal window width.
    width: T,

    /// Terminal window height.
    height: T,

    /// Width of individual cell.
    cell_width: T,

    /// Height of individual cell.
    cell_height: T,

    /// Horizontal window padding.
    padding_x: T,

    /// Vertical window padding.
    padding_y: T,

    /// Padding at the bottom, excluding any client-side title bar.
    padding_bottom: T,

    /// Number of lines in the viewport.
    screen_lines: usize,

    /// Number of columns in the viewport.
    columns: usize,
}

impl From<SizeInfo<f32>> for SizeInfo<u32> {
    fn from(size_info: SizeInfo<f32>) -> Self {
        Self {
            width: size_info.width as u32,
            height: size_info.height as u32,
            cell_width: size_info.cell_width as u32,
            cell_height: size_info.cell_height as u32,
            padding_x: size_info.padding_x as u32,
            padding_y: size_info.padding_y as u32,
            padding_bottom: size_info.padding_bottom as u32,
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
    pub fn padding_y(&self) -> T {
        self.padding_y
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
            padding_y: padding_y.floor(),
            padding_bottom: padding_y.floor(),
            screen_lines,
            columns,
        }
    }

    /// Compute grid padding before adding the caption to the physical viewport.
    pub(super) fn viewport(
        (width, height): (f32, f32),
        (cw, ch): (f32, f32),
        (px, py): (f32, f32),
        dynamic: bool,
        (title, edge): (f32, f32),
    ) -> Self {
        let mut size =
            Self::new(width - 2. * edge, height - title - 2. * edge, cw, ch, px, py, dynamic);
        size.width = width;
        size.height = height;
        size.padding_x += edge;
        size.padding_y += title + edge;
        size.padding_bottom += edge;
        size
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub(super) fn title_row(self, left: f32, top: f32) -> Self {
        Self {
            padding_x: left,
            padding_y: top,
            padding_bottom: self.height - top - self.cell_height,
            ..self
        }
    }

    #[inline]
    pub fn reserve_lines(&mut self, count: usize) {
        self.screen_lines = cmp::max(self.screen_lines.saturating_sub(count), MIN_SCREEN_LINES);
    }

    /// Check if coordinates are inside the terminal grid.
    ///
    /// The padding, message bar or search are not counted as part of the grid.
    #[inline]
    pub fn contains_point(&self, x: usize, y: usize) -> bool {
        x <= (self.padding_x + self.columns as f32 * self.cell_width) as usize
            && x > self.padding_x as usize
            && y <= (self.padding_y + self.screen_lines as f32 * self.cell_height) as usize
            && y > self.padding_y as usize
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
    fn title_preserves_dynamic_grid_padding() {
        let grid = SizeInfo::new(805., 486., 10., 20., 0., 0., true);
        let full = SizeInfo::viewport((805., 518.), (10., 20.), (0., 0.), true, (32., 0.));
        assert_eq!(full.columns(), grid.columns());
        assert_eq!(full.screen_lines(), grid.screen_lines());
        assert_eq!(full.padding_y(), grid.padding_y() + 32.);
        assert_eq!(full.padding_bottom(), grid.padding_bottom());
    }

    #[test]
    fn outer_ring_keeps_grid_and_offsets_input() {
        let full = SizeInfo::viewport((832., 544.), (10., 20.), (0., 0.), true, (32., 16.));
        assert_eq!((full.columns(), full.screen_lines()), (80, 24));
        assert_eq!((full.padding_x(), full.padding_y(), full.padding_bottom()), (16., 48., 16.));
        assert!(!full.contains_point(15, 49));
        assert!(full.contains_point(17, 49));
    }
}
