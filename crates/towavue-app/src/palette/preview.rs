use std::path::{Path, PathBuf};

use egui::{Context, TextureHandle, Ui};
use towavue_core::MediaKind;
use towavue_runtime_windows::{MediaPreview, PreviewCache, PreviewLoader};

pub(super) struct FilePreview {
    loader: PreviewLoader,
    generation: u64,
    path: Option<PathBuf>,
    texture: Option<Result<(TextureHandle, egui::Rect), String>>,
}

impl FilePreview {
    pub fn is_idle(&self) -> bool {
        self.loader.is_idle()
    }

    pub fn new(cache: PreviewCache, notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        Ok(Self {
            loader: PreviewLoader::new_shared(cache, notify)?,
            generation: 0,
            path: None,
            texture: None,
        })
    }

    pub fn clear(&mut self) {
        if self.path.take().is_some() {
            self.generation = self.loader.request(Vec::new());
        }
        self.texture = None;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        path: Option<&Path>,
        slot: Option<(egui::Rect, egui::Response)>,
    ) {
        if self.path.as_deref() != path {
            self.texture = None;
            self.path = path.map(Path::to_path_buf);
            let request = path
                .and_then(|path| MediaKind::from_path(path).map(|kind| (path.to_owned(), kind)))
                .into_iter()
                .collect();
            self.generation = self.loader.request(request);
            if path.is_some_and(|path| MediaKind::from_path(path).is_none()) {
                self.texture = Some(Err("Unsupported media type".into()));
            }
        }
        paint(ui, path, self.texture.as_ref(), slot);
    }

    pub fn finish(&mut self, context: &Context) -> bool {
        let mut changed = false;
        for result in self.loader.take_completed() {
            changed |= self.accept(context, &result.path, result.generation, result.result);
        }
        changed
    }

    fn accept(
        &mut self,
        context: &Context,
        path: &Path,
        generation: u64,
        result: Result<MediaPreview, String>,
    ) -> bool {
        if generation != self.generation || self.path.as_deref() != Some(path) {
            return false;
        }
        self.texture = Some(result.map(|preview| {
            let kind = MediaKind::from_path(path);
            // Fit the video frame, not the transparent canvas added by the shared cache.
            let uv = if kind == Some(MediaKind::Video) {
                crate::thumbnail_view::video_thumbnail_uv(&preview.image)
            } else {
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0))
            };
            let texture = crate::image_color::load_thumbnail(
                context,
                "picker-file-preview".into(),
                crate::image_color::preview_color_image(&preview.image),
                kind,
            );
            (texture, uv)
        }));
        true
    }
}

const DIVIDER: f32 = 1.0;

pub(super) fn column_width(content_width: f32) -> f32 {
    // Preserve a usable search field and result labels on compact windows.
    let width = crate::media_preview::SIZE.y + DIVIDER;
    if content_width - width < 140.0 {
        0.0
    } else {
        width
    }
}

pub(super) fn reserve(ui: &mut Ui, column: f32) -> (egui::Rect, egui::Response) {
    let left = ui.min_rect().expand(f32::from(crate::chrome::PADDING));
    ui.painter().vline(
        left.right() + DIVIDER * 0.5,
        left.y_range(),
        egui::Stroke::new(DIVIDER, crate::chrome::BORDER),
    );
    let rect = egui::Rect::from_min_max(
        left.right_top() + egui::vec2(DIVIDER, 0.0),
        left.right_bottom() + egui::vec2(column, 0.0),
    );
    let response = ui.interact(rect, ui.id().with("file-preview"), egui::Sense::hover());
    (rect, response)
}

