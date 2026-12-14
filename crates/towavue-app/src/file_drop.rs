use super::*;
use crate::localization::Text;
use egui::{Context, Rect, pos2, vec2};

#[derive(Default)]
pub(super) struct State {
    pub hovering: bool,
    pub pointer: DragPointer,
    pub position: Option<(i32, i32)>,
    pub media: HoverMedia,
    pub batch: Option<Insertion>,
    incoming: Vec<PathBuf>,
    queued: std::collections::VecDeque<(DropTarget, Insertion)>,
    pub folder: Option<FolderDrop>,
}

#[derive(Default)]
pub(super) struct HoverMedia {
    images: usize,
    videos: usize,
    audio: usize,
}

impl HoverMedia {
    // Native hover events arrive once per item. Inspect directory attributes
    // here so repainting the hover summary never queries the filesystem.
    pub fn observe(&mut self, path: &Path) -> bool {
        let Some(kind) = MediaKind::from_path(path) else {
            return false;
        };
        if path.is_dir() {
            return false;
        }
        match kind {
            MediaKind::Image => self.images += 1,
            MediaKind::Video => self.videos += 1,
            MediaKind::Audio => self.audio += 1,
        }
        true
    }

    fn summary(&self, language: localization::Language, group: bool) -> String {
        let mut parts = Vec::new();
        for (label, count) in [
            (Text::GalleryImages, self.images),
            (Text::GalleryVideos, self.videos),
            (Text::GalleryAudio, self.audio),
        ] {
            if count > 0 {
                let mut part = format!("{} {count}", label.in_language(language));
                if label == Text::GalleryImages && count > 1 && group {
                    part.push(' ');
                    part.push_str(Text::DropGuideGroup.in_language(language));
                }
                parts.push(part);
            }
        }
        parts.join(" · ")
    }
}

enum DropTarget {
    Path(PathBuf),
    Images(Vec<PathBuf>),
}

// Keep an identity-based gap for a whole native multi-file drop, including
// asynchronous folders. Reused tabs stay in place; new tabs retain drop order.
#[derive(Clone)]
pub(super) struct Insertion {
    before: Vec<TabId>,
}

impl Insertion {
    pub fn place_new(&self, tabs: &mut towavue_core::TabSet, previous: &[TabId]) {
        let added: Vec<_> = tabs.tab_ids().filter(|id| !previous.contains(id)).collect();
        for id in added {
            let gap = self
                .before
                .iter()
                .find_map(|anchor| tabs.tab_ids().position(|tab| tab == *anchor))
                .unwrap_or_else(|| tabs.tab_ids().count());
            tabs.reorder(id, gap);
        }
    }
}

pub(super) struct FolderDrop {
    pub generation: u64,
    pub insertion: Insertion,
}

