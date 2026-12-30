//! An independently editable Reference document. Its layers own immutable pixels, never file targets.
use super::*;
use egui::{Pos2, Rect, Vec2};
use localization::Text;
mod arrange;
mod crop;
mod preview;
mod scene;
pub(crate) use preview::Card;
mod start;
pub(crate) use start::command_row;
mod surface;
#[cfg(test)]
mod tests;
use scene::Scene;
use towavue_runtime_windows::{ReferenceImage, ReferenceStore};
mod display;
mod document;
pub(super) use document::{FileResult, Registry, Saving};
pub(super) use towavue_core::is_reference;

const SINGLE_IMAGE_LIMIT: usize = 512 * 1024 * 1024;

pub(super) struct Batch {
    origin: Option<PathBuf>,
    transform: Option<ImageTransform>,
    images: Vec<Arc<ReferenceImage>>,
    skipped: bool,
    pub(super) anchor: Option<Pos2>,
}

struct Request {
    snapshot: Option<(Arc<DecodedImage>, Option<ImageTransform>, Option<PathBuf>)>,
    paths: Vec<PathBuf>,
    anchor: Option<Pos2>,
}

#[derive(Default)]
pub(super) struct Board {
    pub path: Option<PathBuf>,
    pub lease: Option<Arc<PathBuf>>,
    pub saved_revision: u64,
    title_dirty: bool,
    pub source: Option<towavue_runtime_windows::FileOperationSource>,
    scene: Scene,
    surface: surface::Surface,
    store: Arc<ReferenceStore>,
    loader: Option<LatestTask>,
    queue: VecDeque<Request>,
    busy: bool,
    pub folder: Option<FolderSnapshot>,
    // A browsing location only. Layers never depend on this directory.
    pub origin: Option<PathBuf>,
    pub saved_browser: Option<Box<thumbnail_view::View>>,
    pub reopen_browser: bool,
    pub media_folder: Option<PathBuf>,
    pub folder_mode: bool,
    pending_fit: bool,
    pub history: path_history::History,
}

impl Board {
    fn insert_batch(&mut self, batch: Batch) {
        if !batch.images.is_empty() && self.origin.is_none() {
            self.origin = batch.origin;
        }
        if !batch.images.is_empty() && self.scene.layers.is_empty() {
            self.pending_fit = batch.anchor.is_none();
        }
        if !batch.images.is_empty() {
            self.cancel();
        }
        self.scene.insert(
            batch.images,
            batch.anchor,
            self.surface.view,
            batch.transform,
        );
    }
    pub fn dirty(&self) -> bool {
        (self.path.is_some() || !self.scene.layers.is_empty())
            && self.scene.revision != self.saved_revision
            && (self.path.is_none() || !self.scene.matches_saved)
    }
    pub fn transfer_revision(&self) -> Option<u64> {
        (!self.busy && self.queue.is_empty()).then_some(self.scene.revision)
    }

    pub fn leave_window(&mut self) {
        self.cancel_drag();
        // Tile handles and the detail worker's redraw callback belong to the
        // old window. The immutable image store and file lease follow the board.
        self.surface.display = Default::default();
        self.surface.rotation_cursor = None;
    }

    pub fn release_display(&mut self) {
        self.surface.display.inactive();
    }

    pub fn contains(&self, point: Pos2) -> bool {
        self.surface.view.contains(point)
    }
    pub fn len(&self) -> usize {
        self.scene.layers.len()
    }
    pub fn selected(&self) -> usize {
        self.scene.selected.len()
    }
    pub fn cancel_drag(&mut self) -> bool {
        self.surface.cancel_drag(&mut self.scene)
    }

    pub fn dragging(&self) -> bool {
        self.surface.dragging()
    }

    pub fn take_rotation_cursor(&mut self) -> Option<usize> {
        self.surface.rotation_cursor.take()
    }

    pub fn canvas_label(&self) -> String {
        self.scene.canvas_label(self.surface.canvas_preview())
    }

    pub fn reset_canvas(&mut self) {
        self.cancel_drag();
        self.scene.orient_canvas(CommandId::ResetReferenceTransform);
    }

    pub fn zoom(&self) -> f32 {
        self.scene.camera.zoom
    }

    pub fn canvas_size(&self) -> Option<(u32, u32)> {
        let bounds = self.scene.bounds(false);
        bounds
            .is_positive()
            .then(|| (bounds.width().ceil() as u32, bounds.height().ceil() as u32))
    }