pub(super) fn paint(
    ui: &mut Ui,
    path: Option<&Path>,
    texture: Option<&Result<(TextureHandle, egui::Rect), String>>,
    slot: Option<(egui::Rect, egui::Response)>,
) {
    let (Some(path), Some((rect, response))) = (path, slot) else {
        return;
    };
    let language = crate::localization::language(ui.ctx());
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Image);
        node.set_label(towavue_core::localization::formatted::file_preview(
            language,
            &path.display().to_string(),
        ));
        node.set_bounds(egui::accesskit::Rect::new(
            rect.left().into(),
            rect.top().into(),
            rect.right().into(),
            rect.bottom().into(),
        ));
    });
    let painter = ui.painter().with_clip_rect(rect);
    match texture {
        Some(Ok((texture, uv))) => {
            let size = texture.size_vec2() * uv.size();
            let height = rect.height().min(rect.width());
            let kind = MediaKind::from_path(path);
            let fitted = if kind == Some(MediaKind::Audio) {
                egui::vec2(rect.width(), height * 0.5)
            } else {
                size * (rect.width() / size.x).min(height / size.y)
            };
            let radius = ui.visuals().menu_corner_radius.ne.saturating_sub(1);
            let mut column = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            column.shrink_clip_rect(rect);
            crate::media_preview::image_rounded(
                &column,
                texture.id(),
                egui::Rect::from_center_size(rect.center(), fitted),
                *uv,
                rect,
                egui::CornerRadius {
                    ne: radius,
                    se: radius,
                    ..Default::default()
                },
                kind.map_or(egui::Color32::WHITE, crate::thumbnail_view::thumbnail_tint),
            );
        }
        Some(Err(_)) => {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                crate::localization::Text::NoPreview.in_language(language),
                egui::FontId::proportional(crate::chrome::TEXT_MD),
                crate::chrome::MUTED,
            );
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::tests::{key, open_frame_at, panel_rect, picker_text};
    use crate::palette::{CommandPalette, OpenSources};
    use std::os::windows::process::CommandExt;
    use std::time::{Duration, Instant};

    #[test]
    fn preview_fits_images_in_a_square_and_fills_the_column_with_waveforms() {
        for (kind, dimensions, slot_size, expected) in [
            ("png", [40, 80], [108.0, 260.0], [54.0, 108.0]),
            ("png", [160, 100], [108.0, 260.0], [108.0, 67.5]),
            ("mp4", [160, 90], [108.0, 160.0], [108.0, 60.75]),
            ("png", [400, 40], [108.0, 160.0], [108.0, 10.8]),
            ("png", [400, 40], [100.0, 108.0], [100.0, 10.0]),
            ("png", [40, 80], [108.0, 60.0], [30.0, 60.0]),
            ("wav", [240, 80], [108.0, 160.0], [108.0, 54.0]),
            ("png", [100, 100], [108.0, 108.0], [108.0, 108.0]),
        ] {
            let context = crate::fonts::test_context();
            let texture = context.load_texture(
                "preview-height",
                egui::ColorImage::filled(dimensions, egui::Color32::WHITE),
                egui::TextureOptions::LINEAR,
            );
            let mut slot = egui::Rect::NOTHING;
            let output = context.run_ui(Default::default(), |ui| {
                let area =
                    ui.allocate_exact_size(egui::Vec2::from(slot_size), egui::Sense::hover());
                slot = area.0;
                paint(
                    ui,
                    Some(&PathBuf::from(format!("preview.{kind}"))),
                    Some(&Ok((
                        texture.clone(),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                    ))),
                    Some(area),
                );
            });
            let (bounds, clip) = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture.id() => {
                        Some((mesh.calc_bounds(), shape.clip_rect))
                    }
                    _ => None,
                })
                .expect("preview pixels");
            assert!((bounds.size() - egui::Vec2::from(expected)).length() < 0.01);
            assert!(slot.expand(0.01).contains_rect(bounds));
            assert!(slot.expand(0.01).contains_rect(clip));
            assert!(bounds.center().distance(slot.center()) < 0.01);
        }
    }

    #[test]
    fn picker_preview_tracks_selection_and_leaves_results_inside_small_windows() {
        for size in [
            egui::vec2(640.0, 480.0),
            egui::vec2(420.0, 260.0),
            egui::vec2(240.0, 180.0),
        ] {
            for density in [1.0, 1.25, 2.0] {
                let context = crate::fonts::test_context();
                context.enable_accesskit();
                context.global_style_mut(|style| {
                    crate::chrome::style(style);
                    style.animation_time = 0.0;
                    style.scroll_animation = egui::style::ScrollAnimation::none();
                });
                let mut palette = CommandPalette::default();
                palette.open_files(false);
                let files: Vec<_> = (0..40)
                    .map(|i| PathBuf::from(format!("{i:02}.png")))
                    .collect();
                let sources = OpenSources {
                    files: &files,
                    ..Default::default()
                };
                let frame = |palette: &mut CommandPalette, events| {
                    open_frame_at(&context, palette, sources, events, (size, 32.0, density))
                };
                for _ in 0..3 {
                    frame(&mut palette, vec![]);
                }
                for (index, file) in files.iter().enumerate() {
                    let events = if index == 0 {
                        vec![]
                    } else {
                        vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)]
                    };
                    let (output, choices) = frame(&mut palette, events);
                    assert!(choices.is_empty());
                    assert_eq!(palette.selected_path.as_ref(), Some(file));
                    let name = file.to_string_lossy();
                    let (text, clip) = picker_text(&output, &name).unwrap_or_else(|| {
                        panic!("selected row visible: {size:?}, density={density}, index={index}")
                    });
                    let row = egui::Rect::from_min_size(text.pos, text.galley.size());
                    assert!(clip.intersects(row));
                    assert!(row.bottom() <= size.y + 1.0 / density);
                    let tree = output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree");
                    let preview = tree.nodes.iter().find(|(_, node)| {
                        node.label() == Some(format!("Preview: {name}").as_str())
                    });
                    if size.x < 300.0 {
                        assert!(
                            preview.is_none(),
                            "keep the results usable below the minimum window size"
                        );
                        continue;
                    }
                    let bounds = preview
                        .expect("preview beside results")
                        .1
                        .bounds()
                        .expect("bounds");
                    let panel = panel_rect(&output, &context);
                    assert!(bounds.x0 as f32 >= row.right());
                    assert!((bounds.x1 as f32 - panel.right() + 1.0).abs() < 1.1);
                    assert!((bounds.y0 as f32 - panel.top() - 1.0).abs() < 1.1);
                    assert!((bounds.y1 as f32 - panel.bottom() + 1.0).abs() < 1.1);
                    assert!((bounds.width() - f64::from(crate::media_preview::SIZE.y)).abs() < 1.0);
                }
                // Filtering to nothing and entering command/folder modes removes the preview.
                for query in ["absent", ">"] {
                    palette.query = query.into();
                    let (output, _) = frame(&mut palette, vec![]);
                    assert!(
                        !output
                            .platform_output
                            .accesskit_update
                            .as_ref()
                            .expect("tree")
                            .nodes
                            .iter()
                            .any(|(_, node)| node
                                .label()
                                .is_some_and(|l| l.starts_with("Preview: ")))
                    );
                }
                palette.open_files(true);
                let (output, _) = frame(&mut palette, vec![]);
                assert!(
                    !output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .expect("tree")
                        .nodes
                        .iter()
                        .any(|(_, node)| node.label().is_some_and(|l| l.starts_with("Preview: ")))
                );
            }
        }
    }

    #[test]
    fn hovered_picker_preview_precedes_selection_and_leaving_restores_keyboard_target() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.enable_accesskit();
            context.global_style_mut(crate::chrome::style);
            let mut palette = CommandPalette::default();
            palette.open_files(false);
            let files: Vec<_> = ["first.png", "second.png", "third.png"]
                .map(PathBuf::from)
                .into();
            let sources = OpenSources {
                files: &files,
                ..Default::default()
            };
            let frame = |palette: &mut CommandPalette, events| {
                open_frame_at(
                    &context,
                    palette,
                    sources,
                    events,
                    (egui::vec2(640.0, 480.0), 32.0, density),
                )
            };
            frame(&mut palette, vec![]);
            frame(&mut palette, vec![]);
            let (output, _) = frame(&mut palette, vec![]);
            let bounds = output
                .platform_output
                .accesskit_update
                .expect("tree")
                .nodes
                .into_iter()
                .find(|(_, node)| node.label() == Some("third.png"))
                .expect("third row")
                .1
                .bounds()
                .expect("bounds");
            let pos = egui::pos2(
                (bounds.x0 + bounds.x1) as f32 * 0.5,
                (bounds.y0 + bounds.y1) as f32 * 0.5,
            );
            let has_preview = |output: &egui::FullOutput, path: &str| {
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(format!("Preview: {path}").as_str()))
            };
            let (hover, choices) = frame(&mut palette, vec![egui::Event::PointerMoved(pos)]);
            assert!(choices.is_empty());
            assert!(has_preview(&hover, "third.png"));
            assert_eq!(palette.selected_path.as_ref(), Some(&files[0]));
            let (keyboard, _) = frame(
                &mut palette,
                vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)],
            );
            assert!(has_preview(&keyboard, "third.png"));
            assert_eq!(palette.selected_path.as_ref(), Some(&files[1]));
            let (leave, _) = frame(&mut palette, vec![egui::Event::PointerGone]);
            assert!(has_preview(&leave, "second.png"));
            let (_, choices) = frame(
                &mut palette,
                vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
            );
            assert!(
                matches!(choices.as_slice(), [crate::palette::Choice::Open(crate::menu::RecentAction::Open(path, _, _))] if path == &files[1])
            );
        }
    }

    #[test]
    fn picker_preview_decodes_media_wakes_ui_and_rejects_replaced_or_closed_results() {
        let Some(root) = crate::tests::isolated_test_root(
            "palette::preview::tests::picker_preview_decodes_media_wakes_ui_and_rejects_replaced_or_closed_results",
        ) else {
            return;
        };
        let files = [
            root.join("image.png"),
            root.join("video.mp4"),
            root.join("audio.wav"),
        ];
        let ffmpeg =
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("FFmpeg")).join("bin/ffmpeg.exe");
        let output = std::process::Command::new(ffmpeg)
            .creation_flags(0x08000000)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=60x80:r=10",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=48000",
                "-map",
                "0:v",
                "-frames:v",
                "1",
            ])
            .arg(&files[0])
            .args(["-map", "0:v", "-t", "0.5", "-c:v", "mpeg4"])
            .arg(&files[1])
            .args(["-map", "1:a", "-t", "0.5", "-c:a", "pcm_s16le"])
            .arg(&files[2])
            .output()
            .expect("generate owned media");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let original: Vec<_> = files
            .iter()
            .map(|p| std::fs::read(p).expect("source"))
            .collect();
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut app = crate::WindowApplication::new_with_preview_cache(
            None,
            Box::new(move |event| {
                let _ = sender.send(event);
            }),
            PreviewCache::new(root.join("cache")).expect("cache"),
        )
        .expect("app");
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        app.recent_paths = files.to_vec();
        app.palette.open_files(false);
        app.palette_open = true;
        let frame = |app: &mut crate::Application<_>, events| {
            let mut actions = Vec::new();
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(640.0, 480.0),
                    )),
                    events,
                    ..Default::default()
                },
                |_| app.draw_command_palette(&context, 32.0, &mut actions),
            );
            assert!(actions.is_empty(), "preview cannot open or seek media");
            output
        };
        let tabs = app.tabs.tabs().len();
        for (index, path) in files.iter().enumerate() {
            frame(
                &mut app,
                if index == 0 {
                    vec![]
                } else {
                    vec![key(egui::Key::ArrowDown, egui::Modifiers::NONE)]
                },
            );
            assert_eq!(
                app.palette.preview.as_ref().expect("preview").path.as_ref(),
                Some(path)
            );
            let deadline = Instant::now() + Duration::from_secs(15);
            while app
                .palette
                .preview
                .as_ref()
                .expect("preview")
                .texture
                .is_none()
            {
                let event = receiver
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("worker wakes idle UI");
                app.handle_app_event(event);
            }
            let preview = app.palette.preview.as_ref().expect("preview");
            let texture = preview
                .texture
                .as_ref()
                .expect("completed")
                .as_ref()
                .expect("decoded")
                .0
                .id();
            let generation = preview.generation;
            let output = frame(&mut app, vec![]);
            let bounds = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture => {
                        Some(mesh.calc_bounds())
                    }
                    _ => None,
                })
                .expect("decoded preview");
            if index == 1 {
                assert!(
                    (bounds.height() - crate::media_preview::SIZE.y).abs() <= 1.0,
                    "{bounds:?}"
                );
                assert!((bounds.aspect_ratio() - 0.75).abs() < 0.02, "{bounds:?}");
            }
            assert_eq!(
                app.palette.preview.as_ref().expect("preview").generation,
                generation
            );
            assert!(app.path.is_none() && app.session.is_none());
            assert_eq!(app.tabs.tabs().len(), tabs);
            assert!(!app.palette.preview.as_mut().expect("preview").accept(
                &context,
                path,
                generation.wrapping_sub(1),
                Err("stale".into())
            ));
            assert!(!app.palette.preview.as_mut().expect("preview").accept(
                &context,
                &root.join("replaced.png"),
                generation,
                Err("wrong source".into())
            ));
        }
        let preview = app.palette.preview.as_mut().expect("preview");
        let generation = preview.generation;
        assert!(preview.accept(&context, &files[2], generation, Err("decode failed".into())));
        for _ in 0..3 {
            let output = frame(&mut app, vec![]);
            assert!(picker_text(&output, "No preview").is_some());
            assert_eq!(
                app.palette.preview.as_ref().expect("preview").generation,
                generation,
                "failed previews do not retry on every frame"
            );
        }
        let preview = app.palette.preview.as_ref().expect("preview");
        let generation = preview.generation;
        let old = preview.path.clone().expect("path");
        app.cancel_command_overlay();
        let preview = app.palette.preview.as_mut().expect("preview");
        assert!(preview.path.is_none() && preview.texture.is_none());
        assert!(!preview.accept(&context, &old, generation, Err("late".into())));
        app.palette.open_files(false);
        frame(&mut app, vec![]);
        let generation = app.palette.preview.as_ref().expect("preview").generation;
        app.palette.query = ">".into();
        frame(&mut app, vec![]);
        assert!(
            app.palette
                .preview
                .as_ref()
                .expect("preview")
                .path
                .is_none()
        );
        assert_ne!(
            app.palette.preview.as_ref().expect("preview").generation,
            generation
        );
        for (path, bytes) in files.iter().zip(original) {
            assert_eq!(std::fs::read(path).expect("unchanged source"), bytes);
        }
    }

    #[test]
    fn japanese_picker_preview_keeps_unicode_path_and_unavailable_geometry() {
        for density in [1.0, 1.25, 2.0] {
            for size in [egui::vec2(640.0, 480.0), egui::vec2(240.0, 180.0)] {
                let context = crate::localization::test_ui::japanese_context(density);
                let path = PathBuf::from("\u{65e5}\u{672c}\u{8a9e}{original}.png");
                let render = |failed: bool| {
                    context.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                            ..Default::default()
                        },
                        |ui| {
                            ui.set_width(size.x - 135.0);
                            ui.set_min_height(120.0);
                            let slot = Some(reserve(ui, 109.0));
                            paint(
                                ui,
                                Some(&path),
                                failed.then_some(&Err("decoder detail".into())),
                                slot,
                            );
                        },
                    )
                };
                render(false);
                let output = render(true);
                assert_eq!(output.pixels_per_point, density);
                let label = towavue_core::localization::formatted::file_preview(
                    crate::localization::Language::Japanese,
                    &path.display().to_string(),
                );
                let node = output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .expect("tree")
                    .nodes
                    .iter()
                    .find(|(_, node)| node.label() == Some(&label))
                    .expect("localized path");
                let bounds = node.1.bounds().expect("bounds");
                assert!(bounds.x1 <= f64::from(size.x) && bounds.y1 <= f64::from(size.y));
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text()==crate::localization::Text::NoPreview.in_language(crate::localization::Language::Japanese) && !text.galley.elided)));
            }
        }
    }
}
