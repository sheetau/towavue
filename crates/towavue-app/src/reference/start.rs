use super::*;
use crate::palette::Keycaps;
use towavue_core::localization::command_text;

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn reference_start(
        &self,
        ui: &mut egui::Ui,
        enabled: bool,
        actions: &mut Vec<UiAction>,
    ) {
        use CommandId::*;
        let language = self.language();
        let context = self.command_context();
        let commands = [
            OpenFile,
            OpenFolder,
            ToggleGalleryView,
            PinnedFolders,
            GoToFile,
        ];
        let padding = f32::from(chrome::ITEM_PADDING);
        let gap = f32::from(chrome::PADDING);
        let viewport = ui.max_rect();
        let width = (viewport.width() - 2. * gap).clamp(1., 400.);
        let instructions = ui.painter().layout(
            Text::ReferenceStart.in_language(language).into(),
            egui::FontId::proportional(chrome::TEXT_MD),
            chrome::MUTED,
            (width - padding * 2.).max(1.),
        );
        let row_height = chrome::CONTROL_HEIGHT;
        let height = row_height
            + instructions.size().y
            + gap * 2.
            + commands.len() as f32 * (row_height + chrome::ITEM_GAP);
        let bounds = Rect::from_center_size(
            viewport.center(),
            Vec2::new(width, height.min(viewport.height())),
        );
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("reference-start")
                .max_rect(bounds),
        );
        body.shrink_clip_rect(bounds);
        if !enabled {
            let opacity = body.opacity();
            body.disable();
            body.set_opacity(opacity);
        }
        let content = |ui: &mut egui::Ui| {
            ui.spacing_mut().item_spacing.y = chrome::ITEM_GAP;
            chrome::modal_heading(
                ui,
                Text::Reference.in_language(language),
                &[],
                egui::TextWrapMode::Truncate,
            );
            let (_, rect) = ui.allocate_space(Vec2::new(width, instructions.size().y));
            ui.painter().galley(
                rect.left_top() + Vec2::new(padding, 0.),
                instructions,
                chrome::MUTED,
            );
            ui.add_space(2. * gap - 2. * chrome::ITEM_GAP);
            for id in commands {
                let label = command_text(id).in_language(language);
                let binding = self.shortcuts.label(id, context);
                let (rect, response) =
                    ui.allocate_exact_size(Vec2::new(width, row_height), egui::Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, response.enabled(), label)
                });
                let active = response.hovered() || response.has_focus();
                if active {
                    ui.painter()
                        .rect_filled(rect, chrome::RADIUS_XS, chrome::SURFACE);
                }
                let inner = rect.shrink2(Vec2::new(padding, 0.));
                let mut keys = Keycaps::new(ui, &binding, active);
                let elided = keys.fit_row(ui, inner.width(), active);
                let title =
                    egui::WidgetText::from(egui::RichText::new(label).size(chrome::TEXT_MD).color(
                        if active {
                            chrome::FOREGROUND
                        } else {
                            chrome::MUTED
                        },
                    ))
                    .into_galley(
                        ui,
                        Some(egui::TextWrapMode::Truncate),
                        (inner.width() - keys.width() - gap).max(1.),
                        egui::TextStyle::Body,
                    );
                if elided || title.elided {
                    response
                        .clone()
                        .on_hover_text(crate::hover_help::shortcut(label, &binding));
                }
                ui.painter().galley(
                    inner.left_center() - Vec2::new(0., title.size().y * 0.5),
                    title,
                    chrome::MUTED,
                );
                keys.paint(ui, inner, active);
                if response.clicked() {
                    actions.push(UiAction::Command(id));
                }
            }
        };
        if height > viewport.height() {
            use crate::scroll_style::ScrollAreaStyle;
            egui::ScrollArea::vertical().show_styled(&mut body, content);
        } else {
            content(&mut body);
        }
    }
}