    pub fn selection_status(&self, language: localization::Language) -> Option<String> {
        let bounds = self.scene.bounds(false);
        let selected = self.surface.selection_bounds(&self.scene);
        if !bounds.is_positive() || !selected.is_positive() {
            return None;
        }
        let pos = selected.min - bounds.min;
        let mut label = towavue_core::localization::formatted::selection_rectangle(
            language,
            pos.x.round() as u32,
            pos.y.round() as u32,
            selected.width().ceil() as u32,
            selected.height().ceil() as u32,
        );
        if let Some(orientation) = self.scene.selection_label()
            && let Some(end) = label.rfind(')')
        {
            label.insert_str(end, &format!(" · {orientation}"));
        }
        Some(label)
    }

    pub fn cancel(&mut self) -> bool {
        self.surface.cancel(&mut self.scene)
    }
    pub fn loading(&self) -> bool {
        self.busy
    }
    pub fn pending(&self) -> bool {
        self.busy || self.dirty()
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn reference_active(&self) -> bool {
        self.tabs.reference().is_some()
    }
    // Reference has no retained media document. Park its live viewport before
    // the shared browser changes tab owners, including a switch to Gallery.
    pub(super) fn park_reference_browser(&mut self, reopen: bool) {
        if self.thumbnail_view_open
            && self.reference_id.is_some()
            && self.thumbnail_header.tab == self.reference_id
        {
            self.reference.saved_browser = Some(Box::new(self.thumbnail_view.take_view()));
            self.reference.reopen_browser = reopen;
        }
    }

    pub(super) fn reference_folder(&self) -> Option<&Path> {
        self.reference
            .folder
            .as_ref()
            .map(|f| f.folder_path.as_path())
            .or(self.reference.media_folder.as_deref())
    }

    pub(super) fn browsing_folder(&self) -> Option<&Path> {
        if self.reference_active() {
            self.reference_folder()
        } else {
            self.path.as_deref().and_then(Path::parent)
        }
    }

    // Explicit folder navigation reveals the folder, even when the strip
    // was closed or showing recent files. Reopening alone keeps its source.
    pub(super) fn reveal_reference_folder(&mut self) {
        if !self.thumbnail_view_open {
            self.restore_reference_browser();
        }
        if self.gallery_view_active() {
            self.switch_thumbnail_source();
        }
    }

    pub(super) fn refresh_reference_folder(&mut self) {
        if let Some(folder) = self.reference_folder() {
            let generation = self.folder_order.request_refreshed(folder.to_owned());
            self.pending_folder = Some((
                generation,
                FolderIntent::OpenReplacing(self.tabs.active_id(), self.media_generation, false),
            ));
        }
    }

    pub(super) fn open_reference_browser(&mut self) {
        self.restore_reference_browser();
        if let Some(folder) = self.reference_folder() {
            self.request_folder_open(
                folder.to_owned(),
                FolderIntent::OpenReplacing(self.tabs.active_id(), self.media_generation, false),
            );
        }
        self.refresh_gallery_source();
    }

    fn restore_reference_browser(&mut self) {
        self.thumbnail_header
            .switch_tab(self.tabs.active_id(), self.ui_context.as_ref());
        self.thumbnail_header
            .set_gallery(!self.reference.folder_mode);
        self.thumbnail_view_open = true;
        self.reference.reopen_browser = false;
        self.thumbnail_view.filter_changed();
        if let Some(view) = self.reference.saved_browser.take() {
            self.thumbnail_view.restore_view(*view);
        } else {
            self.thumbnail_view.focus_current();
        }
    }
    pub(super) fn board(&self, id: TabId) -> Option<&Board> {
        if self.reference_id == Some(id) {
            Some(&self.reference)
        } else {
            self.parked_references.get(&id)
        }
    }

    pub(super) fn reference_title(&self, id: TabId) -> String {
        self.board(id)
            .and_then(|board| board.path.as_ref())
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| Text::Reference.in_language(self.language()).to_owned())
    }

    // Keep the last board available while media is active. Swapping two
    // boards moves ownership of all per-tab state, never the source pixels.
    pub(super) fn select_reference(&mut self) {
        let Some(id) = self.tabs.reference() else {
            return;
        };
        if self.reference_id == Some(id) {
            return;
        }
        if let Some(old) = self.reference_id.replace(id) {
            self.reference.cancel();
            self.reference.release_display();
            self.parked_references
                .insert(old, std::mem::take(&mut self.reference));
        }
        self.reference = self.parked_references.remove(&id).unwrap_or_default();
        self.reference.store = self.reference_registry.store.clone();
        self.start_reference_load();
    }

    pub(super) fn open_reference(&mut self) {
        self.tabs.open_reference();
        self.activate_new_reference();
    }

    pub(super) fn activate_new_reference(&mut self) {
        self.cancel_hold_speed();
        self.retain_image_tab();
        self.retain_playback_tab();
        self.clear_active_media();
        self.request_redraw();
    }

