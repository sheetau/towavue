use super::*;
use crate::localization::Text;
use std::sync::mpsc;
use towavue_core::ImageColor;
use towavue_runtime_windows::{DecodedImage, LatestTask};

struct PointDrag {
    index: usize,
    removed: Option<(u8, u8)>,
    last_position: egui::Pos2,
}

pub(super) struct ColorDialog {
    pub(super) token: u64,
    tab: TabId,
    generation: (u64, u64),
    source: Arc<DecodedImage>,
    supported: Option<bool>,
    source_texture: egui::TextureId,
    _probe: LatestTask,
    receive: mpsc::Receiver<bool>,
    points: Vec<(u8, u8)>,
    dragging: Option<PointDrag>,
    selected: usize,
    saturation: u16,
    displayed: Option<ImageColor>,
    texture: Option<egui::TextureHandle>,
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn open_color(&mut self) {
        let text = Text::ColorSourceRequired
            .in_language(self.language())
            .to_owned();
        let Some((tab, image)) = self.tabs.active_id().zip(self.image.as_ref()).filter(|_| {
            self.media_kind == Some(MediaKind::Image)
                && !self.reading_mode
                && !self.image_loading
                && !self.image_edit_pending
                && self.image_error.is_none()
        }) else {
            self.set_status(text);
            return;
        };
        if image.decoded.frames.len() != 1 {
            self.set_status(text);
            return;
        }
        let worker = match LatestTask::new("towavue-color-preview") {
            Ok(worker) => worker,
            Err(error) => {
                self.set_status(error.to_string());
                return;
            }
        };
        let source = image.decoded.clone();
        let source_texture = image.texture.id();
        let (send, receive) = mpsc::channel();
        let input = self.document_input(tab);
        let context = self.ui_context.clone();
        worker.submit(move |cancel| {
            let allowed = input
                .is_some_and(|input| towavue_runtime_windows::supports_color_edit(input.path()));
            if !cancel.is_cancelled() {
                let _ = send.send(allowed);
                if let Some(context) = context {
                    context.request_repaint();
                }
            }
        });
        self.rotation_generation = self.rotation_generation.wrapping_add(1);
        self.guard_return_focus = self
            .ui_context
            .as_ref()
            .and_then(|ctx| ctx.memory(|m| m.focused()))
            .map(|focus| (tab, focus));
        self.color_dialog = Some(ColorDialog {
            token: self.rotation_generation,
            tab,
            generation: (self.media_generation, self.image_edit_generation),
            source,
            supported: None,
            source_texture,
            _probe: worker,
            receive,
            points: ImageColor::default().points().to_vec(),
            selected: 0,
            dragging: None,
            saturation: 100,
            displayed: None,
            texture: None,
        });
        self.request_redraw();
    }

    pub(super) fn finish_color(&mut self, token: u64, apply: bool) {
        if self
            .color_dialog
            .as_ref()
            .is_none_or(|dialog| dialog.token != token)
        {
            return;
        }
        let mut dialog = self.color_dialog.take().expect("matching color dialog");
        let value = dialog.value();
        if apply
            && dialog.can_apply()
            && !value.is_identity()
            && self.tabs.active_id() == Some(dialog.tab)
            && dialog.generation == (self.media_generation, self.image_edit_generation)
            && self
                .image
                .as_ref()
                .is_some_and(|image| Arc::ptr_eq(&image.decoded, &dialog.source))
        {
            self.push_visual_edit(EditOperation::AdjustColor(value));
            if self.image_edit_pending
                && let Some(context) = &self.ui_context
            {
                // Apply may arrive before the last control change was painted.
                dialog.update_preview(context);
                self.applied_color_preview = dialog.texture;
            }
        }
        self.request_redraw();
    }

    pub(super) fn last_edit_adjusts_color(&self) -> bool {
        matches!(
            self.image_edit_operations
                .as_deref()
                .and_then(|ops| ops.last()),
            Some(EditOperation::AdjustColor(_))
        )
    }

    pub(super) fn image_edit_loading_text(&self) -> Text {
        if self.last_edit_adjusts_color() {
            Text::ApplyingColor
        } else {
            Text::ResamplingImage
        }
    }
}

impl ColorDialog {
    fn value(&self) -> ImageColor {
        ImageColor::new(&self.points, self.saturation).expect("ordered curve inputs")
    }

    fn can_apply(&self) -> bool {
        self.supported == Some(true)
    }

