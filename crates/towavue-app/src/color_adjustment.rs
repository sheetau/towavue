use super::*;
use crate::localization::Text;
use std::sync::mpsc;
use towavue_core::ImageColor;
use towavue_runtime_windows::{DecodedImage, DecodedImageFrame, LatestTask};

enum Update {
    Source(Option<Arc<DecodedImage>>),
    Pixels(ImageColor, Result<egui::ColorImage, String>),
}

pub(super) struct ColorDialog {
    pub(super) token: u64,
    tab: TabId,
    generation: (u64, u64),
    source: Arc<DecodedImage>,
    sample: Option<Arc<DecodedImage>>,
    worker: LatestTask,
    send: mpsc::Sender<Update>,
    receive: mpsc::Receiver<Update>,
    points: [u8; 5],
    selected: usize,
    saturation: u16,
    requested: Option<ImageColor>,
    displayed: Option<ImageColor>,
    texture: Option<egui::TextureHandle>,
    unavailable: bool,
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
        let transform = self.visual_transform(image.dimensions());
        let (send, receive) = mpsc::channel();
        let updates = send.clone();
        let input = self.document_input(tab);
        let context = self.ui_context.clone();
        let original = source.clone();
        worker.submit(move |cancel| {
            let allowed = input
                .is_some_and(|input| towavue_runtime_windows::supports_color_edit(input.path()));
            if !cancel.is_cancelled() {
                let sample = allowed.then(|| Arc::new(sample_image(&original, transform)));
                let _ = updates.send(Update::Source(sample));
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
            sample: None,
            worker,
            send,
            receive,
            points: ImageColor::INPUT,
            selected: 2,
            saturation: 100,
            requested: None,
            displayed: None,
            texture: None,
            unavailable: false,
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
            && dialog.displayed == Some(value)
            && value != ImageColor::default()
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

fn sample_image(source: &DecodedImage, transform: ImageTransform) -> DecodedImage {
    let frame = &source.frames[0];
    // Sample the current crop/orientation before filtering; preview cost is bounded.
    let scale = (320.0 / transform.size.0)
        .min(180.0 / transform.size.1)
        .min(1.0);
    let width = (transform.size.0 * scale).round().max(1.0) as u32;
    let height = (transform.size.1 * scale).round().max(1.0) as u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            let uv = bilinear_uv(
                transform.uv,
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            );
            let sx = ((uv.x * frame.width as f32) as u32).min(frame.width - 1);
            let sy = ((uv.y * frame.height as f32) as u32).min(frame.height - 1);
            let i = (sy as usize * frame.width as usize + sx as usize) * 4;
            rgba.extend_from_slice(&frame.rgba[i..i + 4]);
        }
    }
    DecodedImage {
        animation_plays: 1,
        format: source.format,
        frames: vec![DecodedImageFrame {
            width,
            height,
            rgba,
            delay: frame.delay,
        }],
    }
}

impl ColorDialog {
    fn value(&self) -> ImageColor {
        ImageColor::new(self.points, self.saturation).expect("bounded monotone controls")
    }

    fn update_preview(&mut self, context: &egui::Context) {
        let value = self.value();
        for update in self.receive.try_iter() {
            match update {
                Update::Source(sample) => {
                    self.unavailable = sample.is_none();
                    self.sample = sample;
                }
                Update::Pixels(color, result) if color == value => match result {
                    Ok(pixels) => {
                        self.texture = Some(context.load_texture(
                            "color-adjustment-preview",
                            pixels,
                            egui::TextureOptions::LINEAR,
                        ));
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
        let Some(sample) = self.sample.clone() else {
            return;
        };
        self.requested = Some(value);
        let send = self.send.clone();
        let context = context.clone();
        self.worker.submit(move |cancel| {
            let result = towavue_runtime_windows::render_image_edits(
                &sample,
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

    fn curve(&mut self, ui: &mut egui::Ui) {
        let lang = localization::language(ui.ctx());
        ui.label(Text::ToneCurve.in_language(lang));
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().min(320.0), 96.0),
            egui::Sense::click_and_drag(),
        );
        let plot = rect.shrink(4.0);
        if (response.clicked() || response.drag_started() || response.dragged())
            && let Some(pos) = response.interact_pointer_pos()
        {
            if !response.dragged() || response.drag_started() {
                let input = ((pos.x - plot.left()) / plot.width() * 255.0).round() as i32;
                self.selected = ImageColor::INPUT
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, x)| (i32::from(**x) - input).abs())
                    .expect("five curve controls")
                    .0;
            }
            let (low, high) = self.range();
            self.points[self.selected] =
                (((plot.bottom() - pos.y) / plot.height() * 255.0).round() as u8).clamp(low, high);
        }
        let point = |i: usize| {
            egui::pos2(
                plot.left() + plot.width() * f32::from(ImageColor::INPUT[i]) / 255.0,
                plot.bottom() - plot.height() * f32::from(self.points[i]) / 255.0,
            )
        };
        let p = ui.painter();
        p.rect_filled(rect, 0.0, chrome::BACKGROUND);
        p.line_segment([plot.left_bottom(), plot.right_top()], (1.0, chrome::TRACK));
        for i in 0..5 {
            if i > 0 {
                p.line_segment([point(i - 1), point(i)], (1.5, chrome::FOREGROUND));
            }
            p.circle_filled(
                point(i),
                if i == self.selected { 4.0 } else { 2.5 },
                chrome::FOREGROUND,
            );
        }
        ui.horizontal_wrapped(|ui| {
            let label = ui.label(Text::CurveInput.in_language(lang));
            egui::ComboBox::from_id_salt("tone-input")
                .selected_text(ImageColor::INPUT[self.selected].to_string())
                .show_ui(ui, |ui| {
                    for (i, x) in ImageColor::INPUT.into_iter().enumerate() {
                        ui.selectable_value(&mut self.selected, i, x.to_string());
                    }
                })
                .response
                .labelled_by(label.id);
            let label = ui.label(Text::CurveOutput.in_language(lang));
            let (low, high) = self.range();
            ui.add(egui::DragValue::new(&mut self.points[self.selected]).range(low..=high))
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui.label(Text::Saturation.in_language(lang));
            ui.add(
                egui::DragValue::new(&mut self.saturation)
                    .range(0..=200)
                    .suffix("%"),
            )
            .labelled_by(label.id);
        });
    }
    fn range(&self) -> (u8, u8) {
        let low = self.selected.checked_sub(1).map_or(0, |i| self.points[i]);
        (
            low,
            self.points.get(self.selected + 1).copied().unwrap_or(255),
        )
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
                    if self.unavailable {
                        chrome::modal_description(ui, Text::ColorSourceRequired.in_language(lang));
                        return;
                    }
                    if let Some(error) = &self.error {
                        chrome::modal_description(ui, error.clone());
                    }
                    if let Some(tex) = &self.texture {
                        let size = tex.size_vec2();
                        let size = size * (ui.available_width() / size.x).min(1.0);
                        ui.image((tex.id(), size));
                    } else {
                        ui.label(Text::StateLoading.in_language(lang));
                    }
                    self.curve(ui);
                },
            );
            let buttons = chrome::modal_actions(
                ui,
                &[
                    (
                        labels[0],
                        self.displayed == Some(self.value()) && self.error.is_none(),
                    ),
                    (labels[1], true),
                ],
            );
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
            dialog.saturation = 0;
            dialog.points[2] = 151;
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
            assert_eq!(app.image.as_ref().expect("pasted image").decoded, baseline);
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
