use super::*;
use crate::chrome;

pub(super) const HEIGHT: f32 = RESULT_HEIGHT + 1.;

pub(super) enum Hints {
    Command(CommandId),
    Open { destinations: bool },
    Option { pins: bool },
    Number,
    Single(Text),
}

impl Hints {
    pub(super) fn list_height(ui: &egui::Ui, present: bool) -> f32 {
        (ui.available_height() - if present { HEIGHT } else { 0. }).max(1.)
    }

    pub(super) fn paint(self, ui: &mut egui::Ui) {
        // The scroll host exposes the frame padding below its last row. Keep
        // that space above the divider and reuse the frame bottom for the keys.
        let padding = f32::from(chrome::PADDING);
        let list = ui.min_rect();
        let top = list.bottom() + padding;
        let rect = egui::Rect::from_min_max(
            egui::pos2(list.left(), top + 1.),
            egui::pos2(list.right(), top + HEIGHT),
        );
        ui.expand_to_include_y(rect.bottom() - padding);
        ui.painter().hline(
            rect.left() - padding..=rect.right() + padding,
            top + 0.5,
            egui::Stroke::new(1., chrome::BORDER),
        );
        let language = localization::language(ui.ctx());
        let mut left = rect.left();
        let mut right = rect.right();
        let mut hint = |label: Text, shortcut: &str, align_right: bool, enabled: bool| {
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            if !enabled || !ui.is_enabled() {
                row.multiply_opacity(0.5);
            }
            let keys = Keycaps::new(&row, shortcut, false);
            let label = row.painter().layout_no_wrap(
                label.in_language(language).into(),
                egui::FontId::proportional(chrome::TEXT_MD),
                chrome::MUTED,
            );
            let inset = f32::from(chrome::ITEM_PADDING);
            let width = 2. * inset + label.size().x + row::KEY_GAP + keys.width();
            if width > right - left {
                return false;
            }
            let x = if align_right {
                right -= width;
                right
            } else {
                left += width;
                left - width
            };
            row.painter().galley(
                egui::pos2(x + inset, rect.center().y - label.size().y * 0.5),
                label,
                chrome::MUTED,
            );
            keys.paint(&row, rect.with_max_x(x + width - inset), false);
            true
        };
        let primary = match self {
            Self::Command(id) if options::group(id) => Text::PaletteChoose,
            Self::Command(_) => Text::PaletteRun,
            Self::Open { .. } | Self::Option { pins: true } => Text::ThumbnailOpen,
            Self::Number | Self::Option { .. } => Text::Apply,
            Self::Single(label) => label,
        };
        if !hint(primary, "Enter", true, true) {
            return;
        }
        match self {
            Self::Command(_) => {
                hint(Text::PaletteKeybind, "Ctrl+Enter", true, true);
            }
            Self::Open { destinations } => {
                hint(Text::PaletteNewWindow, "Ctrl+Enter", false, destinations);
                hint(Text::PaletteSameTab, "Alt+Enter", false, destinations);
            }
            Self::Number | Self::Option { .. } => {
                if matches!(self, Self::Number) {
                    hint(Text::PaletteAdjust, "Up / Down", true, true);
                }
                hint(Text::GuideBack, "Escape", false, true);
            }
            Self::Single(_) => {}
        }
    }
}