    fn update_preview(&mut self, context: &egui::Context) {
        let value = self.value();
        if !self.can_apply() || self.displayed == Some(value) {
            return;
        }
        let identity = u8::from(value.is_identity());
        let pixels = value
            .curve()
            .map(|y| egui::Color32::from_rgb(y.round() as u8, value.saturation() as u8, identity));
        let image = egui::ColorImage::new([256, 1], pixels.to_vec());
        if let Some(texture) = &mut self.texture {
            texture.set(image, egui::TextureOptions::NEAREST);
        } else {
            let texture = context.load_texture(
                "color-adjustment-lookup",
                image,
                egui::TextureOptions::NEAREST,
            );
            towavue_runtime_windows::set_color_preview(context, texture.id(), self.source_texture);
            self.texture = Some(texture);
            context.request_repaint();
        }
        self.displayed = Some(value);
    }

    pub(super) fn preview_texture(&self, source: &Arc<DecodedImage>) -> Option<egui::TextureId> {
        Arc::ptr_eq(source, &self.source)
            .then(|| self.texture.as_ref().map(|t| t.id()))
            .flatten()
    }

    fn input_range(&self, index: usize) -> std::ops::RangeInclusive<u8> {
        let low = index.checked_sub(1).map_or(0, |i| self.points[i].0 + 1);
        let high = self.points.get(index + 1).map_or(255, |p| p.0 - 1);
        low..=high
    }

