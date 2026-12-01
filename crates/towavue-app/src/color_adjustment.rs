use super::*;
use crate::localization::Text;
use std::sync::mpsc;
use towavue_core::ImageColor;
use towavue_runtime_windows::{DecodedImage, LatestTask};

enum Update {
    Source(bool),
    Pixels(ImageColor, Result<egui::ColorImage, String>),
}

pub(super) struct ColorDialog {
    pub(super) token: u64,
    tab: TabId,
    generation: (u64, u64),
    source: Arc<DecodedImage>,
    supported: Option<bool>,
    sampling: egui::TextureOptions,
    worker: LatestTask,
    send: mpsc::Sender<Update>,
    receive: mpsc::Receiver<Update>,
    points: Vec<(u8, u8)>,
    dragging: Option<usize>,
    selected: usize,
    saturation: u16,
    requested: Option<ImageColor>,
    displayed: Option<ImageColor>,
    texture: Option<egui::TextureHandle>,
    error: Option<String>,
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
        let sampling = image.sampling.get();
        let (send, receive) = mpsc::channel();
        let updates = send.clone();
        let input = self.document_input(tab);
        let context = self.ui_context.clone();
        worker.submit(move |cancel| {
            let allowed = input
                .is_some_and(|input| towavue_runtime_windows::supports_color_edit(input.path()));
            if !cancel.is_cancelled() {
                let _ = updates.send(Update::Source(allowed));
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
            sampling,
            worker,
            send,
            receive,
            points: ImageColor::default().points().to_vec(),
            selected: 0,
            dragging: None,
            saturation: 100,
            requested: None,
            displayed: None,
            texture: None,
            error: None,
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
        let dialog = self.color_dialog.take().expect("matching color dialog");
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
        }
        self.request_redraw();
    }
}

impl ColorDialog {
    fn value(&self) -> ImageColor {
        ImageColor::new(&self.points, self.saturation).expect("ordered curve inputs")
    }

    fn can_apply(&self) -> bool {
        self.supported == Some(true)
            && (self.error.is_none() || self.requested != Some(self.value()))
    }

    fn update_preview(&mut self, context: &egui::Context) {
        let value = self.value();
        for update in self.receive.try_iter() {
            match update {
                Update::Source(allowed) => self.supported = Some(allowed),
                Update::Pixels(color, result) if color == value => match result {
                    Ok(pixels) => {
                        if let Some(texture) = &mut self.texture {
                            texture.set(pixels, self.sampling);
                        } else {
                            self.texture = Some(context.load_texture(
                                "color-adjustment-preview",
                                pixels,
                                self.sampling,
                            ));
                        }
                        context.request_repaint();
                        self.displayed = Some(color);
                        self.error = None;
                    }
                    Err(error) => {
                        self.error = Some(error);
                        self.displayed = None;
                    }
                },
                _ => {}
            }
        }
        if self.requested == Some(value) {
            return;
        }
        if self.supported != Some(true) {
            return;
        }
        self.requested = Some(value);
        self.error = None;
        if self.displayed == Some(value) {
            self.worker.clear();
            return;
        }
        if value.is_identity() {
            self.worker.clear();
            self.displayed = Some(value);
            self.texture = None;
            self.error = None;
            context.request_repaint();
            return;
        }
        let source = self.source.clone();
        let send = self.send.clone();
        let context = context.clone();
        self.worker.submit(move |cancel| {
            let result = towavue_runtime_windows::render_image_edits(
                &source,
                &[EditOperation::AdjustColor(value)],
                &cancel,
            )
            .map(|image| {
                let f = &image.frames[0];
                egui::ColorImage::from_rgba_unmultiplied(
                    [f.width as usize, f.height as usize],
                    &f.rgba,
                )
            })
            .map_err(|error| error.to_string());
            if !cancel.is_cancelled() {
                let _ = send.send(Update::Pixels(value, result));
                context.request_repaint();
            }
        });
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
        if response.clicked() || response.drag_started() {
            let origin = if response.drag_started() {
                ui.input(|i| i.pointer.press_origin())
            } else {
                response.interact_pointer_pos()
            };
            self.dragging = origin.and_then(|pos| {
                let nearest = self
                    .points
                    .iter()
                    .enumerate()
                    .map(|(i, &(x, y))| (i, screen(x.into(), y.into()).distance(pos)))
                    .filter(|(_, d)| *d <= 7.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((i, _)) = nearest {
                    return Some(i);
                }
                let point = levels(pos);
                match self.points.binary_search_by_key(&point.0, |p| p.0) {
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
                }
            });
            if let Some(i) = self.dragging {
                self.selected = i;
            }
        }
        if let Some(i) = self.dragging
            && let Some(pos) = response.interact_pointer_pos()
        {
            if response.drag_stopped()
                && i > 0
                && i + 1 < self.points.len()
                && !rect.expand(6.0).contains(pos)
            {
                self.points.remove(i);
                self.selected = i - 1;
            } else if response.dragged() || response.drag_stopped() {
                let (x, y) = levels(pos);
                let range = self.input_range(i);
                self.points[i] = (x.clamp(*range.start(), *range.end()), y);
            }
        }
        if response.drag_stopped() || response.clicked() {
            self.dragging = None;
        }
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, chrome::FLOATING_BACKGROUND);
        painter.line_segment([plot.left_bottom(), plot.right_top()], (1.0, chrome::TRACK));
        painter.add(egui::Shape::line(
            self.value()
                .curve()
                .iter()
                .enumerate()
                .map(|(x, &y)| screen(x as f64, y))
                .collect(),
            (1.5, chrome::FOREGROUND),
        ));
        for (i, &(x, y)) in self.points.iter().enumerate() {
            painter.circle_filled(
                screen(x.into(), y.into()),
                if i == self.selected { 4.0 } else { 2.5 },
                chrome::FOREGROUND,
            );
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
    }

    pub(super) fn show(&mut self, context: &egui::Context) -> Option<bool> {
        self.update_preview(context);
        let lang = localization::language(context);
        let labels = [
            Text::Apply.in_language(lang),
            Text::Cancel.in_language(lang),
        ];
        let before = self.value();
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
                    if let Some(error) = &self.error {
                        chrome::modal_description(ui, error.clone());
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
        if before != self.value() {
            context.request_repaint();
        }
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
                output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.fill == chrome::FLOATING_BACKGROUND && r.rect.width() == 225.0 =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .expect("curve plot")
            };
            let plot = graph(vec![]);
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
            let outside = plot.right_center() + egui::vec2(15.0, 0.0);
            graph(vec![button(center, true)]);
            graph(vec![egui::Event::PointerMoved(outside)]);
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
                assert!(
                    Instant::now() < deadline && dialog.error.is_none(),
                    "{:?}",
                    dialog.error
                );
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
                app.dispatch(CommandId::Undo);
                assert_eq!(app.image.as_ref().expect("pasted image").decoded, baseline);
            } else {
                assert!(app.edits.get(&id).is_none_or(|h| h.operations().is_empty()));
            }
        }
    }
}
