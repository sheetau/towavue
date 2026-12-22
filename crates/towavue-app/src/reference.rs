//! A window-local, temporary board. Its layers own immutable pixels, never file targets.
use super::*;
use egui::{Pos2, Rect, Vec2};
use localization::Text;
mod arrange;
mod crop;
mod scene;
mod surface;
#[cfg(test)]
mod tests;
use scene::Scene;
use towavue_runtime_windows::{ReferenceImage, ReferenceStore};
mod display;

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
    scene: Scene,
    surface: surface::Surface,
    store: Arc<ReferenceStore>,
    loader: Option<LatestTask>,
    queue: VecDeque<Request>,
    busy: bool,
    pub folder: Option<FolderSnapshot>,
    // A browsing location only. Layers never depend on this directory.
    pub origin: Option<PathBuf>,
    pub saved_strip: Option<Box<filmstrip::View>>,
    pub reopen_strip: bool,
    pub folder_mode: bool,
    pending_fit: bool,
    pub history: path_history::History,
}

impl Board {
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
    pub fn pending(&self) -> bool {
        self.busy || self.len() != 0
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(super) fn reference_active(&self) -> bool {
        self.tabs.reference().is_some() && self.tabs.reference() == self.tabs.active_id()
    }
    // Reference has no retained media document. Park its live viewport before
    // the shared browser changes tab owners, including a switch to Gallery.
    pub(super) fn park_reference_strip(&mut self, reopen: bool) {
        if self.filmstrip_open
            && self.tabs.reference().is_some()
            && self.filmstrip_browser.tab == self.tabs.reference()
        {
            self.reference.saved_strip = Some(Box::new(self.filmstrip.take_view()));
            self.reference.reopen_strip = reopen;
        }
    }

    pub(super) fn reference_folder(&self) -> Option<&Path> {
        self.reference
            .folder
            .as_ref()
            .map(|f| f.folder_path.as_path())
            .or_else(|| self.reference.origin.as_deref().and_then(Path::parent))
            .or_else(|| self.recent_folders.first().map(PathBuf::as_path))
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
        if !self.filmstrip_open {
            self.restore_reference_strip();
        }
        if self.filmstrip_gallery() {
            self.toggle_filmstrip_gallery();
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

    pub(super) fn open_reference_strip(&mut self) {
        self.restore_reference_strip();
        if let Some(folder) = self.reference_folder() {
            self.request_folder_open(
                folder.to_owned(),
                FolderIntent::OpenReplacing(self.tabs.active_id(), self.media_generation, false),
            );
        }
        self.refresh_gallery_source();
    }

    fn restore_reference_strip(&mut self) {
        self.filmstrip_browser
            .switch_tab(self.tabs.active_id(), self.ui_context.as_ref());
        self.filmstrip_browser
            .set_gallery(!self.reference.folder_mode);
        self.filmstrip_open = true;
        self.reference.reopen_strip = false;
        self.filmstrip.filter_changed();
        if let Some(view) = self.reference.saved_strip.take() {
            self.filmstrip.restore_view(*view);
        } else {
            self.filmstrip.focus_current();
        }
    }
    pub(super) fn open_reference(&mut self) {
        if let Some(id) = self.tabs.reference() {
            self.activate_tab(id);
        } else {
            self.tabs.open_reference();
            self.cancel_hold_speed();
            self.retain_image_tab();
            self.retain_playback_tab();
            self.clear_active_media();
        }
        self.request_redraw();
    }
    pub(super) fn add_reference_tab(&mut self, id: TabId) {
        let image = if self.displayed_tab == Some(id) {
            if self.image_loading || self.image_edit_pending || self.image_handoff.is_some() {
                return;
            }
            self.image.as_ref()
        } else {
            self.retained_images.get(&id).and_then(|t| t.image.as_ref())
        };
        if let Some(image) = image {
            let pixels = image.decoded.clone();
            let materialized = if self.displayed_tab == Some(id) {
                self.image_materialized
            } else {
                self.retained_images
                    .get(&id)
                    .is_some_and(|t| t.materialized)
            };
            let transform = (!materialized).then(|| {
                ImageTransform::new(
                    pixels.dimensions(),
                    self.edits.get(&id).map_or(&[][..], EditHistory::operations),
                )
            });
            let origin = self
                .tabs
                .tabs()
                .iter()
                .find(|tab| tab.id == id)
                .and_then(|t| t.target.current_path())
                .map(Path::to_owned);
            self.open_reference();
            self.reference_snapshot(pixels, transform, origin);
        } else if let Some(path) = self
            .tabs
            .tabs()
            .iter()
            .find(|t| t.id == id && t.target.media_kind() == MediaKind::Image)
            .and_then(|t| t.target.current_path())
            .map(Path::to_owned)
        {
            self.open_reference();
            self.reference_paths(vec![path], None);
        }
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
        let Some(id) = self.tabs.reference() else {
            return;
        };
        let board = &mut self.reference;
        if board.busy {
            return;
        }
        let Some(request) = board.queue.pop_front() else {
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
        if self.tabs.reference() != Some(id) {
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
        let board = &mut self.reference;
        if !batch.images.is_empty() && board.origin.is_none() {
            board.origin = batch.origin;
        }
        if !batch.images.is_empty() && board.scene.layers.is_empty() {
            board.pending_fit = batch.anchor.is_none();
        }
        if !batch.images.is_empty() {
            board.cancel();
        }
        board.scene.insert(
            batch.images,
            batch.anchor,
            board.surface.view,
            batch.transform,
        );
        self.request_redraw();
    }

    pub(super) fn reference_command(&mut self, command: CommandId) -> bool {
        use CommandId::*;
        if command == OpenReference {
            self.open_reference();
            return true;
        }
        if command == AddToReference {
            if let Some(id) = self.tabs.active_id() {
                self.add_reference_tab(id);
            }
            return true;
        }
        if !self.reference_active() {
            return false;
        }
        let board = &mut self.reference;
        let scene = &mut board.scene;
        let view = board.surface.view;
        match command {
            HistoryBack | HistoryForward => {
                if let Some(path) = board.history.step_folder(command == HistoryForward) {
                    self.open_folder_path(path);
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
    pub(super) fn draw_reference(&mut self, ui: &mut egui::Ui) {
        let enabled = self.view_input_allowed(ui.ctx());
        let sampling = self.image_sampling();
        let board = &mut self.reference;
        // An image tab can add a layer before the canvas has ever been laid out.
        // Explicit drops already have a world-space anchor and must not recenter.
        if std::mem::take(&mut board.pending_fit) && ui.max_rect() != board.surface.view {
            board.scene.fit(ui.max_rect(), false);
            ui.ctx().request_repaint();
        }
        board.surface.display.set_notify(&self.notify);
        board.surface.show(
            ui,
            &mut board.scene,
            &mut self.image_texture_cache,
            sampling,
            enabled,
            board.busy,
        );
    }
    pub(super) fn reference_status(&self) -> String {
        let b = &self.reference;
        if b.busy {
            return Text::LoadingImages.in_language(self.language()).into();
        }
        if let Some(opacity) = b.surface.opacity(&b.scene) {
            return format!(
                "{} · {:.0}%",
                Text::ReferenceOpacity.in_language(self.language()),
                opacity * 100.
            );
        }
        if b.surface.crop.is_some() {
            return Text::ReferenceCrop.in_language(self.language()).into();
        }
        format!(
            "{} · {} / {}",
            Text::Reference.in_language(self.language()),
            b.selected(),
            b.len()
        )
    }
}