    pub(super) fn reference_pixels(&mut self, image: Arc<DecodedImage>) {
        self.reference_snapshot(image, None, None);
    }
    fn reference_snapshot(
        &mut self,
        image: Arc<DecodedImage>,
        transform: Option<ImageTransform>,
        origin: Option<PathBuf>,
    ) {
        let limit = self
            .ui_context
            .as_ref()
            .map_or(16384, |ctx| ctx.input(|i| i.max_texture_side));
        let (w, h) = image.dimensions();
        if image.frames.len() != 1 || w as usize > limit || h as usize > limit {
            self.set_status(Text::ReferenceSkipped.in_language(self.language()).into());
            return;
        }
        if !self.reference.busy
            && let Some(stored) = self.reference.store.inline(&image)
        {
            self.insert_reference(Batch {
                origin,
                transform,
                images: vec![stored],
                skipped: false,
                anchor: None,
            });
        } else {
            self.reference.queue.push_back(Request {
                snapshot: Some((image, transform, origin)),
                paths: Vec::new(),
                anchor: None,
            });
            self.start_reference_load();
        }
    }
    pub(super) fn reference_paths(&mut self, paths: Vec<PathBuf>, at: Option<Pos2>) {
        if !self.reference_active() || paths.is_empty() || self.modal_input_blocked() {
            return;
        }
        let board = &mut self.reference;
        let anchor = at
            .filter(|p| board.surface.view.contains(*p))
            .map(|p| board.scene.camera.world(board.surface.view, p));
        board.queue.push_back(Request {
            paths,
            anchor,
            snapshot: None,
        });
        self.start_reference_load();
    }
    fn start_reference_load(&mut self) {
        let Some(id) = self.reference_id else {
            return;
        };
        self.pump_reference_imports(id);
    }
    fn pump_reference_imports(&mut self, id: TabId) {
        let board = if self.reference_id == Some(id) {
            &mut self.reference
        } else if let Some(board) = self.parked_references.get_mut(&id) {
            board
        } else {
            return;
        };
        if board.busy {
            return;
        }
        let Some(request) = board.queue.pop_front() else {
            // Do not retain an idle import thread per tab.
            board.loader = None;
            return;
        };
        if board.loader.is_none() {
            board.loader = LatestTask::new("reference-import").ok();
        }
        let Some(worker) = &board.loader else {
            self.set_status(Text::ReferenceSkipped.in_language(self.language()).into());
            return;
        };
        let notify = self.notify.clone();
        let store = board.store.clone();
        let side = self
            .ui_context
            .as_ref()
            .map_or(16384, |ctx| ctx.input(|i| i.max_texture_side));
        board.busy = true;
        worker.submit(move |cancel| {
            let mut batch = Batch {
                origin: None,
                images: Vec::new(),
                skipped: false,
                anchor: request.anchor,
                transform: None,
            };
            if let Some((image, transform, origin)) = request.snapshot {
                batch.origin = origin;
                batch.transform = transform;
                if let Ok(image) = store.store(&image) {
                    batch.images.push(image);
                } else {
                    batch.skipped = true;
                }
            }
            // Directories are browsing targets. Never expand them into layers.
            let mut decoded = BTreeMap::<PathBuf, Arc<ReferenceImage>>::new();
            for path in request.paths {
                if cancel.is_cancelled() {
                    return;
                }
                if batch.images.len() >= 4096 {
                    batch.skipped = true;
                    break;
                }
                if let Some(image) = decoded.get(&path) {
                    batch.images.push(image.clone());
                } else if MediaKind::from_path(&path) == Some(MediaKind::Image)
                    && let Ok(image) =
                        towavue_runtime_windows::decode_still(&path, SINGLE_IMAGE_LIMIT, &cancel)
                    && image.dimensions().0 as usize <= side
                    && image.dimensions().1 as usize <= side
                    && !cancel.is_cancelled()
                    && let Ok(image) = store.store(&Arc::new(image))
                {
                    if batch.origin.is_none() {
                        batch.origin = Some(path.clone());
                    }
                    decoded.insert(path, image.clone());
                    batch.images.push(image);
                } else {
                    batch.skipped = true;
                }
            }
            if !cancel.is_cancelled() {
                notify(AppEvent::ReferenceLoaded(id, batch));
            }
        });
        self.request_redraw();
    }
    pub(super) fn finish_reference_load(&mut self, id: TabId, batch: Batch) {
        if self.reference_id != Some(id) {
            if let Some(board) = self.parked_references.get_mut(&id) {
                board.busy = false;
                board.insert_batch(batch);
                self.pump_reference_imports(id);
                self.request_redraw();
            }
            return;
        }
        self.reference.busy = false;
        self.insert_reference(batch);
        self.start_reference_load();
    }
    fn insert_reference(&mut self, batch: Batch) {
        if batch.skipped || batch.images.is_empty() {
            self.set_status(Text::ReferenceSkipped.in_language(self.language()).into());
        } else {
            self.clear_status();
        }
        self.reference.insert_batch(batch);
        self.request_redraw();
    }

