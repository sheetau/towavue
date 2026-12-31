//! Internal routing for a single locally owned ThumbnailView drag. OLE still
//! advertises COPY only. External targets never authorize a source mutation.
use super::*;
use crate::file_operations::{DragPlace, Kind, Pending};
use std::sync::OnceLock;
use towavue_runtime_windows::{FileOperationAction, FileOperationSource};

pub(crate) struct Transfer {
    // None on the source. A receiver retains its own return tab separately
    // from the sending window's tab namespace and shares only this drag's lease.
    pub(crate) sender: Option<crate::window_host::WindowKey>,
    source: PathBuf,
    place: Option<DragPlace>,
    origin: TabId,
    // Only a folder drag has a file-operation context. Gallery can preview
    // Reference tabs but never starts inspection or offers a filesystem drop.
    original: Option<PathBuf>,
    paths: Vec<PathBuf>,
    version: Arc<OnceLock<Vec<FileOperationSource>>>,
    preview: Option<(TabId, bool)>,
    dwell: Option<(Hover, Instant)>,
    destination: Option<Destination>,
}

#[derive(Clone, PartialEq, Eq)]
enum Hover {
    Tab(TabId),
    Menu(egui::Id),
}

struct Destination {
    tab: TabId,
    generation: u64,
    bounds: egui::Rect,
    folder: PathBuf,
    pinned: bool,
    copy: bool,
    scale: f32,
}

#[derive(Clone)]
enum Hit {
    Tab(TabId),
    Menu(egui::Id),
    Folder {
        path: PathBuf,
        bounds: egui::Rect,
        pinned: bool,
    },
}

fn key() -> egui::Id {
    egui::Id::new("thumbnail_view-file-destination")
}

pub(crate) fn pointer(ctx: &Context) -> Option<egui::Pos2> {
    ctx.data(|data| data.get_temp::<egui::Pos2>(key()))
}

fn record(ctx: &Context, hit: Hit) {
    ctx.data_mut(|data| data.insert_temp(key(), hit));
}

pub(crate) fn tab(ctx: &Context, rect: egui::Rect, id: TabId) -> bool {
    if pointer(ctx).is_some_and(|p| rect.contains(p)) {
        record(ctx, Hit::Tab(id));
        true
    } else {
        false
    }
}

pub(crate) fn over(response: &egui::Response) -> bool {
    response.enabled()
        && pointer(&response.ctx).is_some_and(|p| {
            response.interact_rect.contains(p)
                && response.ctx.layer_id_at(p) == Some(response.layer_id)
        })
}

pub(crate) fn crumb(response: &egui::Response, folder: &Path) {
    if folder_target(response, folder, false) {
        response.ctx.highlight_widget(response.id);
    }
}

pub(crate) fn pin(response: &egui::Response, folder: &Path) -> bool {
    folder_target(response, folder, true)
}

fn folder_target(response: &egui::Response, folder: &Path, pinned: bool) -> bool {
    if !over(response) {
        return false;
    }
    record(
        &response.ctx,
        Hit::Folder {
            path: folder.to_owned(),
            bounds: response.interact_rect,
            pinned,
        },
    );
    true
}

pub(crate) fn arrow(response: &egui::Response) -> bool {
    if !over(response) {
        return false;
    }
    record(
        &response.ctx,
        Hit::Menu(egui::Popup::default_response_id(response)),
    );
    true
}

const TAB_DELAY: Duration = Duration::from_millis(500);

impl Transfer {
    fn matches_drop(&self, events: &[WindowEvent]) -> bool {
        events.len()==self.paths.len() && events.iter().zip(&self.paths).all(|(event,expected)| matches!(event,WindowEvent::DroppedFile(actual) if actual==expected))
    }

    pub(super) fn over_folder(&self, point: egui::Pos2) -> bool {
        self.destination
            .as_ref()
            .is_some_and(|dest| dest.bounds.contains(point))
    }

