use super::*;
pub(crate) mod transfer;
use crate::localization::Text;
use egui::{Context, pos2};

#[derive(Default)]
pub(super) struct State {
    pub(crate) transfer: Option<transfer::Transfer>,
    reference_source: Option<TabId>,
    pub hovering: bool,
    pub pointer: DragPointer,
    pub position: Option<(i32, i32)>,
    pub batch: Option<Insertion>,
    incoming: Vec<PathBuf>,
    queued: std::collections::VecDeque<(DropTarget, Insertion)>,
    pub folder: Option<FolderDrop>,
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
    fn clear_hover(&mut self, input: Option<&mut egui::RawInput>) {
        self.hovering = false;
        self.pointer = DragPointer::Normal;
        if let Some(input) = input {
            input.hovered_files.clear();
        }
    }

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

    pub(super) fn can_drag_thumbnail_view_file(&self, path: &Path, generation: u64) -> bool {
        self.thumbnail_view_open
            && !self.exit_requested
            && !(self.current_source_deleted() && self.path.as_deref() == Some(path))
            && !self.modal_input_blocked()
            && !self.palette_open
            && !self
                .ui_context
                .as_ref()
                .is_some_and(egui::Popup::is_any_open)
            && (if self.gallery_view_active() || self.reference_active() {
                self.thumbnail_header.snapshot()
            } else {
                self.folder_snapshot.as_ref()
            })
            .is_some_and(|snapshot| {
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

    pub(super) fn drag_files(&mut self, paths: Vec<PathBuf>) {
        let Some(target) = &self.native_file_drop else {
            return;
        };
        let notify = Arc::clone(&self.notify);
        match target.drag_files(paths, move |error| {
            notify(AppEvent::FileDragFinished(error))
        }) {
            Ok(true) => {}
            result => {
                self.finish_file_drag();
                if let Err(error) = result {
                    self.set_status(error.to_string());
                }
            }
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
        if self.reference_active() {
            return Text::CommandAddToReference;
        }
        if subtitles::supported(path) {
            return Text::DropSubtitle;
        }
        match MediaKind::from_path(path) {
            Some(MediaKind::Audio) => {
                let Some(folder) = path.parent() else {
                    return Text::DropOpen;
                };
                if self.dirty_audio_folder(folder) {
                    return Text::OpenNewTab;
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
                Text::OpenNewTab
            }
            Some(_) => Text::OpenNewTab,
            None => Text::DropOpen,
        }
    }

    fn reference_top(&self) -> Option<i32> {
        self.reference_active().then(|| {
            if !self.toolbar_visible() {
                return 0;
            }
            self.ui_context
                .as_ref()
                .map_or(chrome::TITLE_HEIGHT as i32, |ctx| {
                    ((ctx.content_rect().top() + chrome::TITLE_HEIGHT) * ctx.pixels_per_point())
                        .ceil() as i32
                })
        })
    }

    fn reference_canvas_drop(&self) -> bool {
        self.reference_top()
            .is_some_and(|top| self.file_drop.position.is_none_or(|(_, y)| y >= top))
    }

    pub(super) fn file_insertion_pointer(&self, ctx: &Context) -> Option<egui::Pos2> {
        let point = self
            .file_drop
            .pointer
            .insertion_pointer(ctx, self.modal_input_blocked() || !self.toolbar_visible())?;
        if self
            .reference_top()
            .is_some_and(|top| (point.y * ctx.pixels_per_point()).round() >= top as f32)
            || self
                .file_drop
                .transfer
                .as_ref()
                .is_some_and(|t| t.over_folder(point))
        {
            return None;
        }
        Some(point)
    }

    fn restore_reference_source(&mut self) {
        if let Some(source) = self.file_drop.reference_source.take()
            && self.reference_active()
            && self.tabs.active_id() == Some(source)
            && !self.thumbnail_view_open
        {
            self.open_reference_browser();
        }
    }

    // The egui-winit hover list persists across frames. A consumed native
    // drop (folder transfer, Reference, rejected lease) bypasses on_window_event,
    // so explicitly end both local and incoming previews on every terminal path.
    pub(super) fn end_drop_hover(&mut self) {
        self.file_drop
            .clear_hover(self.ui_state.as_mut().map(|s| s.egui_input_mut()));
        self.request_redraw();
    }

    pub(super) fn finish_file_drag(&mut self) {
        self.end_drop_hover();
        self.leave_transfer(true);
        self.restore_reference_source();
    }

    pub(super) fn sync_file_drop_policy(&self) {
        if let Some(target) = &self.native_file_drop {
            target.set_reference_top(self.reference_top());
            target.set_policy(
                self.modal_input_blocked(),
                self.media_kind == Some(MediaKind::Video),
                self.language(),
                self.groups_dropped_images(),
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
                .filter(|_| self.toolbar_visible())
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
        let canvas = self.reference_canvas_drop();
        if !canvas {
            // Restore before opening a new tab so the source retains its strip.
            self.restore_reference_source();
        }
        if canvas || self.groups_dropped_images() {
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
        if self.reference_canvas_drop() && !paths.is_empty() {
            let (documents, paths): (Vec<_>, Vec<_>) = paths
                .into_iter()
                .partition(|p| reference::is_reference(p) && !p.is_dir());
            self.file_drop.queued.extend(
                documents
                    .into_iter()
                    .map(|p| (DropTarget::Path(p), insertion.clone())),
            );
            if paths.is_empty() {
                return;
            }
            let point = self.ui_context.as_ref().and_then(|ctx| {
                self.file_drop
                    .position
                    .map(|(x, y)| pos2(x as f32, y as f32) / ctx.pixels_per_point())
                    .or_else(|| ctx.input(|i| i.pointer.hover_pos()))
            });
            self.prepare_file_drop();
            // A mixed drop imports only explicitly dropped images. There is
            // one browsing location, so the first folder wins.
            let mut folder = None;
            let images: Vec<_> = paths
                .into_iter()
                .filter(|path| {
                    if path.is_dir() {
                        folder.get_or_insert_with(|| path.clone());
                        false
                    } else {
                        true
                    }
                })
                .collect();
            if let Some(folder) = folder {
                self.open_folder_path(folder);
            } else {
                self.close_thumbnail_view();
            }
            if !images.is_empty() {
                self.file_drop.reference_source = None;
            }
            self.reference_paths(images, point);
            self.restore_reference_source();
            return;
        }
        self.file_drop.queued.extend(
            Self::selection_targets(paths, true)
                .into_iter()
                .map(|target| (target, insertion.clone())),
        );
    }

    pub(super) fn register_background_tab(
        &mut self,
        active: TabId,
        path: PathBuf,
        kind: MediaKind,
    ) {
        let added = self.tabs.open_new(path.clone(), kind);
        self.seed_tab_preferences(added);
        self.path_history.entry(added).or_default().visit(&path);
        self.begin_history_visit(added, &path);
        self.edits.entry(added).or_default();
        // Register only the path; activation loads it without interrupting this tab.
        self.tabs.activate(active);
        self.request_redraw();
    }

    pub(super) fn open_picked_files(&mut self, choice: towavue_runtime_windows::FileOpenChoice) {
        use towavue_runtime_windows::FileOpenTarget;
        let paths = choice.paths;
        let Some(first) = paths.first() else {
            return;
        };
        if choice.target == FileOpenTarget::Window {
            if paths.len() == 1 {
                self.pending_window_launches.push(first.clone());
            } else {
                self.pending_selection_windows.push(paths);
            }
        } else if choice.target == FileOpenTarget::SameTab && self.reference_active() {
            // Queue the whole image batch on the original board before opening
            // any selected .ref documents can change the active tab.
            let (documents, images): (Vec<_>, Vec<_>) =
                paths.into_iter().partition(|p| reference::is_reference(p));
            if !images.is_empty() {
                self.close_thumbnail_view();
                self.reference_paths(images, None);
            }
            for path in documents {
                self.open_viewed(path, true);
            }
        } else if choice.target == FileOpenTarget::SameTab {
            if paths.len() == 1 {
                self.handle_recent_action(menu::RecentAction::Open(
                    first.clone(),
                    towavue_runtime_windows::RecentKind::File,
                    menu::OpenTarget::Replace,
                ));
            }
        } else {
            for target in Self::selection_targets(paths, self.groups_dropped_images()) {
                match target {
                    DropTarget::Images(images) => self.open_dropped_images(images),
                    DropTarget::Path(path) => self.open_external(path, false),
                }
            }
        }
    }

    // Context-menu opens use the same ordering and image grouping as drops,
    // but deliberately bypass the Reference canvas and its insertion target.
    pub(super) fn open_selection_tabs(&mut self, paths: Vec<PathBuf>, background: bool) {
        // A freshly started window has the implicit Gallery. Give the
        // first actual file the foreground, as on a single-path launch.
        if !background
            && !self.gallery_guide
            && self.tabs.len() == 1
            && let Some(gallery) = self.tabs.gallery()
        {
            self.tabs.take_gallery(gallery);
        }
        let active = self.tabs.active_id();
        let restore_strip = self.thumbnail_view_open;
        let gallery = self.gallery_view_active();
        for target in Self::selection_targets(paths, self.groups_dropped_images()) {
            match target {
                DropTarget::Images(images) => self.open_dropped_images(images),
                DropTarget::Path(path) => {
                    if let Some(id) = self.tabs.active_id()
                        && let Some(kind) = MediaKind::from_path(&path)
                    {
                        self.register_background_tab(id, path, kind);
                    } else {
                        self.open_viewed(path, true);
                    }
                }
            }
        }
        if !background && self.tabs.is_empty() {
            self.tabs.open_gallery();
            self.refresh_gallery_source();
        }
        if background && let Some(active) = active {
            self.activate_tab(active);
            if restore_strip && !self.thumbnail_view_open {
                self.dispatch(CommandId::ToggleFolderView);
            }
            if self.thumbnail_view_open && gallery != self.gallery_view_active() {
                self.switch_thumbnail_source();
            }
        }
    }

    fn selection_targets(paths: Vec<PathBuf>, group: bool) -> Vec<DropTarget> {
        let mut images = Vec::new();
        let mut others = Vec::new();
        let mut first_image = 0;
        for path in paths {
            if group && MediaKind::from_path(&path) == Some(MediaKind::Image) && path.is_file() {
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
        others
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
    /// client position only to explicit drop targets, leaving releases in the input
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
        // Keep the insertion point without sustaining a second repaint loop.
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, vec2};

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
        assert_eq!(app.drop_label(&track), Text::OpenNewTab);
        app.tabs.open_external(track.clone(), MediaKind::Audio);
        let active = app.tabs.open_external(image.clone(), MediaKind::Image);
        assert_eq!(app.drop_label(&image), Text::OpenNewTab);
        assert_eq!(app.drop_label(&track), Text::DropSwitchTab);
        assert_eq!(
            app.drop_label(&root.join("next.wav")),
            Text::DropExistingTab
        );
        assert_eq!(app.drop_label(&root.join("clip.mp4")), Text::OpenNewTab);
        assert_eq!(app.drop_label(&root.join("clip.srt")), Text::DropSubtitle);
        assert_eq!(app.drop_label(&root), Text::DropOpen);
        assert_eq!(app.tabs.active_id(), Some(active));
    }

    #[test]
    fn native_open_files_preserves_order_grouping_and_reference_batch_ownership() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::native_open_files_preserves_order_grouping_and_reference_batch_ownership",
        ) else {
            return;
        };
        let paths = vec![root.join("second.bmp"), root.join("first.bmp")];
        for path in &paths {
            tab_transfer::tests::bitmap(path);
        }
        use towavue_runtime_windows::{FileOpenChoice, FileOpenTarget};
        let choice = |target| {
            Ok(Some(FileOpenChoice {
                target,
                paths: paths.clone(),
            }))
        };
        for group in [true, false] {
            let mut app = Application::new(None, |_| {}).expect("app");
            app.group_dropped_images = group;
            app.pending_dialog = Some(DialogIntent::OpenFile);
            app.finish_open_files(choice(FileOpenTarget::Tab));
            assert!(app.pending_dialog.is_none());
            assert_eq!(app.tabs.tabs().len(), if group { 1 } else { 2 });
            if group {
                let listing = app.folder_snapshot.as_ref().expect("selection");
                assert!(listing.is_image_selection());
                assert!(listing.items.iter().map(|i| &i.path).eq(&paths));
            }
            let count = app.tabs.len();
            app.finish_open_files(choice(FileOpenTarget::Tab));
            assert_eq!(app.tabs.len(), count, "late completion");
            app.pending_dialog = Some(DialogIntent::OpenFile);
            app.finish_open_files(choice(FileOpenTarget::Window));
            assert_eq!(app.pending_selection_windows, std::slice::from_ref(&paths));
            assert_eq!(app.tabs.len(), count);
            let tab = app.tabs.active_id();
            app.pending_dialog = Some(DialogIntent::OpenFile);
            app.finish_open_files(choice(FileOpenTarget::SameTab));
            assert_eq!(app.tabs.active_id(), tab);
            assert_eq!(app.tabs.len(), count);
            assert!(app.pending_guard.is_none());
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Application::new(None, move |event| {
            let _ = tx.send(event);
        })
        .expect("app");
        app.open_reference();
        let board = app.tabs.reference().expect("new board");
        app.open_reference_browser();
        app.pending_dialog = Some(DialogIntent::OpenFile);
        app.finish_open_files(Ok(None));
        assert!(app.thumbnail_view_open && !app.reference.pending());
        app.pending_dialog = Some(DialogIntent::OpenFile);
        app.finish_open_files(choice(FileOpenTarget::SameTab));
        assert!(!app.thumbnail_view_open);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            if let AppEvent::ReferenceLoaded(id, batch) = rx
                .recv_timeout(end.saturating_duration_since(std::time::Instant::now()))
                .expect("import")
            {
                assert_eq!(id, board);
                app.finish_reference_load(id, batch);
                break;
            }
        }
        assert_eq!(app.reference.len(), 2);
        assert_eq!(app.reference.origin.as_ref(), paths.first());
    }

    #[test]
    fn selection_menu_groups_background_images_and_respects_the_disabled_setting() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::selection_menu_groups_background_images_and_respects_the_disabled_setting",
        ) else {
            return;
        };
        let paths = vec![root.join("b.bmp"), root.join("a.bmp")];
        for path in &paths {
            tab_transfer::tests::bitmap(path);
        }
        let mut app = Application::new(None, |_| {}).expect("app");
        app.dispatch(CommandId::OpenReference);
        let board = app.tabs.active_id();
        app.open_selection_tabs(paths.clone(), true);
        assert_eq!(app.tabs.active_id(), board);
        assert_eq!(app.tabs.tabs().len(), 1);
        let group = app
            .tabs
            .tabs()
            .iter()
            .find(|tab| Some(tab.id) != board)
            .expect("image group")
            .id;
        app.activate_tab(group);
        let snapshot = app.folder_snapshot.as_ref().expect("selection retained");
        assert!(snapshot.is_image_selection());
        assert!(snapshot.items.iter().map(|item| &item.path).eq(&paths));
        app.group_dropped_images = false;
        let instance = app.media_generation;
        app.open_selection_tabs(paths.clone(), true);
        assert_eq!(app.tabs.tabs().len(), 3);
        assert_eq!(app.tabs.active_id(), Some(group));
        assert_eq!(app.media_generation, instance);
        let mut child = Application::new(None, |_| {}).expect("new window");
        child.group_dropped_images = false;
        child.open_selection_tabs(paths.clone(), false);
        assert_eq!(child.tabs.len(), 2);
        assert_eq!(child.tabs.gallery(), None);
        assert_eq!(child.path.as_ref(), paths.first());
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
    fn ending_a_consumed_drag_retires_every_preview_without_losing_the_drop() {
        for n in [1, 3] {
            let mut state = State {
                hovering: true,
                position: Some((100, 50)),
                pointer: DragPointer::Local(Some(pos2(100., 50.))),
                ..Default::default()
            };
            let mut raw = egui::RawInput {
                hovered_files: vec![egui::HoveredFile::default(); n],
                dropped_files: vec![egui::DroppedFile::default(); n],
                ..Default::default()
            };
            state.clear_hover(Some(&mut raw));
            assert!(!state.hovering && !state.pointer.is_local());
            assert!(raw.hovered_files.is_empty());
            assert_eq!(state.position, Some((100, 50)));
            assert_eq!(raw.dropped_files.len(), n);
        }
    }

    #[test]
    fn local_drag_keeps_the_gap_without_hover_or_a_second_guide_and_restores_external_input() {
        let context = crate::fonts::test_context();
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
            let _ = context.run_ui(raw, |_| {});
            assert_eq!(pointer.insertion_pointer(&context, false), Some(point));
            assert_eq!(pointer.insertion_pointer(&context, true), None);
            assert_eq!(context.pointer_hover_pos(), (!local).then_some(point));
        }

        let mut leave = egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos2(40.0, 60.0))],
            ..Default::default()
        };
        pointer.route(&mut leave, true);
        assert_eq!(pointer.insertion_pointer(&context, false), None);
    }

    #[test]
    fn folder_drop_keeps_modal_guard_without_file_tooltip() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::tests::folder_drop_keeps_modal_guard_without_file_tooltip",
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
            assert!(!output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Close the dialog before dropping files")));
            app.open_dropped_path(folder.clone());
            assert!(app.pending_folder.is_none());
            app.pending_dialog = None;
            app.open_dropped_path(folder.clone());
            assert!(
                app.pending_folder.is_some(),
                "the entire window accepts folder drops"
            );
            app.pending_folder = None;
            app.pending_dialog = Some(crate::DialogIntent::OpenFolder);
        }
        assert!(app.edits.is_empty());
    }
}