    fn curve(&mut self, ui: &mut egui::Ui) {
        let lang = localization::language(ui.ctx());
        ui.label(Text::ToneCurve.in_language(lang));
        let side = ui.available_width().min(225.0);
        let (rect, response) =
            ui.allocate_exact_size(egui::Vec2::splat(side), egui::Sense::click_and_drag());
        let plot = rect.shrink(5.0);
        let screen = |x: f64, y: f64| {
            egui::pos2(
                plot.left() + plot.width() * x as f32 / 255.0,
                plot.bottom() - plot.height() * y as f32 / 255.0,
            )
        };
        let levels = |pos: egui::Pos2| {
            (
                ((pos.x - plot.left()) / plot.width() * 255.0).round() as u8,
                ((plot.bottom() - pos.y) / plot.height() * 255.0).round() as u8,
            )
        };
        // Process the press before egui's general drag threshold, and retain the
        // point's slot while it is outside so re-entry can restore it.
        let events = ui.input(|input| input.events.clone());
        for event in &events {
            let (pos, pressed, released) = match *event {
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    ..
                } => (pos, pressed, !pressed),
                egui::Event::PointerMoved(pos) => (pos, false, false),
                _ => continue,
            };
            if pressed
                && response.interact_rect.contains(pos)
                && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
            {
                let nearest = self
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, &(x, y))| (i, screen(x.into(), y.into()).distance(pos)))
                    .filter(|(_, d)| *d <= 7.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i);
                let point = levels(pos);
                let index =
                    nearest.or_else(
                        || match self.points.binary_search_by_key(&point.0, |p| p.0) {
                            Ok(i) => Some(i),
                            Err(i)
                                if self.points.len() < ImageColor::MAX_POINTS
                                    && i > 0
                                    && i < self.points.len() =>
                            {
                                self.points.insert(i, point);
                                Some(i)
                            }
                            _ => None,
                        },
                    );
                if let Some(index) = index {
                    self.selected = index;
                    self.dragging = Some(PointDrag {
                        index,
                        removed: None,
                        last_position: pos,
                    });
                }
            } else if let Some(mut drag) = self.dragging.take() {
                let i = drag.index;
                if !rect.expand(tab_drag::DETACH_MARGIN).contains(pos)
                    && (drag.removed.is_some() || i > 0 && i + 1 < self.points.len())
                {
                    if drag.removed.is_none() {
                        drag.removed = Some(self.points.remove(i));
                        self.selected = i - 1;
                    }
                } else {
                    let restored = drag.removed.take();
                    if let Some(point) = restored {
                        self.points.insert(i, point);
                        self.selected = i;
                    }
                    if pos != drag.last_position || restored.is_some() {
                        let (x, y) = levels(pos);
                        let range = self.input_range(i);
                        self.points[i] = (x.clamp(*range.start(), *range.end()), y);
                        drag.last_position = pos;
                    }
                }
                if !released {
                    self.dragging = Some(drag);
                }
            }
        }
        if !ui.input(|input| input.pointer.primary_down()) {
            self.dragging = None;
        }
        let labels =
            [Text::CurveInput, Text::CurveOutput, Text::Saturation].map(|t| t.in_language(lang));
        let width = resize::label_width(ui, &labels);
        let range = self.input_range(self.selected);
        let point = &mut self.points[self.selected];
        let fields = [
            (
                f64::from(point.0),
                f64::from(*range.start())..=f64::from(*range.end()),
                "",
            ),
            (f64::from(point.1), 0.0..=255.0, ""),
            (f64::from(self.saturation), 0.0..=200.0, "%"),
        ];
        for (i, (mut value, range, suffix)) in fields.into_iter().enumerate() {
            if i == 0 || i == 2 {
                chrome::modal_group_gap(ui);
            }
            let changed = ui
                .horizontal(|ui| {
                    resize::aligned_label(ui, labels[i], width);
                    chrome::integer_input(ui, &mut value, range, 120.0, suffix, labels[i]).changed()
                })
                .inner;
            if changed {
                match i {
                    0 => point.0 = value.round() as u8,
                    1 => point.1 = value.round() as u8,
                    _ => self.saturation = value.round() as u16,
                }
            }
        }
        let painter = ui.painter();
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        painter.rect(
            rect,
            chrome::INPUT_RADIUS,
            chrome::floating_background_color(),
            (pixel, chrome::border_color()),
            egui::StrokeKind::Inside,
        );
        for i in 1..4 {
            let fraction = i as f32 / 4.0;
            let x = egui::lerp(rect.x_range(), fraction);
            let y = egui::lerp(rect.y_range(), fraction);
            let stroke = (
                if i == 2 { 2.0 * pixel } else { pixel },
                chrome::border_color(),
            );
            painter.line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                stroke,
            );
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                stroke,
            );
        }
        painter.line_segment(
            [plot.left_bottom(), plot.right_top()],
            (1.0, chrome::track_color()),
        );
        painter.add(egui::Shape::line(
            self.value()
                .curve()
                .iter()
                .enumerate()
                .map(|(x, &y)| screen(x as f64, y))
                .collect(),
            (1.5, chrome::foreground_color()),
        ));
        for (i, &(x, y)) in self.points.iter().enumerate() {
            painter.circle_filled(
                screen(x.into(), y.into()),
                if i == self.selected { 4.0 } else { 2.5 },
                chrome::foreground_color(),
            );
        }
    }

    pub(super) fn show(&mut self, context: &egui::Context) -> Option<bool> {
        if let Ok(allowed) = self.receive.try_recv() {
            self.supported = Some(allowed);
        }
        let lang = localization::language(context);
        let labels = [
            Text::Apply.in_language(lang),
            Text::Cancel.in_language(lang),
        ];
        let mut action = None;
        let modal = chrome::modal(context, "adjust-image-color".into(), true).show(context, |ui| {
            chrome::modal_body(
                ui,
                Text::AdjustImageColor.in_language(lang),
                &labels,
                |ui| {
                    if self.supported == Some(false) {
                        chrome::modal_description(ui, Text::ColorSourceRequired.in_language(lang));
                        return;
                    }
                    self.curve(ui);
                },
            );
            let buttons =
                chrome::modal_actions(ui, &[(labels[0], self.can_apply()), (labels[1], true)]);
            if buttons[0].clicked() {
                action = Some(true);
            }
            if buttons[1].clicked() {
                action = Some(false);
            }
        });
        self.update_preview(context);
        if modal.is_top_modal
            && !modal.any_popup_open
            && context.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            action = Some(false);
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_cancel_and_commit_share_one_undoable_edit() {
        let Some(_root) = crate::tests::isolated_test_root(
            "color_adjustment::tests::preview_cancel_and_commit_share_one_undoable_edit",
        ) else {
            return;
        };
        let (send, events) = mpsc::channel();
        let mut app = Application::new(None, move |event| {
            let _ = send.send(event);
        })
        .expect("test application");
        let context = fonts::test_context();
        app.ui_context = Some(context.clone());
        let id = crate::image_paste::tests::inject(&mut app, &events);
        let baseline = app.image.as_ref().expect("pasted image").decoded.clone();
        for apply in [false, true] {
            app.dispatch(CommandId::AdjustImageColor);
            let dialog = app.color_dialog.as_mut().expect("open color modal");
            let mut graph = |events: Vec<egui::Event>| {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(640.0, 480.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ui| dialog.curve(ui),
                );
                let rect = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == chrome::floating_background_color()
                                && r.rect.width() == 225.0 =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("curve plot");
                (rect, dialog.points.clone())
            };
            let (plot, _) = graph(vec![]);
            let center = plot.center();
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            graph(vec![
                egui::Event::PointerMoved(center),
                button(center, true),
            ]);
            graph(vec![button(center, false)]);
            let outside = plot.right_center() + egui::vec2(tab_drag::DETACH_MARGIN + 1.0, 0.0);
            let (_, initial) = graph(vec![button(center, true)]);
            let (_, shifted) = graph(vec![egui::Event::PointerMoved(
                center + egui::vec2(1.0, 0.0),
            )]);
            assert_ne!(initial[1].0, shifted[1].0, "first pixel moves the point");
            let (_, inside) = graph(vec![egui::Event::PointerMoved(
                plot.right_center() + egui::vec2(tab_drag::DETACH_MARGIN, 0.0),
            )]);
            assert_eq!(inside.len(), 3);
            let (_, outside_points) = graph(vec![egui::Event::PointerMoved(outside)]);
            assert_eq!(outside_points.len(), 2, "removed before release");
            let (_, restored) = graph(vec![egui::Event::PointerMoved(center)]);
            assert_eq!(restored, initial, "re-entry restores the middle point");
            graph(vec![button(outside, false)]);
            assert_eq!(dialog.points, [(0, 0), (255, 255)]);
            let start = plot.center() - egui::vec2(0.0, 35.0);
            let output = context.run_ui(
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(start),
                        button(start, true),
                        button(start, false),
                    ],
                    ..Default::default()
                },
                |ui| dialog.curve(ui),
            );
            assert!(!output.shapes.is_empty());
            assert_eq!(dialog.points.len(), 3);
            assert!(dialog.points[1].1 > dialog.points[1].0);
            dialog.saturation = 0;
            let value = dialog.value();
            let deadline = Instant::now() + Duration::from_secs(10);
            while dialog.displayed != Some(value) {
                let _ = context.run_ui(egui::RawInput::default(), |ui| {
                    dialog.show(ui.ctx());
                });
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            let token = dialog.token;
            let texture = dialog.preview_texture(&baseline).expect("preview texture");
            let preview = context.run_ui(egui::RawInput::default(), |ui| app.draw_image(ui));
            assert!(
                preview
                    .shapes
                    .iter()
                    .any(|s| s.shape.texture_id() == texture),
                "the media viewport draws the adjusted pixels"
            );
            assert_eq!(app.image.as_ref().expect("pasted image").decoded, baseline);
            let value = if apply {
                let dialog = app.color_dialog.as_mut().expect("open dialog");
                dialog.saturation = 5;
                assert!(
                    dialog.can_apply(),
                    "Apply stays available while the newer preview is pending"
                );
                assert_ne!(dialog.displayed, Some(dialog.value()));
                dialog.value()
            } else {
                value
            };
            app.handle_ui_action(UiAction::FinishColor(token, apply));
            assert!(app.color_dialog.is_none());
            if apply {
                assert_eq!(
                    app.applied_color_preview
                        .as_ref()
                        .map(egui::TextureHandle::id),
                    Some(texture)
                );
                assert!(app.toolbar_loading(&context).is_none());
                let later = context.input(|i| i.time) + 0.25;
                let pending = context.run_ui(
                    egui::RawInput {
                        time: Some(later),
                        ..Default::default()
                    },
                    |ui| {
                        let (label, _) = app
                            .toolbar_loading(ui.ctx())
                            .expect("delayed edit progress");
                        assert_eq!(
                            label,
                            Text::ApplyingColor.in_language(localization::language(ui.ctx()))
                        );
                        app.draw_image(ui);
                    },
                );
                assert!(
                    pending
                        .shapes
                        .iter()
                        .any(|shape| shape.shape.texture_id() == texture)
                );
                assert_eq!(
                    app.edits[&id].operations(),
                    [EditOperation::AdjustColor(value)]
                );
                while app.image_edit_pending {
                    app.handle_app_event(
                        events
                            .recv_timeout(Duration::from_secs(10))
                            .expect("edited pixels"),
                    );
                }
                assert_ne!(app.image.as_ref().expect("pasted image").decoded, baseline);
                assert!(app.applied_color_preview.is_none());
                assert!(app.toolbar_loading(&context).is_none());
                app.dispatch(CommandId::Undo);
                assert_eq!(app.image.as_ref().expect("pasted image").decoded, baseline);
            } else {
                assert!(app.applied_color_preview.is_none());
                assert!(app.edits.get(&id).is_none_or(|h| h.operations().is_empty()));
            }
        }
    }
}
