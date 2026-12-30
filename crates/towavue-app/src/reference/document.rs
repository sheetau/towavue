use super::*;
use towavue_runtime_windows::{FileOperationSource, ReferenceLayer, SaveAsTarget};

/// The UI thread owns all windows. Weak reservations also cover pending reads
/// and Save As, without retaining a closed tab or a failed destination.
#[derive(Clone, Default)]
pub(crate) struct Registry {
    paths: std::rc::Rc<std::cell::RefCell<Vec<std::sync::Weak<PathBuf>>>>,
    pub store: Arc<ReferenceStore>,
}

impl Registry {
    pub fn reserve(&self, path: &Path) -> Option<Arc<PathBuf>> {
        let mut paths = self.paths.borrow_mut();
        paths.retain(|item| item.strong_count() > 0);
        if paths
            .iter()
            .filter_map(|item| item.upgrade())
            .any(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        {
            return None;
        }
        let path = Arc::new(path.to_owned());
        paths.push(Arc::downgrade(&path));
        Some(path)
    }
}

pub(crate) struct Saving {
    pub _worker: LatestTask,
    pub continuation: Option<GuardedAction>,
    pub destination: Arc<PathBuf>,
}

fn has_media(path: &Path, cancelled: impl Fn() -> bool) -> bool {
    path.parent()
        .and_then(|p| p.read_dir().ok())
        .is_some_and(|mut entries| {
            entries.any(|entry| {
                cancelled()
                    || entry.is_ok_and(|e| {
                        MediaKind::from_path(&e.path()).is_some()
                            && e.file_type().is_ok_and(|t| t.is_file())
                    })
            })
        })
}

pub(crate) enum FileResult {
    Read(std::io::Result<(FileOperationSource, Vec<ReferenceLayer>, bool)>),
    Saved(std::io::Result<(FileOperationSource, bool)>, u64),
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn tab_dirty(&self, id: TabId) -> bool {
        self.board(id).is_some_and(Board::dirty)
            || self.edits.get(&id).is_some_and(EditHistory::is_dirty)
    }

    pub(crate) fn reference_at(&self, path: &Path) -> Option<TabId> {
        self.tabs.tab_ids().find(|&id| {
            self.board(id)
                .and_then(|b| b.path.as_deref())
                .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        })
    }

    pub(crate) fn open_reference_path(&mut self, path: PathBuf) {
        if let Some(id) = self.reference_at(&path) {
            self.activate_tab(id);
            return;
        }
        let Some(lease) = self.reference_registry.reserve(&path) else {
            (self.notify)(AppEvent::FocusReference(path));
            return;
        };
        let worker = match LatestTask::new("reference-open") {
            Ok(w) => w,
            Err(e) => {
                self.set_status(e.to_string());
                return;
            }
        };
        self.open_reference();
        let id = self.tabs.reference().expect("new Reference");
        let board = &mut self.reference;
        board.path = Some(path.clone());
        board.lease = Some(lease);
        board.busy = true;
        let store = board.store.clone();
        let notify = self.notify.clone();
        worker.submit(move |cancel| {
            let result =
                towavue_runtime_windows::read_reference(&path, &store, || cancel.is_cancelled())
                    .map(|(source, layers)| {
                        let media = has_media(&path, || cancel.is_cancelled());
                        (source, layers, media)
                    });
            if !cancel.is_cancelled() {
                notify(AppEvent::ReferenceDocument(id, FileResult::Read(result)));
            }
        });
        board.loader = Some(worker);
        self.refresh_title();
    }

    pub(crate) fn save_reference(
        &mut self,
        save_as: bool,
        continuation: Option<GuardedAction>,
    ) -> bool {
        let Some(id) = self.tabs.reference() else {
            return false;
        };
        if self.reference.busy || self.reference_save.is_some() {
            return false;
        }
        if !save_as && let Some(source) = self.reference.source.clone() {
            return self.start_reference_save(SaveAsTarget::Existing(source), continuation);
        }
        let suggested_name = self
            .reference
            .path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(
                || "Untitled.ref".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            );
        self.begin_dialog(
            FileDialogKind::SaveReference { suggested_name },
            DialogIntent::SaveReference(id, continuation),
        )
    }

