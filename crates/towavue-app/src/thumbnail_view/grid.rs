use super::*;

const COLUMN_GAP: f32 = 20.0;
/// Match Gallery's vertical pitch while retaining ThumbnailView's end padding.
const ROW_PITCH: f32 = GALLERY_CELL_SIZE + GALLERY_GAP;
pub(super) const END_PADDING: f32 = 92.0;

/// Captions and late preview sizes never change the scroll extent.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Grid {
    pub columns: usize,
    pub cell: f32,
    pub left: f32,
    pub viewport: f32,
}

impl Grid {
    pub fn new(screen: Rect, inset: Rect) -> Self {
        let side = gallery_minimum_inset(screen.width());
        let width = (screen.width() - 2.0 * side).max(1.0);
        let cell = layout::DIAMETER.min(width);
        let columns = columns(width, cell, COLUMN_GAP);
        let used = columns as f32 * cell + columns.saturating_sub(1) as f32 * COLUMN_GAP;
        Self {
            columns,
            cell,
            left: screen.left() + side + (width - used) * 0.5 - inset.left(),
            viewport: inset.height(),
        }
    }

    pub fn pitch(self) -> f32 {
        ROW_PITCH
    }

    pub fn padding(self) -> f32 {
        END_PADDING
    }

    pub fn height(self, count: usize) -> f32 {
        2.0 * self.padding()
            + self.cell
            + count.div_ceil(self.columns).saturating_sub(1) as f32 * self.pitch()
    }

    pub fn offset(self, index: usize, count: usize) -> f32 {
        (self.padding() + (index / self.columns) as f32 * self.pitch() + self.cell * 0.5
            - self.viewport * 0.5)
            .clamp(0.0, (self.height(count) - self.viewport).max(0.0))
    }

    pub fn rect(self, index: usize, origin: egui::Pos2, size: Vec2) -> Rect {
        let cell = Rect::from_min_size(
            origin
                + egui::vec2(
                    self.left + (index % self.columns) as f32 * (self.cell + COLUMN_GAP),
                    self.padding() + (index / self.columns) as f32 * self.pitch(),
                ),
            Vec2::splat(self.cell),
        );
        gallery_thumbnail(cell, size, 1.0)
    }

    pub fn visible(self, viewport: Rect, count: usize) -> Range<usize> {
        // Include the caption band even when its thumbnail is just above view.
        let first = ((viewport.top() - self.padding() - 90.0) / self.pitch())
            .floor()
            .max(0.0) as usize;
        let last = ((viewport.bottom() - self.padding()) / self.pitch())
            .ceil()
            .max(0.0) as usize
            + 1;
        let start = first.saturating_mul(self.columns).min(count);
        start..last.saturating_mul(self.columns).min(count)
    }
}

pub(super) fn columns(width: f32, cell: f32, gap: f32) -> usize {
    (((width + gap) / (cell + gap)).floor() as usize).max(1)
}
