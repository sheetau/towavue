use crate::localization::Text;
use crate::*;
use towavue_core::localization::formatted;

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Selection,
    File,
    Display,
    Playback,
    Document,
    Folder,
    Modified,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Action {
    ResetCanvas,
    Command(CommandId),
    Rate,
    Palette(&'static str),
}

pub(super) struct Field {
    group: Group,
    pub text: String,
    pub help: String,
    pub action: Option<Action>,
}

#[derive(Default)]
pub(super) struct StatusInfo {
    pub fields: Vec<Field>,
    pub image_position: Option<String>,
    folder_help: String,
}

impl StatusInfo {
    fn push(&mut self, group: Group, compact: impl Into<String>, help: impl Into<String>) {
        self.fields.push(Field {
            group,
            text: compact.into(),
            help: help.into(),
            action: None,
        });
    }

    fn action(&mut self, action: Action) {
        self.fields.last_mut().expect("status field").action = Some(action);
    }

    pub fn folder_tooltip(&self) -> &str {
        &self.folder_help
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    #[cfg(test)]
    pub(super) fn status_details(&self) -> Vec<String> {
        self.status_info()
            .fields
            .into_iter()
            .map(|field| field.text)
            .collect()
    }

    /// Compact fields and their individual explanations share the same cached snapshot.
    /// Drawing performs no filesystem work, including during image handoff.
    pub(super) fn status_info(&self) -> StatusInfo {
        let language = self.language();
        let mut details = StatusInfo::default();
        let reference = self.reference_active();
        let selection = if reference {
            self.reference.selection_status(language)
        } else {
            self.visual_selection_status()
        };
        if let Some(selection) = selection {
            details.push(Group::Selection, &selection, &selection);
            details.action(Action::Palette("selection"));
        }
        if reference && self.reference.len() > 0 {
            details.push(
                Group::Display,
                self.reference.canvas_label(),
                Text::CommandResetReferenceTransform.in_language(language),
            );
            details.action(Action::ResetCanvas);
        }
        let held = self.image_handoff.as_ref();
        let image = held.map(|held| &held.image).or(self.image.as_ref());
        let file = held.map_or_else(
            || self.status_file_details.get(self.status_file_source()),
            |held| held.file_details.as_ref(),
        );
        if (reference && self.reference.len() > 0)
            || matches!(self.media_kind, Some(MediaKind::Image | MediaKind::Video))
        {
            let zoom = if reference {
                ZoomMode::Custom(
                    self.reference.zoom()
                        * self
                            .ui_context
                            .as_ref()
                            .map_or(1., egui::Context::pixels_per_point),
                )
            } else {
                held.map_or(self.image_view.zoom, |held| held.view.zoom)
            };
            let (short, help) = match zoom {
                ZoomMode::Fit => (
                    Text::StatusFit.in_language(language).into(),
                    Text::StatusFitHelp.in_language(language).into(),
                ),
                ZoomMode::Cover => (
                    Text::StatusCover.in_language(language).into(),
                    Text::StatusCoverHelp.in_language(language).into(),
                ),
                ZoomMode::Actual => (
                    "100%".into(),
                    Text::StatusActualZoom.in_language(language).into(),
                ),
                ZoomMode::Custom(scale) => {
                    let value = format!("{:.*}%", if scale < 0.1 { 2 } else { 0 }, scale * 100.0);
                    (value.clone(), formatted::status_zoom(language, &value))
                }
            };
            let reduction = if self.high_quality_minification {
                Text::StatusHighQualityReduction.in_language(language)
            } else {
                Text::StatusFastReduction.in_language(language)
            };
            details.push(
                Group::Display,
                short,
                formatted::status_reduction(language, &help, reduction),
            );
            details.action(Action::Command(if zoom == ZoomMode::Fit {
                CommandId::CoverWindow
            } else {
                CommandId::FitToWindow
            }));
        }
        if image.is_some_and(|image| image.decoded.is_animated()) {
            details.push(
                Group::Playback,
                "1.00\u{00d7}",
                Text::StatusAnimationSpeed.in_language(language),
            );
        } else if image.is_none() && self.session.is_some() {
            let value = if self.held_speed.is_some() {
                Text::StatusHeldSpeed.in_language(language).into()
            } else {
                format!("{:.2}\u{00d7}", self.preview_rate())
            };
            details.push(
                Group::Playback,
                &value,
                formatted::status_speed(language, &value),
            );
            details.action(Action::Rate);
        }
        if self
            .tabs
            .active()
            .is_some_and(|tab| self.edits.get(&tab.id).is_some_and(EditHistory::is_dirty))
        {
            details.push(
                Group::Document,
                Text::StatusUnsaved.in_language(language),
                Text::StatusUnsavedHelp.in_language(language),
            );
        }
        let format_field = details.fields.len();
        if let Some(extension) = self
            .displayed_image_path()
            .and_then(|path| path.extension())
            .and_then(|extension| extension.to_str())
        {
            let value = extension.to_uppercase();
            details.push(Group::File, &value, &value);
        } else if self.current_document_untitled() {
            details.push(
                Group::Document,
                "PNG",
                Text::StatusPasted.in_language(language),
            );
        } else if let Some(image) = image {
            let value = image.decoded.format.to_uppercase();
            details.push(Group::File, &value, &value);
        }
        let dimensions = if reference {
            self.reference.canvas_size()
        } else if let Some(held) = held {
            Some(held.dimensions())
        } else if let Some(image) = image {
            Some(image.held_edit_view.map_or_else(
                || self.visual_transform(image.dimensions()).dimensions(),
                image_handoff::ImageEditView::dimensions,
            ))
        } else {
            self.session
                .as_ref()
                .and_then(PlaybackSession::video_geometry)
                .map(|(width, height, _)| self.visual_transform((width, height)).dimensions())
        };
        if let Some((width, height)) = dimensions {
            let value = format!("{width}\u{00d7}{height}");
            details.push(
                Group::File,
                &value,
                if reference {
                    format!(
                        "{} · {value}",
                        Text::ReferenceCanvasSize.in_language(language)
                    )
                } else {
                    formatted::status_pixels(language, &value)
                },
            );
        }
        if details.fields.len() > format_field
            && matches!(self.media_kind, Some(MediaKind::Image | MediaKind::Video))
        {
            details.fields[format_field].action = Some(Action::Palette("resize / resample"));
        }
        if dimensions.is_some() && details.fields.len() == format_field + 2 {
            let dimensions = details.fields.pop().expect("dimensions field");
            let format = &mut details.fields[format_field];
            format.text.push(' ');
            format.text.push_str(&dimensions.text);
            format.help.push_str(" · ");
            format.help.push_str(&dimensions.help);
        }
        if let Some(file) = file {
            let value = format_size(file.bytes);
            details.push(Group::File, &value, &value);
            if self.media_kind == Some(MediaKind::Video) {
                details.action(Action::Palette("export quality"));
            }
        }
        if self.media_kind == Some(MediaKind::Video)
            && let Some(fps) = self
                .session
                .as_ref()
                .and_then(PlaybackSession::source_video_frame_rate)
        {
            let value = frame_rate_text(fps);
            details.push(
                Group::File,
                &value,
                formatted::source_frame_rate(language, &value),
            );
        }
        if self.media_kind == Some(MediaKind::Image)
            && self.reading_mode
            && self.reading_drag.is_none()
        {
            let value = self.reading_status();
            details.push(Group::Display, &value, &value);
        }
        if let Some(path) = self.displayed_image_path()
            && let Some(snapshot) = &self.folder_snapshot
        {
            let position = if self.reading_mode && self.media_kind == Some(MediaKind::Image) {
                let mut count = 0;
                let mut position = None;
                for item in snapshot.items_of_kind(MediaKind::Image) {
                    if Some(&item.path) == self.reading_focus_path() {
                        position = Some(count);
                    }
                    count += 1;
                }
                position.map(|index| (index, count))
            } else {
                snapshot
                    .item_index(path)
                    .map(|index| (index, snapshot.items.len()))
            };
            if let Some((index, count)) = position {
                let value = format!("{} / {}", index + 1, count);
                let kind = if self.reading_mode && self.media_kind == Some(MediaKind::Image) {
                    Text::Image.in_language(language)
                } else {
                    Text::StatusItem.in_language(language)
                };
                details.push(
                    Group::Folder,
                    &value,
                    format!(
                        "{kind} {value} · {}",
                        snapshot_source(language, snapshot.source)
                    ),
                );
                details.action(Action::Command(CommandId::ToggleFolderView));
                if self.media_kind == Some(MediaKind::Image) && !self.animation_timeline_visible() {
                    details.image_position = Some(if self.reading_mode {
                        let range = self.reading_settings.spread(index, count);
                        if range.len() > 1 {
                            format!("{}-{} / {count}", range.start + 1, range.end)
                        } else {
                            value.clone()
                        }
                    } else {
                        value.clone()
                    });
                }
            }
        }
        if reference || image.is_some() {
            if let Some(image) = image.filter(|image| image.decoded.is_animated()) {
                let value = formatted::status_frames(language, image.decoded.frames.len());
                details.push(
                    Group::Playback,
                    &value,
                    formatted::status_animation_frames(language, image.decoded.frames.len()),
                );
                details.action(Action::Command(CommandId::ToggleTimeline));
            }
            let (short, help) = if self.nearest_images {
                (
                    Text::Nearest.in_language(language),
                    Text::StatusNearestHelp.in_language(language),
                )
            } else {
                (
                    Text::StatusSmooth.in_language(language),
                    Text::StatusSmoothHelp.in_language(language),
                )
            };
            details.push(Group::Display, short, help);
            details.action(Action::Command(CommandId::ToggleImageInterpolation));
        } else if self.session.is_some() {
            let edit = self.edit_state();
            if edit.trim_start.is_some() || edit.trim_end.is_some() {
                details.push(
                    Group::Document,
                    Text::StatusTrim.in_language(language),
                    Text::StatusTrimHelp.in_language(language),
                );
            }
        }
        if let Some(modified) = file.and_then(|file| file.modified_local.as_ref()) {
            details.push(
                Group::Modified,
                modified,
                format!("{}: {modified}", Text::StatusModified.in_language(language)),
            );
        }
        if details.image_position.is_some()
            && let Some(index) = details.fields.iter().position(|f| f.group == Group::Folder)
        {
            details.folder_help = details.fields.remove(index).help;
        }
        details.fields.sort_by_key(|field| match field.group {
            Group::Selection => -1,
            Group::Display => 0,
            Group::Playback => 1,
            Group::Document => 2,
            Group::File => 3,
            Group::Folder => 4,
            Group::Modified => 5,
        });
        details
    }
}

fn frame_rate_text(fps: f64) -> String {
    // Very sparse streams must not round down to an impossible zero FPS.
    let number = if fps < 0.001 {
        fps.to_string()
    } else {
        format!("{fps:.3}")
    };
    format!("{} fps", number.trim_end_matches('0').trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_position_moves_left_and_reading_reports_the_complete_spread() {
        let Some(root) = crate::tests::isolated_test_root(
            "status_info::tests::image_position_moves_left_and_reading_reports_the_complete_spread",
        ) else {
            return;
        };
        let mut app = Application::new(None, (|_| {}) as fn(AppEvent)).expect("app");
        let paths: Vec<_> = (0..6)
            .map(|index| root.join(format!("{index}.png")))
            .collect();
        app.path = Some(paths[1].clone());
        app.media_kind = Some(MediaKind::Image);
        app.folder_snapshot = Some(towavue_core::FolderSnapshot {
            folder_path: root,
            folder_identity: towavue_core::ShellIdentity::new(vec![]),
            items: paths
                .iter()
                .enumerate()
                .map(|(index, path)| towavue_core::FolderMediaItem {
                    path: path.clone(),
                    kind: MediaKind::Image,
                    identity: towavue_core::ShellIdentity::new(vec![index as u8]),
                })
                .collect(),
            sort_columns: vec![],
            source: towavue_core::FolderSnapshotSource::NaturalNameFallback,
            generation: 1,
            captured_at: std::time::SystemTime::now(),
        });
        let info = app.status_info();
        assert_eq!(info.image_position.as_deref(), Some("2 / 6"));
        assert!(!info.fields.iter().any(|field| field.text == "2 / 6"));
        assert!(info.folder_tooltip().contains("2 / 6"));
        assert!(!info.folder_tooltip().contains('\u{2022}'));
        app.reading_mode = true;
        app.reading_settings.first_page_count = 1;
        app.reading_settings.page_count = 3;
        for reversed in [false, true] {
            app.reading_settings.reversed = reversed;
            assert_eq!(app.status_info().image_position.as_deref(), Some("2-4 / 6"));
        }
        app.reading_mode = false;
        let context = fonts::test_context();
        let frame = towavue_runtime_windows::DecodedImageFrame {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            delay: Duration::from_millis(100),
        };
        app.image = Some(
            ImagePresentation::from_named_frame(
                &context,
                "animation",
                Arc::new(DecodedImage {
                    animation_plays: 0,
                    format: "png",
                    frames: vec![frame.clone(), frame],
                }),
                0,
                egui::TextureOptions::LINEAR,
            )
            .expect("image"),
        );
        app.timeline_open = true;
        let info = app.status_info();
        assert!(info.image_position.is_none());
        assert!(info.fields.iter().any(|field| field.text == "2 / 6"));
        assert!(
            info.fields
                .iter()
                .any(|field| field.text == "PNG 1\u{00d7}1")
        );
    }

    #[test]
    fn source_frame_rate_keeps_useful_fractional_precision() {
        for (fps, expected) in [
            (60.0, "60 fps"),
            (30000.0 / 1001.0, "29.97 fps"),
            (24000.0 / 1001.0, "23.976 fps"),
            (0.5, "0.5 fps"),
            (0.0001, "0.0001 fps"),
        ] {
            assert_eq!(super::frame_rate_text(fps), expected);
        }
    }
}
