use super::*;

/// The original grid matches Gallery's vertical pitch.
const ROW_PITCH: f32 = GALLERY_CELL_SIZE + GALLERY_GAP;
pub(super) const END_PADDING: f32 = 92.0;
const NAME_COLUMN_GAP: f32 = 20.0;
const NAME_ROW_GAP: f32 = 90.0;
const NAME_ROWS: usize = 3;
const NAME_LINE_HEIGHT: f32 = 17.0;

/// Captions and late preview sizes never change the scroll extent.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Grid {
    pub names: bool,
    pub columns: usize,
    pub cell: f32,
    pub left: f32,
    pub viewport: f32,
}

impl Grid {
    pub fn new(screen: Rect, inset: Rect, names: bool) -> Self {
        let side = gallery_minimum_inset(screen.width());
        let width = (screen.width() - 2.0 * side).max(1.0);
        let cell = layout::DIAMETER.min(width);
        let gap = column_gap(names);
        let columns = columns(width, cell, gap);
        let used = columns as f32 * cell + columns.saturating_sub(1) as f32 * gap;
        Self {
            names,
            columns,
            cell,
            left: screen.left() + side + (width - used) * 0.5 - inset.left(),
            viewport: inset.height(),
        }
    }

    pub fn pitch(self) -> f32 {
        if self.names {
            self.image_height() + NAME_ROW_GAP
        } else {
            ROW_PITCH
        }
    }

    pub fn padding(self) -> f32 {
        if self.names { GALLERY_GAP } else { END_PADDING }
    }

    pub fn image_height(self) -> f32 {
        if self.names {
            self.cell * 10.0 / 15.0
        } else {
            self.cell
        }
    }

    fn caption_height(self) -> f32 {
        if self.names {
            indicator::GAP + NAME_LINE_HEIGHT * NAME_ROWS as f32
        } else {
            0.0
        }
    }

    pub fn paint_name(self, ui: &egui::Ui, thumbnail: Rect, path: &Path) {
        let at = thumbnail.center_bottom() + egui::vec2(0.0, indicator::GAP);
        let band = Rect::from_min_size(
            egui::pos2(at.x - self.cell * 0.5, thumbnail.bottom()),
            egui::vec2(self.cell, self.caption_height()),
        );
        if !ui.is_rect_visible(band) {
            return;
        }
        let mut job = indicator::caption(display_name(path), NAME_ROWS);
        job.halign = egui::Align::Center;
        job.wrap.max_width = self.cell;
        job.sections[0].format.line_height = Some(NAME_LINE_HEIGHT);
        let text = ui.painter().layout_job(job);
        ui.painter().galley(at, text, crate::chrome::FOREGROUND);
    }

    pub fn height(self, count: usize) -> f32 {
        2.0 * self.padding()
            + self.image_height()
            + self.caption_height()
            + count.div_ceil(self.columns).saturating_sub(1) as f32 * self.pitch()
    }

    pub fn offset(self, index: usize, count: usize) -> f32 {
        (self.padding() + (index / self.columns) as f32 * self.pitch() + self.image_height() * 0.5
            - self.viewport * 0.5)
            .clamp(0.0, (self.height(count) - self.viewport).max(0.0))
    }

    pub fn rect(self, index: usize, origin: egui::Pos2, size: Vec2) -> Rect {
        let cell = Rect::from_min_size(
            origin
                + egui::vec2(
                    self.left
                        + (index % self.columns) as f32 * (self.cell + column_gap(self.names)),
                    self.padding() + (index / self.columns) as f32 * self.pitch(),
                ),
            egui::vec2(self.cell, self.image_height()),
        );
        if self.names {
            let scale = (cell.size() / size).min_elem();
            Rect::from_center_size(cell.center(), size * scale)
        } else {
            gallery_thumbnail(cell, size, 1.0)
        }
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

fn column_gap(names: bool) -> f32 {
    if names { NAME_COLUMN_GAP } else { layout::GAP }
}

pub(super) fn columns(width: f32, cell: f32, gap: f32) -> usize {
    (((width + gap) / (cell + gap)).floor() as usize).max(1)
}