impl State {
    pub fn take_folder(&mut self, generation: u64) -> Option<Insertion> {
        let folder = self.folder.take()?;
        if folder.generation != generation {
            self.queued.clear();
            return None;
        }
        Some(folder.insertion)
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn update_dropped_image_paths(&mut self, source: &Path, target: Option<&Path>) {
        let update = |snapshot: &mut FolderSnapshot| {
            if !snapshot.is_image_selection() {
                return false;
            }
            let Some(index) = snapshot.item_index(source) else {
                return false;
            };
            if let Some(target) = target {
                snapshot.items[index].path = target.to_owned();
            } else {
                snapshot.items.remove(index);
            }
            snapshot.generation = snapshot.generation.wrapping_add(1);
            true
        };
        for saved in self.retained_images.values_mut() {
            if saved.folder_snapshot.as_mut().is_some_and(&update) && saved.reading_mode {
                saved.reading_pages.clear();
                saved.resume_loading = true;
            }
        }
        if self.folder_snapshot.as_mut().is_some_and(update)
            && self.reading_mode
            && !self.current_source_deleted()
        {
            self.rebuild_reading_pages();
        }
    }

    pub(super) fn prune_dropped_images(&mut self) -> bool {
        let Some(snapshot) = self
            .folder_snapshot
            .as_mut()
            .filter(|s| s.is_image_selection())
        else {
            return false;
        };
        let before = snapshot.items.len();
        snapshot
            .items
            .retain(|item| Some(&item.path) == self.path.as_ref() || item.path.is_file());
        if before != snapshot.items.len() {
            snapshot.generation = snapshot.generation.wrapping_add(1);
            self.request_redraw();
            return true;
        }
        false
    }

    pub(super) fn can_drag_filmstrip_file(&self, path: &Path, generation: u64) -> bool {
        self.filmstrip_open
            && !self.exit_requested
            && !(self.current_source_deleted() && self.path.as_deref() == Some(path))
            && !self.modal_input_blocked()
            && !self.palette_open
            && !self
                .ui_context
                .as_ref()
                .is_some_and(egui::Popup::is_any_open)
            && self.folder_snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.generation == generation
                    && snapshot.items.iter().any(|item| item.path == path)
            })
    }

    pub(super) fn can_drag_gallery_file(&self, path: &Path, revision: u64) -> bool {
        self.tabs
            .gallery()
            .is_some_and(|id| self.tabs.active_id() == Some(id))
            && !self.exit_requested
            && !self.modal_input_blocked()
            && !self.palette_open
            && !self
                .ui_context
                .as_ref()
                .is_some_and(egui::Popup::is_any_open)
            && MediaKind::from_path(path).is_some()
            && self.gallery_listing.contains(
                path,
                revision,
                &self.gallery_search,
                self.gallery_filter,
            )
            && self.gallery_has_path(path)
    }

    pub(super) fn drag_file(&mut self, path: &Path) {
        let Some(target) = &self.native_file_drop else {
            return;
        };
        let notify = Arc::clone(&self.notify);
        if let Err(error) =
            target.drag_file(path, move |error| notify(AppEvent::FileDragFinished(error)))
        {
            self.set_status(error.to_string());
        }
        // OLE will consume the button-up (also on Escape). Release the egui button
        // off the widgets so cancellation cannot activate a card or leave a grab.
        if let Some(context) = &self.ui_context {
            context.stop_dragging();
        }
        if let Some(state) = self.ui_state.as_mut() {
            let input = state.egui_input_mut();
            input.events.push(egui::Event::PointerButton {
                pos: pos2(-1.0, -1.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: input.modifiers,
            });
            input.events.push(egui::Event::PointerGone);
        }
        self.refresh_pointer_position();
        self.request_redraw();
    }

    pub(super) fn drop_label(&self, path: &Path) -> Text {
        if subtitles::supported(path) {
            return Text::DropSubtitle;
        }
        match MediaKind::from_path(path) {
            Some(MediaKind::Audio) => {
                let Some(folder) = path.parent() else {
                    return Text::DropOpen;
                };
                if self.dirty_audio_folder(folder) {
                    return Text::DropNewTab;
                }
                for tab in self.tabs.tabs() {
                    if matches!(&tab.target, TabTarget::AudioFolder { folder: open, .. } if open == folder)
                    {
                        return if tab.target.current_path() == Some(path)
                            && self.tabs.active_id() != Some(tab.id)
                        {
                            Text::DropSwitchTab
                        } else {
                            Text::DropExistingTab
                        };
                    }
                }
                Text::DropNewTab
            }
            Some(_) => Text::DropNewTab,
            None => Text::DropOpen,
        }
    }

    pub(super) fn sync_file_drop_policy(&self) {
        if let Some(target) = &self.native_file_drop {
            target.set_policy(
                self.modal_input_blocked(),
                self.media_kind == Some(MediaKind::Video),
                self.language(),
            );
        }
    }

    pub(super) fn enqueue_dropped_path(&mut self, path: PathBuf) {
        self.file_drop.hovering = false;
        if self.modal_input_blocked() {
            self.open_dropped_path(path); // Keep the existing guarded status.
            return;
        }
        let insertion = self.file_drop.batch.clone().unwrap_or_else(|| {
            let ids: Vec<_> = self.tabs.tab_ids().collect();
            let gap = self
                .ui_context
                .as_ref()
                .filter(|_| !self.fullscreen)
                .and_then(|context| {
                    let point = self
                        .file_drop
                        .position
                        .or_else(|| self.window.as_ref().and_then(cursor_position_in_window))
                        .map(|(x, y)| pos2(x as f32, y as f32) / context.pixels_per_point())
                        .or_else(|| context.input(|input| input.pointer.hover_pos()))?;
                    tab_drag::incoming_gap(context, &ids, point)
                })
                .unwrap_or(ids.len());
            Insertion {
                before: ids.into_iter().skip(gap).collect(),
            }
        });
        self.file_drop.batch = Some(insertion.clone());
        if self.groups_dropped_images() {
            self.file_drop.incoming.push(path);
        } else {
            self.file_drop
                .queued
                .push_back((DropTarget::Path(path), insertion));
            self.process_dropped_paths();
        }
        self.request_redraw();
    }

    // winit delivers one DroppedFile event per path. Seal the batch before
    // painting or accepting a new drag, independently of pending folder jobs.
    pub(super) fn seal_dropped_paths(&mut self) {
        let Some(insertion) = self.file_drop.batch.take() else {
            return;
        };
        let paths = std::mem::take(&mut self.file_drop.incoming);
        let mut images = Vec::new();
        let mut others = Vec::new();
        let mut first_image = 0;
        for path in paths {
            if MediaKind::from_path(&path) == Some(MediaKind::Image) && path.is_file() {
                if images.is_empty() {
                    first_image = others.len();
                }
                images.push(path);
            } else {
                others.push(DropTarget::Path(path));
            }
        }
        let target = match images.len() {
            0 => None,
            1 => images.pop().map(DropTarget::Path),
            _ => Some(DropTarget::Images(images)),
        };
        if let Some(target) = target {
            others.insert(first_image, target);
        }
        self.file_drop
            .queued
            .extend(others.into_iter().map(|target| (target, insertion.clone())));
    }

    fn open_dropped_images(&mut self, paths: Vec<PathBuf>) {
        let mut seen = std::collections::HashSet::new();
        let items: Vec<_> = paths
            .into_iter()
            .filter_map(|path| canonical_shell_path(&path).ok())
            .filter(|path| seen.insert(path.clone()))
            .map(|path| towavue_core::FolderMediaItem {
                identity: towavue_core::ShellIdentity::new(
                    path.as_os_str().as_encoded_bytes().to_vec(),
                ),
                path,
                kind: MediaKind::Image,
            })
            .collect();
        let Some(first) = items.first().map(|item| item.path.clone()) else {
            return;
        };
        if items.len() == 1 {
            self.open_dropped_path(first);
            return;
        }
        self.prepare_file_drop();
        self.open_viewed(first.clone(), true);
        if self.path.as_deref() != Some(&first) {
            return;
        }
        let generation = self.folder_order.request(None);
        self.pending_folder = None;
        self.folder_snapshot = None;
        self.apply_folder_snapshot(FolderSnapshot {
            folder_identity: towavue_core::ShellIdentity::new(Vec::new()),
            folder_path: first.parent().unwrap_or(Path::new("")).to_owned(),
            items,
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::DroppedImages,
            generation,
            captured_at: std::time::SystemTime::now(),
        });
    }

    pub(super) fn process_dropped_paths(&mut self) {
        if let Some(folder) = &self.file_drop.folder {
            if self
                .pending_folder
                .as_ref()
                .is_some_and(|(generation, _)| *generation == folder.generation)
            {
                return;
            }
            // A newer explicit request superseded this folder open.
            self.file_drop.folder = None;
            self.file_drop.queued.clear();
        }
        while let Some((target, insertion)) = self.file_drop.queued.pop_front() {
            if self.exit_requested {
                self.file_drop.queued.clear();
                return;
            }
            if self.modal_input_blocked() {
                self.file_drop.queued.clear();
                self.set_status(
                    Text::CloseDialogBeforeDrop
                        .in_language(self.language())
                        .into(),
                );
                return;
            }
            let previous: Vec<_> = self.tabs.tab_ids().collect();
            let path = match target {
                DropTarget::Images(images) => {
                    self.open_dropped_images(images);
                    insertion.place_new(&mut self.tabs, &previous);
                    continue;
                }
                DropTarget::Path(path) => path,
            };
            let folder = path.is_dir();
            self.open_dropped_path(path);
            if folder && let Some((generation, FolderIntent::Open)) = self.pending_folder {
                self.file_drop.folder = Some(FolderDrop {
                    generation,
                    insertion,
                });
                return;
            }
            insertion.place_new(&mut self.tabs, &previous);
        }
    }
}