    pub(crate) fn start_reference_save(
        &mut self,
        target: SaveAsTarget,
        continuation: Option<GuardedAction>,
    ) -> bool {
        let Some(id) = self.tabs.reference() else {
            return false;
        };
        if self.reference.busy
            || self.reference_save.is_some()
            || !is_reference(target.path())
            || self
                .reference_at(target.path())
                .is_some_and(|owner| owner != id)
        {
            self.set_status(Text::SaveAsChooseAgain.in_language(self.language()).into());
            return false;
        }
        let Some(destination) = self
            .reference
            .lease
            .as_ref()
            .filter(|path| {
                path.as_os_str()
                    .eq_ignore_ascii_case(target.path().as_os_str())
            })
            .cloned()
            .or_else(|| self.reference_registry.reserve(target.path()))
        else {
            self.set_status(Text::SaveAsChooseAgain.in_language(self.language()).into());
            return false;
        };
        let worker = match LatestTask::new("reference-save") {
            Ok(w) => w,
            Err(e) => {
                self.set_status(e.to_string());
                return false;
            }
        };
        self.reference.cancel_drag();
        let revision = self.reference.scene.revision;
        let snapshot = self.reference.scene.document_layers();
        let notify = self.notify.clone();
        worker.submit(move |_| {
            let layers = snapshot
                .into_iter()
                .map(|l| ReferenceLayer {
                    image: l.image,
                    center: l.pose.center,
                    axes: l.pose.axes,
                    crop: l.pose.crop,
                    opacity: l.opacity,
                    vertical: l.vertical,
                })
                .collect::<Vec<_>>();
            let result = towavue_runtime_windows::write_reference(target, &layers).map(|source| {
                let media = has_media(source.path(), || false);
                (source, media)
            });
            notify(AppEvent::ReferenceDocument(
                id,
                FileResult::Saved(result, revision),
            ));
        });
        // Two saves can start without an idle frame between them.
        self.loading_progress = Default::default();
        self.reference_save = Some(Saving {
            _worker: worker,
            continuation,
            destination,
        });
        self.request_redraw();
        true
    }

    pub(crate) fn finish_reference_document(&mut self, id: TabId, result: FileResult) {
        let mut action = None;
        let source = match result {
            FileResult::Read(result) => {
                if !self.tabs.is_reference(id) {
                    return;
                }
                let (source, layers, media) = match result {
                    Ok(data) => data,
                    Err(error) => {
                        let title = self.reference_title(id);
                        self.remove_tab(id, false);
                        self.set_status(towavue_core::localization::formatted::open_failed(
                            self.language(),
                            &title,
                            &error.to_string(),
                        ));
                        return;
                    }
                };
                let board = if self.reference_id == Some(id) {
                    &mut self.reference
                } else if let Some(board) = self.parked_references.get_mut(&id) {
                    board
                } else {
                    return;
                };
                board.scene = Scene::from_layers(
                    layers
                        .into_iter()
                        .enumerate()
                        .map(|(i, l)| scene::Layer {
                            id: i as u64 + 1,
                            image: l.image,
                            pose: scene::Pose {
                                center: l.center,
                                axes: l.axes,
                                crop: l.crop,
                            },
                            opacity: l.opacity,
                            vertical: l.vertical,
                        })
                        .collect(),
                );
                board.busy = false;
                board.pending_fit = true;
                if media {
                    board.media_folder = source.path().parent().map(Path::to_owned);
                    board.folder_mode = true;
                }
                self.pump_reference_imports(id);
                source
            }
            FileResult::Saved(result, revision) => {
                let Some(Saving {
                    continuation,
                    destination,
                    ..
                }) = self.reference_save.take()
                else {
                    return;
                };
                if self.reference_id != Some(id) {
                    return;
                }
                let (source, media) = match result {
                    Ok(source) => source,
                    Err(error) => {
                        self.pending_guard = continuation;
                        self.set_status(format!(
                            "{} — {error}",
                            Text::SaveAsChooseAgain.in_language(self.language())
                        ));
                        return;
                    }
                };
                if self.reference.folder.is_none() {
                    let folder = source.path().parent().filter(|_| media).map(Path::to_owned);
                    if self.reference.media_folder != folder {
                        self.reference.media_folder = folder;
                        self.reference.folder_mode = media;
                        if self.thumbnail_view_open {
                            self.thumbnail_header.set_gallery(!media);
                            self.refresh_reference_folder();
                        }
                    }
                }
                self.reference.lease = Some(destination);
                self.reference.saved_revision = revision;
                if self.reference.scene.revision == revision {
                    self.reference.scene.mark_saved();
                } else {
                    self.reference.scene.matches_saved = false;
                }
                action = continuation;
                if let Some(recent) = &self.recent_files
                    && let Some(parent) = source.path().parent()
                {
                    recent.record_saved_folder(parent.to_owned());
                }
                source
            }
        };
        if let Some(recent) = &self.recent_files {
            recent.record(source.path().to_owned());
        }
        let board = if self.reference_id == Some(id) {
            &mut self.reference
        } else if let Some(board) = self.parked_references.get_mut(&id) {
            board
        } else {
            return;
        };
        board.path = Some(source.path().to_owned());
        board.source = Some(source);
        self.refresh_title();
        self.request_redraw();
        if let Some(action) = action {
            self.request_guarded(action);
        }
    }
}