    pub(crate) fn receiver(&self, sender: crate::window_host::WindowKey, origin: TabId) -> Self {
        Self {
            sender: Some(sender),
            place: self.place.clone().map(|mut place| {
                place.sender = Some(sender);
                place
            }),
            origin,
            original: self.original.clone(),
            source: self.source.clone(),
            paths: self.paths.clone(),
            version: self.version.clone(),
            preview: None,
            dwell: None,
            destination: None,
        }
    }
    pub(crate) fn same_drag(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.version, &other.version)
    }

    pub(crate) fn tab_progress(&self, now: Instant) -> Option<(TabId, f32)> {
        let (Hover::Tab(id), start) = self.dwell.as_ref()? else {
            return None;
        };
        Some((
            *id,
            (now.duration_since(*start).as_secs_f32() / TAB_DELAY.as_secs_f32()).min(1.),
        ))
    }

    fn dwell(&mut self, next: Option<Hover>, now: Instant) -> Option<Hover> {
        let Some(next) = next else {
            self.dwell = None;
            return None;
        };
        let delay = match next {
            Hover::Tab(_) => TAB_DELAY,
            Hover::Menu(_) => Duration::from_millis(350),
        };
        if let Some((old, start)) = &self.dwell
            && *old == next
        {
            return (now.duration_since(*start) >= delay).then_some(next);
        }
        self.dwell = Some((next, now));
        None
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn owns_transfer(&self, path: &Path) -> Option<&Transfer> {
        self.file_drop.transfer.as_ref().filter(|transfer| {
            transfer.sender.is_none()
                && transfer.source == path
                && !self.exit_requested
                && if transfer.original.is_none() {
                    self.tabs.tab_ids().any(|tab| tab == transfer.origin)
                } else if self.tabs.is_reference(transfer.origin) {
                    self.file_drop.reference_source == Some(transfer.origin)
                        && self.board(transfer.origin).is_some_and(|board| {
                            board
                                .folder
                                .as_ref()
                                .map(|f| f.folder_path.as_path())
                                .or(board.media_folder.as_deref())
                                == transfer.original.as_deref()
                        })
                } else {
                    self.tabs.tabs().iter().any(|tab| {
                        tab.id == transfer.origin
                            && tab.target.current_path() == transfer.original.as_deref()
                    })
                }
        })
    }

    // Capture the visible order before hover navigation replaces the browser
    // projection. A hidden neighbour is still preferable to leaving the folder
    // when a filter shows just the dragged item.
    pub(crate) fn drag_neighbour(&self, path: &Path) -> Option<PathBuf> {
        let adjacent = |snapshot: &FolderSnapshot| {
            let index = snapshot.item_index(path)?;
            let selection = self.thumbnail_view.selected_files(path).unwrap_or_default();
            snapshot.items[index + 1..]
                .iter()
                .chain(snapshot.items[..index].iter().rev())
                .find(|item| !selection.contains(&item.path))
                .map(|item| item.path.clone())
        };
        self.thumbnail_header
            .snapshot()
            .and_then(adjacent)
            .or_else(|| self.folder_snapshot.as_ref().and_then(adjacent))
    }

    pub(crate) fn start_thumbnail_view_transfer(&mut self, path: &Path) {
        let reference = self.reference_active();
        if reference {
            self.file_drop.reference_source = self.tabs.active_id();
        }
        let Some(origin) = self.tabs.active_id() else {
            return;
        };
        let original = if self.gallery_view_active() {
            None
        } else if reference {
            let Some(folder) = self.reference_folder() else {
                return;
            };
            Some(folder)
        } else {
            let Some(file) = self.tabs.active().and_then(|tab| tab.target.current_path()) else {
                return;
            };
            Some(file)
        };
        let version = Arc::new(OnceLock::new());
        let captured = version.clone();
        // Do not stall drag start on network or removable media. No folder
        // operation can be offered until the original identity is known.
        let paths = self
            .thumbnail_view
            .selected_files(path)
            .map_or_else(|| vec![path.to_owned()], <[PathBuf]>::to_vec);
        if original.is_some() {
            let _ = towavue_runtime_windows::inspect_file_operation_sources(
                paths.clone(),
                move |result| {
                    if let Ok(source) = result {
                        let _ = captured.set(source);
                    }
                },
            );
        }
        self.file_drop.transfer = Some(Transfer {
            sender: None,
            origin,
            place: original
                .filter(|file| !reference && paths.iter().any(|p| p == *file))
                .and_then(|file| self.drag_neighbour(file))
                .map(|next| DragPlace {
                    sender: None,
                    tab: origin,
                    next,
                }),
            original: original.map(Path::to_owned),
            source: path.to_owned(),
            paths,
            version,
            preview: None,
            dwell: None,
            destination: None,
        });
        // Parking clears the marquee, so capture the complete selection first.
        if reference {
            self.close_thumbnail_view();
        }
    }

    pub(crate) fn begin_transfer_frame(&self, ctx: &Context) {
        let point = match self.file_drop.pointer {
            DragPointer::Local(point)
                if self.file_drop.transfer.is_some()
                    && self.file_drop.hovering
                    && !self.modal_input_blocked()
                    && !self.palette_open =>
            {
                point
            }
            _ => None,
        };
        ctx.data_mut(|data| {
            data.remove::<Hit>(key());
            data.remove::<egui::Pos2>(key());
            if let Some(p) = point {
                data.insert_temp(key(), p);
            }
        });
    }

    pub(crate) fn transfer_body(&self, ctx: &Context, body: egui::Rect) {
        if !pointer(ctx).is_some_and(|p| body.contains(p))
            || egui::Popup::is_any_open(ctx)
            || self.pending_folder.is_some()
            || self.image_loading
            || self.state == PlaybackState::Loading
            || ctx.data(|data| data.get_temp::<Hit>(key()).is_some())
        {
            return;
        }
        if let Some(transfer) = &self.file_drop.transfer
            && (transfer.sender.is_some() || self.tabs.active_id() != Some(transfer.origin))
            && let Some(snapshot) = self.folder_snapshot.as_ref()
            && !snapshot.is_image_selection()
            && self.path.as_deref().and_then(Path::parent) == Some(snapshot.folder_path.as_path())
        {
            record(
                ctx,
                Hit::Folder {
                    path: snapshot.folder_path.clone(),
                    bounds: body,
                    pinned: false,
                },
            );
        }
    }

    pub(crate) fn update_transfer(&mut self, ctx: &Context) {
        let Some(mut transfer) = self.file_drop.transfer.take() else {
            return;
        };
        let over_folder = transfer.destination.take().is_some();
        let hit = ctx.data(|data| data.get_temp::<Hit>(key()));
        let hover = match &hit {
            Some(Hit::Tab(tab)) => Some(Hover::Tab(*tab)),
            Some(Hit::Menu(id)) => Some(Hover::Menu(*id)),
            None if transfer.sender.is_some()
                && self.thumbnail_view_open == self.reference_active()
                && pointer(ctx).is_some_and(|p| p.y > 32.0) =>
            {
                self.tabs.active_id().map(Hover::Tab)
            }
            _ => None,
        };
        let hover = hover.filter(|target| {
            transfer.original.is_some()
                || matches!(target, Hover::Tab(tab) if self.tabs.is_reference(*tab))
        });
        match transfer.dwell(hover, Instant::now()) {
            Some(Hover::Menu(id)) if !egui::Popup::is_id_open(ctx, id) => {
                egui::Popup::open_id(ctx, id);
                self.thumbnail_header.track_drop_menu(id);
                self.request_redraw();
            }
            Some(Hover::Tab(id))
                if (self.tabs.active_id() != Some(id)
                    || (transfer.sender.is_some()
                        && self.thumbnail_view_open == self.reference_active()))
                    && (self.tabs.is_reference(id)
                        || self
                            .tabs
                            .tabs()
                            .iter()
                            .any(|t| t.id == id && t.target.current_path().is_some()))
                    && !self.modal_input_blocked() =>
            {
                egui::Popup::close_all(ctx);
                self.restore_preview(&mut transfer);
                if transfer.sender.is_some() || transfer.origin != id {
                    self.activate_tab(id);
                    if self.tabs.active_id() == Some(id) {
                        transfer.preview = Some((id, self.thumbnail_view_open));
                        if self.reference_active() {
                            self.close_thumbnail_view();
                        } else if !self.thumbnail_view_open {
                            self.refresh_folder_snapshot();
                            self.thumbnail_view.focus_current();
                            self.thumbnail_view_open = true;
                        }
                    }
                }
                self.request_redraw();
            }
            _ => {}
        }
        if let Some(native) = &self.native_file_drop {
            let copy = native.drag_control();
            if let Some(Hit::Folder {
                path: folder,
                bounds,
                pinned,
            }) = hit
                && !self.reference_active()
                && !self.gallery_view_active()
                && let Some(tab) = self.tabs.active_id()
                && transfer.original.is_some()
                && transfer.version.get().is_some()
                && (copy || transfer.paths.iter().all(|p| p.parent() != Some(&folder)))
                && self.active_export.is_none()
                && !self.image_edit_pending
                && !self.image_loading
                && self.state != PlaybackState::Loading
            {
                native.describe_folder(
                    &transfer.source,
                    &crate::folder_navigation::folder_name(&folder),
                    copy,
                );
                transfer.destination = Some(Destination {
                    tab,
                    generation: self.media_generation,
                    bounds,
                    folder,
                    pinned,
                    copy,
                    scale: ctx.pixels_per_point(),
                });
            } else {
                native.describe_single_file(
                    &transfer.source,
                    self.drop_label(&transfer.source)
                        .in_language(self.language()),
                );
            }
        }
        let waiting = transfer
            .tab_progress(Instant::now())
            .is_some_and(|(tab, fraction)| fraction < 1. && self.tabs.active_id() != Some(tab));
        if waiting || over_folder != transfer.destination.is_some() {
            self.request_redraw();
        }
        self.file_drop.transfer = Some(transfer);
        self.sync_file_drop_policy();
    }

    fn restore_preview(&mut self, transfer: &mut Transfer) {
        if let Some((id, was_open)) = transfer.preview.take()
            && self.tabs.active_id() == Some(id)
            && self.tabs.tab_ids().any(|tab| tab == transfer.origin)
        {
            if !was_open {
                self.close_thumbnail_view();
            } else if self.reference_active() && !self.thumbnail_view_open {
                self.open_reference_browser();
            }
            self.activate_tab(transfer.origin);
        }
    }

    pub(crate) fn leave_transfer(&mut self, finished: bool) {
        if let Some(mut transfer) = self.file_drop.transfer.take() {
            self.restore_preview(&mut transfer);
            if let Some(ctx) = &self.ui_context {
                egui::Popup::close_all(ctx);
                ctx.data_mut(|d| {
                    d.remove::<egui::Pos2>(key());
                    d.remove::<Hit>(key());
                });
            }
            if !finished && transfer.sender.is_none() {
                transfer.dwell = None;
                transfer.destination = None;
                self.file_drop.transfer = Some(transfer);
            }
            self.request_redraw();
        }
    }

    // A canvas drop accepts only a layer. Never fall through to a folder
    // action or restore the preview tab after a successful placement.
    fn drop_on_reference(&mut self, path: &Path) {
        let point = self
            .file_drop
            .position
            .zip(self.ui_context.as_ref())
            .map(|((x, y), ctx)| pos2(x as f32, y as f32) / ctx.pixels_per_point());
        let valid = self.file_drop.transfer.as_ref().is_some_and(|transfer| {
            transfer.source == path
                && (transfer.sender.is_some() || self.owns_transfer(path).is_some())
        });
        if valid
            && !self.thumbnail_view_open
            && !self.modal_input_blocked()
            && !self.palette_open
            && let Some(transfer) = self.file_drop.transfer.as_ref()
            && transfer
                .paths
                .iter()
                .all(|p| MediaKind::from_path(p) == Some(MediaKind::Image))
            && let Some(at) = point.filter(|p| self.reference.contains(*p))
        {
            let paths = transfer.paths.clone();
            self.file_drop.transfer = None;
            self.file_drop.reference_source = None;
            self.reference_paths(paths, Some(at));
        } else {
            self.leave_transfer(true);
        }
    }

    pub(crate) fn try_transfer(&mut self, events: &[WindowEvent]) -> bool {
        let [WindowEvent::DroppedFile(path), ..] = events else {
            return false;
        };
        let Some(transfer) = &self.file_drop.transfer else {
            return false;
        };
        let Some(copy) = self
            .native_file_drop
            .as_ref()
            .and_then(|native| native.take_local_drop())
        else {
            return false;
        };
        // A single OLE drop owns the whole selection. Never let a suffix
        // fall through to tab creation after consuming a folder destination.
        if !transfer.matches_drop(events) {
            self.leave_transfer(true);
            return true;
        }
        if self.reference_canvas_drop() {
            self.drop_on_reference(path);
            return true;
        }
        if self.reference_active() {
            self.file_drop.transfer = None;
            return false;
        }
        let Some(dest) = &transfer.destination else {
            self.leave_transfer(true);
            return false;
        };
        let Some((x, y)) = self.file_drop.position else {
            self.leave_transfer(true);
            return true;
        };
        let point = pos2(x as f32, y as f32) / dest.scale;
        if !dest.bounds.contains(point) {
            self.leave_transfer(true);
            return false;
        }
        let current = path == &transfer.source
            && self.tabs.active_id() == Some(dest.tab)
            && self.media_generation == dest.generation
            && self.thumbnail_view_open
            && (!dest.pinned
                || (!self.gallery_view_active() && self.pinned_folders().contains(&dest.folder)))
            && copy == dest.copy
            && !self.modal_input_blocked()
            && !self.palette_open
            && self
                .ui_context
                .as_ref()
                .is_some_and(|ctx| ctx.pixels_per_point() == dest.scale)
            && (transfer.sender.is_some() || self.owns_transfer(path).is_some());
        if !current {
            self.leave_transfer(true);
            return true;
        }
        let Some(mut sources) = transfer.version.get().cloned() else {
            self.leave_transfer(true);
            return true;
        };
        let place = (!copy).then(|| transfer.place.clone()).flatten();
        if !sources
            .iter()
            .map(FileOperationSource::path)
            .eq(transfer.paths.iter().map(PathBuf::as_path))
        {
            self.leave_transfer(true);
            return true;
        }
        if place.is_some() {
            // Moving the displayed file can change the active tab's reader.
            // Return to its neighbour only after the other items have moved.
            sources.sort_by_key(|s| Some(s.path()) == transfer.original.as_deref());
        }
        let mut remaining = VecDeque::from(sources);
        let Some(source) = remaining.pop_front() else {
            self.leave_transfer(true);
            return true;
        };
        let folder = dest.folder.clone();
        let tab = dest.tab;
        let Some(origin_path) = self.path.clone() else {
            self.leave_transfer(true);
            return true;
        };
        self.file_drop.transfer = None;
        if let Some(ctx) = &self.ui_context {
            egui::Popup::close_all(ctx);
        }
        self.file_operations.serial = self.file_operations.serial.wrapping_add(1);
        self.file_operations.continuation = false;
        self.file_operations.remaining = remaining;
        self.file_operations.last_place = place;
        self.file_operations.pending = Some(Pending {
            place: if self.file_operations.remaining.is_empty() {
                self.file_operations.last_place.take()
            } else {
                None
            },
            serial: self.file_operations.serial,
            tab,
            origin: crate::file_operations::Origin::Document(origin_path),
            path: source.path().to_owned(),
            instance: self.media_generation,
            kind: Kind::Move,
            source: None,
        });
        self.file_operations.ready = Some((
            source,
            if copy {
                FileOperationAction::CopyToFolder(folder)
            } else {
                FileOperationAction::MoveToFolder(folder)
            },
        ));
        self.request_redraw();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_hover_and_drop_imports_at_release_without_moving_the_file() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::transfer::tests::reference_hover_and_drop_imports_at_release_without_moving_the_file",
        ) else {
            return;
        };
        let source = root.join("still.bmp");
        crate::tab_transfer::tests::bitmap(&source);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut app = Application::new(None, move |event| {
            let _ = tx.send(event);
        })
        .expect("app");
        let ctx = fonts::test_context();
        app.ui_context = Some(ctx.clone());
        let board = app.tabs.open_reference();
        let other = app.tabs.open_new(root.join("other.jpg"), MediaKind::Image);
        let origin = crate::tab_transfer::tests::install(
            &mut app,
            source.clone(),
            crate::tab_transfer::tests::decoded(false),
        );
        app.thumbnail_view_open = true;
        let point = pos2(35., 15.);
        app.thumbnail_header.switch_tab(Some(origin), Some(&ctx));
        for (gallery, cancel) in [(false, true), (true, true), (true, false)] {
            app.thumbnail_header.set_gallery(gallery);
            app.start_thumbnail_view_transfer(&source);
            app.file_drop.hovering = true;
            app.file_drop.pointer = DragPointer::Local(Some(point));
            app.begin_transfer_frame(&ctx);
            if gallery {
                let transfer = app.file_drop.transfer.as_mut().expect("Gallery drag");
                assert!(transfer.original.is_none() && transfer.place.is_none());
                transfer.dwell = Some((Hover::Tab(other), Instant::now() - Duration::from_secs(1)));
                record(&ctx, Hit::Tab(other));
                app.update_transfer(&ctx);
                let transfer = app.file_drop.transfer.as_ref().expect("Gallery drag");
                assert!(transfer.dwell.is_none() && transfer.destination.is_none());
                assert_eq!(app.tabs.active_id(), Some(origin));
                assert_eq!(app.drop_label(&source), Text::OpenNewTab);
            }
            assert!(tab(
                &ctx,
                egui::Rect::from_center_size(point, egui::Vec2::splat(24.)),
                board
            ));
            app.file_drop.transfer.as_mut().expect("local drag").dwell =
                Some((Hover::Tab(board), Instant::now() - Duration::from_secs(1)));
            app.update_transfer(&ctx);
            assert!(app.reference_active() && !app.thumbnail_view_open);
            assert_eq!(app.drop_label(&source), Text::CommandAddToReference);
            if cancel {
                app.leave_transfer(true);
                assert_eq!(app.tabs.active_id(), Some(origin));
                assert!(app.thumbnail_view_open);
                assert_eq!(app.gallery_view_active(), gallery);
            }
        }
        app.file_drop.position = Some((231, 144));
        app.drop_on_reference(&source);
        assert!(app.file_drop.transfer.is_none());
        assert!(app.file_operations.ready.is_none() && app.file_operations.pending.is_none());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let event = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("import");
            if let AppEvent::ReferenceLoaded(id, batch) = event {
                assert_eq!(id, board);
                assert_eq!(
                    batch.anchor,
                    Some(pos2(231., 144.) / ctx.pixels_per_point() - egui::vec2(480., 270.))
                );
                app.finish_reference_load(id, batch);
                break;
            }
        }
        assert_eq!(app.reference.len(), 1);
        assert_eq!(app.reference.origin.as_ref(), Some(&source));
        assert_eq!(app.tabs.active_id(), Some(board));
        assert!(source.is_file());
        app.open_reference_browser();
        app.start_thumbnail_view_transfer(&source);
        assert!(!app.thumbnail_view_open);
        app.finish_file_drag();
        assert!(app.thumbnail_view_open);
        app.start_thumbnail_view_transfer(&source);
        app.file_drop.pointer = DragPointer::Local(Some(pos2(231., 144.)));
        assert!(app.file_insertion_pointer(&ctx).is_none());
        app.enqueue_dropped_path(source.clone());
        app.seal_dropped_paths();
        assert!(!app.thumbnail_view_open && app.reference_active());
        app.open_reference_browser();
        assert_eq!(
            app.drop_label(&source.with_extension("mp4")),
            Text::CommandAddToReference
        );
        app.start_thumbnail_view_transfer(&source);
        app.file_drop.pointer = DragPointer::Local(Some(point));
        assert_eq!(app.file_insertion_pointer(&ctx), Some(point));
        app.file_drop.position = Some((35, 15));
        let new_file = root.join("toolbar.bmp");
        crate::tab_transfer::tests::bitmap(&new_file);
        app.enqueue_dropped_path(new_file.clone());
        app.seal_dropped_paths();
        app.process_dropped_paths();
        assert_eq!(app.path.as_ref(), Some(&new_file));
        app.activate_tab(board);
        assert!(app.thumbnail_view_open);

        // A folder-backed board can lend its files to a media tab. The layer
        // itself and the unsaved board are never the source of a move.
        app.reference.media_folder = Some(root.clone());
        app.show_browser(false);
        app.start_thumbnail_view_transfer(&source);
        assert!(!app.thumbnail_view_open);
        assert!(
            app.owns_transfer(&source)
                .is_some_and(|t| t.place.is_none())
        );
        app.file_drop.hovering = true;
        app.file_drop.pointer = DragPointer::Local(Some(point));
        app.begin_transfer_frame(&ctx);
        assert!(tab(
            &ctx,
            egui::Rect::from_center_size(point, egui::Vec2::splat(24.)),
            origin
        ));
        app.file_drop
            .transfer
            .as_mut()
            .expect("folder transfer")
            .dwell = Some((Hover::Tab(origin), Instant::now() - Duration::from_secs(1)));
        app.update_transfer(&ctx);
        assert_eq!(app.tabs.active_id(), Some(origin));
        assert!(app.thumbnail_view_open && app.owns_transfer(&source).is_some());
        app.finish_file_drag();
        assert_eq!(app.tabs.active_id(), Some(board));
        assert!(app.thumbnail_view_open && !app.gallery_view_active());
        assert!(source.is_file());
    }

    #[test]
    fn folder_pin_drop_uses_only_visible_label_bounds_and_excludes_gallery() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::transfer::tests::folder_pin_drop_uses_only_visible_label_bounds_and_excludes_gallery",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let file = root.join("source.png");
        app.tabs.open_new(file.clone(), MediaKind::Image);
        app.path = Some(file);
        app.media_kind = Some(MediaKind::Image);
        app.thumbnail_view_open = true;
        let folder = root.join("destination");
        app.set_folder_pin(folder.clone(), true);
        let ctx = fonts::test_context();
        ctx.global_style_mut(chrome::style);
        let rail = egui::Rect::from_min_size(pos2(8., 30.), egui::vec2(20., 120.));
        let frame = |app: &mut Application<_>, y| {
            ctx.data_mut(|d| {
                d.remove::<Hit>(key());
                d.insert_temp(key(), pos2(18., y));
            });
            let _ = ctx.run_ui(egui::RawInput::default(), |_| {
                app.draw_pins(&ctx, rail, false, true, &mut Vec::new());
            });
            ctx.data(|d| d.get_temp::<Hit>(key()))
        };
        for _ in 0..3 {
            frame(&mut app, 50.);
        }
        assert!(
            frame(&mut app, 50.).is_none(),
            "Gallery is not a folder target"
        );
        assert!(
            matches!(frame(&mut app,130.),Some(Hit::Folder{path,bounds,pinned:true})
            if path==folder && bounds.bottom()<=rail.bottom())
        );
        assert!(frame(&mut app, 152.).is_none());
        app.thumbnail_header.set_gallery(true);
        assert!(frame(&mut app, 130.).is_none());
    }

    #[test]
    fn tab_preview_and_breadcrumb_dwell_do_not_carry_between_targets() {
        let Some(root) = crate::tests::isolated_test_root(
            "file_drop::transfer::tests::tab_preview_and_breadcrumb_dwell_do_not_carry_between_targets",
        ) else {
            return;
        };
        let mut app = Application::new(None, |_| {}).expect("app");
        let tab = app.tabs.open_new(root.join("a.jpg"), MediaKind::Image);
        let other = app.tabs.open_new(root.join("b.jpg"), MediaKind::Image);
        let mut t = Transfer {
            source: root.join("a.jpg"),
            paths: vec![root.join("a.jpg")],
            place: None,
            original: Some(root.join("a.jpg")),
            sender: None,
            origin: tab,
            version: Default::default(),
            preview: None,
            dwell: None,
            destination: None,
        };
        t.paths.push(root.join("b.jpg"));
        let events = [
            WindowEvent::DroppedFile(root.join("a.jpg")),
            WindowEvent::DroppedFile(root.join("b.jpg")),
        ];
        assert!(t.matches_drop(&events));
        assert!(!t.matches_drop(&events[..1]));
        t.paths.reverse();
        assert!(!t.matches_drop(&events));
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(t.dwell(Some(Hover::Tab(other)), at(0)).is_none());
        assert_eq!(t.tab_progress(at(250)), Some((other, 0.5)));
        for density in [1., 1.25, 2.] {
            let tab = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(124., 26.));
            let track = chrome::progress_track(tab, 3., density);
            assert_eq!(track.width(), 118.);
            assert!((track.height() * density - 1.).abs() < 0.001);
        }
        assert_eq!(t.tab_progress(at(505)), Some((other, 1.)));
        assert!(t.dwell(Some(Hover::Tab(other)), at(499)).is_none());
        assert!(t.dwell(Some(Hover::Tab(other)), at(500)) == Some(Hover::Tab(other)));
        let menu = Hover::Menu("crumb".into());
        assert!(t.dwell(Some(menu.clone()), at(501)).is_none());
        assert!(t.tab_progress(at(502)).is_none());
        assert!(t.dwell(None, at(800)).is_none());
        assert!(t.dwell(Some(menu.clone()), at(901)).is_none());
        assert!(t.dwell(Some(menu.clone()), at(1250)).is_none());
        assert!(t.dwell(Some(menu.clone()), at(1251)) == Some(menu));
        let ctx = fonts::test_context();
        let point = egui::pos2(50.0, 20.0);
        app.file_drop.hovering = true;
        app.file_drop.pointer = DragPointer::Local(Some(point));
        app.file_drop.transfer = Some(t);
        app.begin_transfer_frame(&ctx);
        assert_eq!(pointer(&ctx), Some(point));
        app.file_drop.hovering = false;
        app.begin_transfer_frame(&ctx);
        assert_eq!(pointer(&ctx), None);
    }
}