    pub(super) fn reference_command(&mut self, command: CommandId) -> bool {
        use CommandId::*;
        if command == OpenReference {
            self.open_reference();
            return true;
        }
        if !self.reference_active() {
            return false;
        }
        if matches!(command, Save | ExportAs) {
            self.save_reference(command == ExportAs, None);
            return true;
        }
        let board = &mut self.reference;
        let scene = &mut board.scene;
        let view = board.surface.view;
        match command {
            HistoryBack | HistoryForward => {
                if let Some(path) = board.history.step_folder(command == HistoryForward) {
                    // History changes the underlying folder without changing a visible Gallery.
                    if self.gallery_view_active() {
                        self.request_folder_open(
                            path,
                            FolderIntent::OpenReplacing(
                                self.tabs.active_id(),
                                self.media_generation,
                                false,
                            ),
                        );
                    } else {
                        self.open_folder_path(path);
                    }
                }
            }
            Undo | Redo => {
                board.surface.crop = None;
                scene.history(command == Redo);
            }
            SelectAll if let Some(crop) = &mut board.surface.crop => {
                crop.selection = Some(UnitRect::FULL)
            }
            SelectAll => scene.selected = scene.layers.iter().map(|l| l.id).collect(),
            ClearSelection if board.surface.crop.is_some() => board.surface.crop = None,
            ClearSelection => scene.selected.clear(),
            ApplyCrop => board.surface.toggle_crop(scene),
            RotateClockwise
            | RotateCounterclockwise
            | RotateFineClockwise
            | RotateFineCounterclockwise
            | FlipHorizontal
            | FlipVertical
            | IncreaseReferenceOpacity
            | DecreaseReferenceOpacity
            | ReferenceFront
            | ReferenceBack
            | ArrangeReference
            | ResetReferenceTransform
            | RemoveReference => {
                board.surface.crop = None;
                scene.change(command);
            }
            FitReferenceSelection | ZoomSelection | FitToWindow => {
                scene.fit(view, command != FitToWindow)
            }
            ZoomIn | ZoomOut | ActualSize => {
                scene.previous = None;
                let factor = match command {
                    ZoomIn => 1.25,
                    ZoomOut => 0.8,
                    _ => {
                        1. / (scene.camera.zoom
                            * self
                                .ui_context
                                .as_ref()
                                .map_or(1., egui::Context::pixels_per_point))
                    }
                };
                scene.camera.zoom_at(view, view.center(), factor);
            }
            _ => return false,
        }
        self.request_redraw();
        true
    }
    pub(super) fn draw_reference(&mut self, ui: &mut egui::Ui, actions: &mut Vec<UiAction>) {
        let enabled = self.view_input_allowed(ui.ctx());
        let sampling = self.image_sampling();
        let board = &mut self.reference;
        // A loaded document starts fitted even if the empty surface was already
        // laid out while reading. Explicit drops keep their world-space anchor.
        if std::mem::take(&mut board.pending_fit) {
            board.scene.fit(ui.max_rect(), false);
            ui.ctx().request_repaint();
        }
        board.surface.display.set_notify(&self.notify);
        let empty = board.scene.layers.is_empty();
        board.surface.show(
            ui,
            &mut board.scene,
            &mut self.image_texture_cache,
            sampling,
            enabled && !empty,
        );
        if board.title_dirty != board.dirty() {
            board.title_dirty = board.dirty();
            self.refresh_title();
        }
        if empty && !self.reference.busy {
            self.reference_start(ui, enabled, actions);
        }
    }
    pub(super) fn reference_notice(&self) -> Option<String> {
        let b = &self.reference;
        if let Some(opacity) = b.surface.opacity(&b.scene) {
            return Some(format!(
                "{} · {:.0}%",
                Text::ReferenceOpacity.in_language(self.language()),
                opacity * 100.
            ));
        }
        if b.surface.crop.is_some() {
            return Some(Text::ReferenceCrop.in_language(self.language()).into());
        }
        None
    }
    pub(super) fn reference_status(&self) -> String {
        let b = &self.reference;
        format!(
            "{} · {} / {}",
            Text::Reference.in_language(self.language()),
            b.selected(),
            b.len()
        )
    }
}