#[derive(Default)]
pub(super) enum DragPointer {
    #[default]
    Normal,
    Local(Option<egui::Pos2>),
}

impl DragPointer {
    /// OLE owns pointer motion during an outgoing drag. Route the refreshed
    /// client position only to the tab strip, leaving releases in the input
    /// stream so the source can clear its grab. Recompute on every frame.
    pub fn route(&mut self, input: &mut egui::RawInput, local: bool) {
        if !local {
            *self = Self::Normal;
            return;
        }
        let mut clear_hover = !self.is_local();
        let mut point = None;
        input.events.retain(|event| match event {
            egui::Event::PointerMoved(pos) => {
                point = Some(*pos);
                false
            }
            egui::Event::PointerGone => {
                point = None;
                false
            }
            egui::Event::PointerButton { .. } => {
                clear_hover = true;
                true
            }
            _ => true,
        });
        if clear_hover {
            input.events.push(egui::Event::PointerGone);
        }
        // Only clear this frame's copy. A hovered file would both paint a
        // second tooltip over the Shell description and force egui to repaint
        // continuously. Native DragOver already requests redraws.
        *self = Self::Local(point.filter(|_| !input.hovered_files.is_empty()));
        input.hovered_files.clear();
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local(_))
    }

    pub fn insertion_pointer(&self, context: &Context, blocked: bool) -> Option<egui::Pos2> {
        if blocked {
            return None;
        }
        if let Self::Local(point) = self {
            return *point;
        }
        context.input(|input| {
            input
                .raw
                .hovered_files
                .iter()
                .any(|file| {
                    file.path
                        .as_deref()
                        .is_none_or(|path| !subtitles::supported(path))
                })
                .then(|| input.pointer.hover_pos())
                .flatten()
        })
    }
}

pub(super) fn draw(context: &Context, blocked: bool, video: bool, media: &HoverMedia, group: bool) {
    if !context.input(|input| !input.raw.hovered_files.is_empty()) {
        return;
    }
    // OLE may not send ordinary cursor-move events while it owns capture.
    // Refresh native position on these hover-only frames; no idle polling.
    context.request_repaint_after(Duration::from_millis(16));
    let viewport = context.content_rect();
    let pointer = context
        .input(|input| input.pointer.hover_pos())
        .unwrap_or(viewport.center());
    let painter = context
        .layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            egui::Id::new("external-file-drop"),
        ))
        .with_clip_rect(viewport);
    let subtitle = context.input(|input| {
        input
            .raw
            .hovered_files
            .iter()
            .any(|file| file.path.as_deref().is_some_and(subtitles::supported))
    });
    let label = if blocked {
        Text::DropGuideBlocked
    } else if subtitle {
        if video {
            Text::DropGuideSubtitle
        } else {
            Text::SubtitleVideoRequired
        }
    } else {
        Text::DropGuideOpen
    }
    .in_language(localization::language(context));
    let language = localization::language(context);
    let summary = if blocked {
        String::new()
    } else {
        media.summary(language, group)
    };
    let feedback = match (blocked || subtitle, summary.is_empty()) {
        (true, false) => format!("{label} · {summary}"),
        (true, true) => label.to_owned(),
        (false, _) => summary,
    };
    let mut notice = Rect::from_min_size(pointer, egui::Vec2::ZERO);
    if !feedback.is_empty() {
        let color = context.global_style().visuals.text_color();
        let text = painter.layout(
            feedback.clone(),
            egui::FontId::proportional(crate::hover_help::TEXT_SIZE),
            color,
            (viewport.width() - 16.0).max(1.0),
        );
        let gap = 12.0 + 10.0 / context.pixels_per_point();
        let x = if pointer.x + gap + text.size().x + 4.0 <= viewport.right() {
            pointer.x + gap
        } else {
            pointer.x - gap - text.size().x
        };
        let origin = pos2(x, pointer.y + 12.0)
            .min(viewport.max - text.size() - vec2(4.0, 4.0))
            .max(viewport.min + vec2(4.0, 4.0));
        let frame = crate::hover_help::frame(&context.global_style());
        let bounds = Rect::from_min_size(origin, text.size());
        notice = bounds;
        painter.add(frame.paint(bounds));
        let reference = painter.layout_no_wrap(
            "H".into(),
            egui::FontId::proportional(crate::hover_help::TEXT_SIZE),
            color,
        );
        let offset = reference.size().y * 0.5 - reference.mesh_bounds.center().y;
        painter.galley(origin + vec2(0.0, offset), text, color);
    }
    context.accesskit_node_builder(egui::Id::new("external-file-drop-notice"), |node| {
        node.set_role(egui::accesskit::Role::Label);
        node.set_label(if feedback.is_empty() {
            label
        } else {
            &feedback
        });
        node.set_bounds(egui::accesskit::Rect::new(
            notice.left().into(),
            notice.top().into(),
            notice.right().into(),
            notice.bottom().into(),
        ));
        node.set_description(
            if blocked {
                Text::DropGuideBlockedHelp
            } else if subtitle {
                if video {
                    Text::DropGuideSubtitle
                } else {
                    Text::SubtitleVideoRequired
                }
            } else {
                Text::DropGuideHelp
            }
            .in_language(language),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_follow_drop_routes_without_changing_tabs() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::descriptions_follow_drop_routes_without_changing_tabs",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let track = root.join("a.wav");
        let image = root.join("b.png");
        assert_eq!(app.drop_label(&track), Text::DropNewTab);
        app.tabs.open_external(track.clone(), MediaKind::Audio);
        let active = app.tabs.open_external(image.clone(), MediaKind::Image);
        assert_eq!(app.drop_label(&image), Text::DropNewTab);
        assert_eq!(app.drop_label(&track), Text::DropSwitchTab);
        assert_eq!(
            app.drop_label(&root.join("next.wav")),
            Text::DropExistingTab
        );
        assert_eq!(app.drop_label(&root.join("clip.mp4")), Text::DropNewTab);
        assert_eq!(app.drop_label(&root.join("clip.srt")), Text::DropSubtitle);
        assert_eq!(app.drop_label(&root), Text::DropOpen);
        assert_eq!(app.tabs.active_id(), Some(active));
    }

    #[test]
    fn grouped_images_keep_drop_order_across_folders_tabs_and_missing_files() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::grouped_images_keep_drop_order_across_folders_tabs_and_missing_files",
        ) else {
            return;
        };
        let other = root.join("other");
        std::fs::create_dir(&other).expect("second folder");
        let first = root.join("c.bmp");
        let second = other.join("a.bmp");
        let last = root.join("b.bmp");
        let unrelated = root.join("unrelated.bmp");
        for path in [&first, &second, &last, &unrelated] {
            tab_transfer::tests::bitmap(path);
        }
        let mut app = Application::new(None, |_| {}).expect("app");
        let video = root.join("clip.mp4");
        std::fs::write(&video, b"fixture").expect("video path");
        for path in [&first, &video, &second, &last] {
            app.enqueue_dropped_path(path.clone());
        }
        app.seal_dropped_paths();
        app.process_dropped_paths();
        assert_eq!(app.tabs.tabs().len(), 2);
        assert_eq!(app.path.as_ref(), Some(&video));
        let id = app.tabs.tabs()[0].id;
        app.activate_tab(id);
        let paths = |app: &Application<_>| {
            app.folder_snapshot
                .as_ref()
                .expect("selection")
                .items
                .iter()
                .map(|item| item.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&app), [first.clone(), second.clone(), last.clone()]);
        app.reading_mode = true;
        app.reading_settings.page_count = 2;
        app.reading_settings.first_page_count = 2;
        assert_eq!(app.reading_request_paths(), [first.clone(), second.clone()]);
        app.reading_mode = false;
        app.edits
            .entry(id)
            .or_default()
            .push(EditOperation::RotateClockwise, MediaKind::Image);
        app.navigate(true, false);
        assert!(app.pending_guard.is_some());
        assert_eq!(app.path.as_ref(), Some(&first));
        app.resolve_guard(GuardDecision::Discard);
        assert_eq!(app.path.as_ref(), Some(&second));
        assert_eq!(paths(&app), [first.clone(), second.clone(), last.clone()]);
        app.refresh_folder_snapshot_from_disk();
        assert!(app.pending_folder.is_none());
        app.open_viewed(unrelated.clone(), true);
        app.activate_tab(id);
        assert_eq!(app.path.as_ref(), Some(&second));
        assert_eq!(paths(&app), [first.clone(), second.clone(), last.clone()]);
        std::fs::remove_file(last).expect("remove owned image");
        app.navigate(true, false);
        assert_eq!(app.path.as_ref(), Some(&first));
        assert_eq!(paths(&app), [first, second]);
        app.navigate_to_unchecked(unrelated);
        assert!(
            !app.folder_snapshot
                .as_ref()
                .is_some_and(FolderSnapshot::is_image_selection)
        );
    }

    #[test]
    fn native_file_batch_and_async_folder_keep_the_indicated_gap_and_drop_order() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::native_file_batch_and_async_folder_keep_the_indicated_gap_and_drop_order",
        ) else {
            return;
        };
        for density in [1.0, 1.25, 2.0] {
            let mut app = Application::new(None, |_| {}).expect("app");
            app.group_dropped_images = false;
            let context = fonts::test_context();
            context.set_pixels_per_point(density);
            app.ui_context = Some(context.clone());
            let left = app.tabs.open_new(root.join("left.bmp"), MediaKind::Image);
            let right = app.tabs.open_new(root.join("right.bmp"), MediaKind::Image);
            let gallery = app.tabs.gallery().expect("Gallery");
            let frame = |app: &mut Application<_>, pointer: Option<egui::Pos2>| {
                let _ = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(960.0, 576.0),
                        )),
                        hovered_files: vec![egui::HoveredFile {
                            path: Some(root.join("first.bmp")),
                            ..Default::default()
                        }],
                        events: pointer
                            .map(|point| vec![egui::Event::PointerMoved(point)])
                            .unwrap_or_default(),
                        ..Default::default()
                    },
                    |ui| app.draw_top_bar(ui, &mut vec![]),
                );
            };
            for _ in 0..3 {
                frame(&mut app, None);
            }
            let mut point = tab_drag::tests::drop_point(&context, 2);
            point.y = 250.0; // Whole-client insertion, not just a tabbar hit.
            frame(&mut app, Some(point));
            assert_eq!(
                app.file_drop.pointer.insertion_pointer(&context, false),
                Some(point)
            );
            assert_eq!(
                tab_drag::incoming_gap(&context, &[gallery, left, right], point),
                Some(2)
            );
            let folder = root.join(format!("folder-{density}"));
            std::fs::create_dir(&folder).expect("folder");
            let folder_image = folder.join("only.bmp");
            tab_transfer::tests::bitmap(&folder_image);
            let first = root.join(format!("first-{density}.bmp"));
            let last = root.join(format!("last-{density}.bmp"));
            for path in [&first, &last] {
                tab_transfer::tests::bitmap(path);
            }
            // Simulate a late cursor move between OLE Drop and dispatch.
            app.file_drop.position = Some((
                (point.x * density).round() as i32,
                (point.y * density).round() as i32,
            ));
            frame(&mut app, Some(pos2(1.0, 1.0)));
            app.enqueue_dropped_path(first.clone());
            app.file_drop.position = None;
            app.enqueue_dropped_path(folder);
            app.enqueue_dropped_path(last.clone());
            let independent = app
                .tabs
                .open_new(root.join("independent.bmp"), MediaKind::Image);
            let deadline = Instant::now() + Duration::from_secs(20);
            while (app.file_drop.folder.is_some() || !app.file_drop.queued.is_empty())
                && Instant::now() < deadline
            {
                app.finish_folder_load();
                app.process_dropped_paths();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(app.file_drop.folder.is_none() && app.file_drop.queued.is_empty());
            let paths: Vec<_> = app
                .tabs
                .tabs()
                .iter()
                .map(|tab| tab.target.current_path().expect("media").to_owned())
                .collect();
            assert_eq!(
                paths,
                vec![
                    root.join("left.bmp"),
                    first,
                    folder_image,
                    last,
                    root.join("right.bmp"),
                    root.join("independent.bmp")
                ]
            );
            assert_eq!(
                app.tabs.tab_ids().last(),
                Some(independent),
                "unrelated tabs opened while waiting must stay in place"
            );
            let before = app.tabs.clone();
            app.pending_dialog = Some(DialogIntent::OpenFile);
            app.enqueue_dropped_path(root.join("blocked.bmp"));
            assert_eq!(app.tabs, before);
            assert!(app.file_drop.queued.is_empty());
            app.pending_dialog = None;
            app.enqueue_dropped_path(root.join("captions.srt"));
            assert_eq!(app.tabs, before, "subtitles never create or reorder tabs");
            assert!(app.file_drop.queued.is_empty());
            app.file_drop.batch = None;
            app.fullscreen = true;
            let fullscreen = root.join(format!("fullscreen-{density}.bmp"));
            tab_transfer::tests::bitmap(&fullscreen);
            app.enqueue_dropped_path(fullscreen.clone());
            assert_eq!(
                app.tabs
                    .tabs()
                    .last()
                    .expect("appended")
                    .target
                    .current_path(),
                Some(fullscreen.as_path())
            );
            app.fullscreen = false;
            app.file_drop.batch = None;
            let canceled = root.join(format!("canceled-{density}"));
            std::fs::create_dir(&canceled).expect("canceled folder");
            app.enqueue_dropped_path(canceled);
            app.enqueue_dropped_path(root.join("canceled-tail.bmp"));
            assert_eq!(app.file_drop.queued.len(), 1);
            app.open_folder_path(root.clone());
            app.process_dropped_paths();
            assert!(
                app.file_drop.queued.is_empty() && app.file_drop.folder.is_none(),
                "an explicit request supersedes the pending drop batch"
            );
        }
    }

    #[test]
    fn local_drag_keeps_the_gap_without_hover_or_a_second_guide_and_restores_external_input() {
        let context = crate::fonts::test_context();
        let mut media = HoverMedia::default();
        media.observe(Path::new("one.png"));
        let mut pointer = DragPointer::default();
        for (index, local) in [false, true, true, false].into_iter().enumerate() {
            let point = pos2(100.0 + 20.0 * index as f32, 75.0);
            let mut raw = egui::RawInput {
                hovered_files: vec![egui::HoveredFile {
                    path: Some("one.png".into()),
                    ..Default::default()
                }],
                events: vec![egui::Event::PointerMoved(point)],
                ..Default::default()
            };
            pointer.route(&mut raw, local);
            if index == 2 {
                assert!(
                    raw.events.is_empty(),
                    "motion must not sustain a repaint loop"
                );
            }
            let output = context.run_ui(raw, |_| {
                draw(&context, false, false, &media, false);
            });
            assert_eq!(pointer.insertion_pointer(&context, false), Some(point));
            assert_eq!(pointer.insertion_pointer(&context, true), None);
            assert_eq!(context.pointer_hover_pos(), (!local).then_some(point));
            assert_eq!(
                output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == "Image 1")),
                !local
            );
        }

        let mut leave = egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos2(40.0, 60.0))],
            ..Default::default()
        };
        pointer.route(&mut leave, true);
        assert_eq!(pointer.insertion_pointer(&context, false), None);
    }

    #[test]
    fn drag_counts_match_media_and_group_preference_before_drop() {
        let mut media = HoverMedia::default();
        let context = crate::fonts::test_context();
        context.enable_accesskit();
        for name in ["notes.txt", "one.PNG", "two.jpg", "clip.mkv", "sound.flac"] {
            media.observe(Path::new(name));
        }
        let output = |group, blocked| {
            context.run_ui(
                egui::RawInput {
                    hovered_files: vec![egui::HoveredFile {
                        path: Some("one.PNG".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                |_| draw(&context, blocked, false, &media, group),
            )
        };
        for (group, blocked, expected) in [
            (true, false, "Image 2 (group) · Video 1 · Audio 1"),
            (false, false, "Image 2 · Video 1 · Audio 1"),
            (true, true, "Close the dialog before dropping files"),
        ] {
            let output = output(group, blocked);
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == expected)));
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .expect("tree")
                    .nodes
                    .iter()
                    .any(|(_, node)| node.label() == Some(expected))
            );
        }
        let mut single = HoverMedia::default();
        single.observe(Path::new("notes.txt"));
        assert!(
            single
                .summary(localization::Language::English, true)
                .is_empty()
        );
        single.observe(Path::new("one.gif"));
        assert_eq!(
            single.summary(localization::Language::Japanese, true),
            "画像 1"
        );
    }

    #[test]
    fn subtitle_drop_guidance_distinguishes_video_targets_and_modal_guards() {
        for language in [
            localization::Language::English,
            localization::Language::Japanese,
        ] {
            let context = crate::fonts::test_context();
            localization::set_language(&context, language);
            context.enable_accesskit();
            for (video, blocked, expected) in [
                (true, false, Text::DropGuideSubtitle),
                (false, false, Text::SubtitleVideoRequired),
                (true, true, Text::DropGuideBlocked),
            ] {
                let output = context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(800.0, 500.0),
                        )),
                        hovered_files: vec![egui::HoveredFile {
                            path: Some("captions.SRT".into()),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    |_| draw(&context, blocked, video, &HoverMedia::default(), true),
                );
                let tree = output.platform_output.accesskit_update.expect("drop guide");
                assert!(
                    tree.nodes
                        .iter()
                        .any(|(_, node)| node.label() == Some(expected.in_language(language)))
                );
            }
        }
    }

    #[test]
    fn file_hover_leaves_the_native_cursor_unobstructed() {
        for density in [1.0, 1.25, 2.0] {
            let context = crate::fonts::test_context();
            context.set_pixels_per_point(density);
            let viewport = Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 500.0));
            let frame = |hovered| {
                context.run_ui(
                    egui::RawInput {
                        screen_rect: Some(viewport),
                        hovered_files: if hovered {
                            vec![egui::HoveredFile {
                                path: Some("test.png".into()),
                                ..Default::default()
                            }]
                        } else {
                            vec![]
                        },
                        events: vec![egui::Event::PointerMoved(pos2(400.0, 250.0))],
                        ..Default::default()
                    },
                    |_| draw(&context, false, false, &HoverMedia::default(), true),
                )
            };
            frame(true);
            let output = frame(true);
            assert!(
                !output
                    .shapes
                    .iter()
                    .any(|shape| matches!(shape.shape, egui::Shape::Mesh(_)))
            );
            assert!(!output.shapes.iter().any(
                |shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.rect == viewport)
            ));
            assert!(context.dragged_id().is_none());
            assert!(frame(false).shapes.is_empty());
        }
    }

    #[test]
    fn centered_guide_preserves_whole_window_folder_drop_and_modal_guard() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::centered_guide_preserves_whole_window_folder_drop_and_modal_guard",
        ) else {
            return;
        };
        let folder = root.join("dropped-folder");
        std::fs::create_dir(&folder).expect("owned empty folder");
        let mut app = crate::Application::new(None, |_| {}).expect("app");
        let context = crate::fonts::test_context();
        app.ui_context = Some(context.clone());
        app.pending_dialog = Some(crate::DialogIntent::OpenFolder);
        for pointer in [pos2(2.0, 2.0), pos2(400.0, 250.0), pos2(798.0, 498.0)] {
            let output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(800.0, 500.0))),
                    hovered_files: vec![egui::HoveredFile {
                        path: Some(folder.clone()),
                        ..Default::default()
                    }],
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ui| app.draw_ui(ui, &mut vec![]),
            );
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Close the dialog before dropping files")));
            app.open_dropped_path(folder.clone());
            assert!(app.pending_folder.is_none());
            app.pending_dialog = None;
            app.open_dropped_path(folder.clone());
            assert!(
                app.pending_folder.is_some(),
                "the central guide is not a drop hit rectangle"
            );
            app.pending_folder = None;
            app.pending_dialog = Some(crate::DialogIntent::OpenFolder);
        }
        assert!(app.edits.is_empty());
    }
}
