//! Short-lived, versioned transfer between primary processes. The journal is
//! private to this update. It never authorizes writes to paths in the journal.
use super::*;
use std::fs;
use std::io::{Read, Write};
use towavue_runtime_windows::{FileOperationSource, PastedImage, RetainedSource};

pub(crate) const KEY: &str = "TOWAVUE_RESTART_SESSION";
const LIMIT: usize = 16 * 1024 * 1024;
const HEADER: &str = "towavue-restart-1";
type Result<T> = std::io::Result<T>;

fn invalid() -> std::io::Error {
    std::io::ErrorKind::InvalidData.into()
}

pub(crate) struct Bundle {
    pub token: String,
    dir: PathBuf,
    files: Vec<PathBuf>,
    pub keep: bool,
}

impl Drop for Bundle {
    fn drop(&mut self) {
        if !self.keep {
            for file in &self.files {
                let _ = fs::remove_file(file);
            }
            let _ = fs::remove_file(self.dir.join("tabs"));
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

enum Document {
    Gallery,
    Settings,
    Media(TabTarget),
}
mod view;
pub(crate) use view::View;

struct Entry {
    view: Option<View>,
    document: Document,
    history: EditHistory,
    original: Option<RetainedSource>,
    version: Option<FileOperationSource>,
    cursor: Option<(MediaTime, bool)>,
}

struct Window {
    selected: usize,
    tabs: Vec<Entry>,
}

pub(super) struct Snapshot(Vec<Window>);

impl Snapshot {
    pub(super) fn capture(host: &WindowHost) -> Result<Self> {
        let mut windows = Vec::new();
        for (&key, app) in &host.windows {
            // A deleted document's recovery controls depend on a live Shell
            // transaction. Keep that window open until recovery is resolved.
            if !app.deleted_sources.is_empty() {
                return Err(invalid());
            }
            let active = app.tabs.active_id().ok_or_else(invalid)?;
            let only_boards = app.tabs.tab_ids().all(|id| app.tabs.is_reference(id));
            let ids = app
                .tabs
                .tab_ids()
                .filter(|id| !app.tabs.is_reference(*id) || (only_boards && *id == active));
            let mut selected = 0;
            let mut tabs = Vec::new();
            for id in ids {
                if id == active {
                    selected = tabs.len();
                }
                // Reference documents are not part of the automatic session.
                // A window containing only boards resumes with one Gallery.
                let document = if Some(id) == app.tabs.gallery() || app.tabs.is_reference(id) {
                    Document::Gallery
                } else if Some(id) == app.tabs.keyboard_settings() {
                    Document::Settings
                } else {
                    Document::Media(
                        app.tabs
                            .tabs()
                            .iter()
                            .find(|t| t.id == id)
                            .ok_or_else(invalid)?
                            .target
                            .clone(),
                    )
                };
                let cursor = if app.displayed_tab == Some(id) && app.session.is_some() {
                    Some((app.current_position(), app.state == PlaybackState::Playing))
                } else if let Some(saved) = app.retained_playback.get(&id) {
                    Some((saved.position(), false))
                } else {
                    app.restart_positions.get(&id).copied()
                };
                tabs.push(Entry {
                    view: View::capture(app, id),
                    document,
                    history: app.edits.get(&id).cloned().unwrap_or_default(),
                    original: app.source_backings.get(&id).cloned(),
                    version: app.source_versions.get(&id).cloned().flatten(),
                    cursor,
                });
            }
            windows.push(Window { selected, tabs });
            // The first window receives the saved placement and the startup
            // activation request. Preserve peer order and the journal format.
            if Some(key) == host.last_active_window {
                windows.rotate_right(1);
            }
        }
        Ok(Self(windows))
    }

    // Run storage and identity checks on a worker while the short exit guard
    // holds the tab set. On any error Drop removes only this attempt's files.
    pub(super) fn store(self, token: String) -> Result<Bundle> {
        let dir = directory(&token)?;
        fs::create_dir(&dir)?;
        let mut bundle = Bundle {
            token,
            dir,
            files: vec![],
            keep: false,
        };
        let mut originals = BTreeMap::new();
        let mut out = format!("{HEADER}\n");
        for window in self.0 {
            out.push_str(&format!("window\t{}\n", window.selected));
            for tab in window.tabs {
                let (kind, path) = match &tab.document {
                    Document::Gallery => ("gallery", None),
                    Document::Settings => ("settings", None),
                    Document::Media(target) => (
                        match target {
                            TabTarget::UntitledImage => "paste",
                            _ => match target.media_kind() {
                                MediaKind::Image => "image",
                                MediaKind::Audio => "audio",
                                MediaKind::Video => "video",
                            },
                        },
                        target.current_path(),
                    ),
                };
                let path = path
                    .map_or(Some(""), Path::to_str)
                    .filter(|p| !p.contains(['\t', '\n', '\r', '\0']))
                    .ok_or_else(invalid)?;
                let version = if path.is_empty() {
                    if kind == "paste" && tab.original.is_none() {
                        return Err(invalid());
                    }
                    String::new()
                } else {
                    let now =
                        FileOperationSource::capture(Path::new(path)).map_err(|_| invalid())?;
                    if let Some(expected) = &tab.version {
                        if expected.restart_stamp() != now.restart_stamp() {
                            return Err(invalid());
                        }
                    } else if tab.history.is_dirty() && tab.original.is_none() {
                        return Err(invalid());
                    }
                    numbers(&now.restart_stamp())
                };
                let backing = if let Some(original) = tab.original {
                    let src = original.original_path();
                    if let Some(name) = originals.get(src) {
                        String::clone(name)
                    } else {
                        let ext = src
                            .extension()
                            .and_then(|v| v.to_str())
                            .ok_or_else(invalid)?;
                        let name = format!("{}.{}", originals.len(), ext);
                        let dest = backing_path(&bundle.dir, &name)?;
                        bundle.files.push(dest.clone());
                        if fs::hard_link(src, &dest).is_err() {
                            fs::copy(src, &dest)?;
                            fs::File::options().write(true).open(&dest)?.sync_all()?;
                        }
                        originals.insert(src.to_owned(), name.clone());
                        name
                    }
                } else {
                    String::new()
                };
                let cursor = tab
                    .cursor
                    .map(|(time, playing)| {
                        format!("{},{}", time.as_nanoseconds(), u8::from(playing))
                    })
                    .unwrap_or_default();
                let words = tab.history.restart_journal();
                let media = match &tab.document {
                    Document::Media(target) => target.media_kind(),
                    _ => MediaKind::Image,
                };
                if EditHistory::from_restart_journal(&words, media).as_ref() != Some(&tab.history) {
                    return Err(invalid());
                }
                let history = numbers(&words);
                let view = tab
                    .view
                    .map(|v| v.encode())
                    .transpose()?
                    .unwrap_or_default();
                out.push_str(&format!(
                    "{kind}\t{path}\t{version}\t{backing}\t{cursor}\t{history}\t{view}\n"
                ));
                if out.len() > LIMIT {
                    return Err(invalid());
                }
            }
        }
        out.push_str("end\n");
        if out.len() > LIMIT {
            return Err(invalid());
        }
        let mut file = fs::File::create_new(bundle.dir.join("tabs"))?;
        file.write_all(out.as_bytes())?;
        file.sync_all()?;
        Ok(bundle)
    }
}

fn numbers<T: ToString>(items: &[T]) -> String {
    items
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

pub(super) fn token() -> Result<String> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| invalid())?;
    Ok(format!("{:08x}{:032x}", std::process::id(), now.as_nanos()))
}

fn directory(token: &str) -> Result<PathBuf> {
    if token.len() != 40 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    Ok(std::env::temp_dir().join(format!("towavue-restart-{token}")))
}

fn backing_path(dir: &Path, name: &str) -> Result<PathBuf> {
    let (id, ext) = name.split_once('.').ok_or_else(invalid)?;
    if id.parse::<usize>().is_err()
        || ext.is_empty()
        || !ext.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return Err(invalid());
    }
    Ok(dir.join(name))
}

fn read(token: String) -> Result<(Bundle, Vec<Window>)> {
    let dir = directory(&token)?;
    if !fs::symlink_metadata(&dir)?.is_dir()
        || dir.canonicalize()?.parent() != Some(std::env::temp_dir().canonicalize()?.as_path())
    {
        return Err(invalid());
    }
    let mut data = String::new();
    fs::File::open(dir.join("tabs"))?
        .take(LIMIT as u64 + 1)
        .read_to_string(&mut data)?;
    let mut lines = data.strip_suffix("end\n").ok_or_else(invalid)?.lines();
    if data.len() > LIMIT || !data.ends_with('\n') || lines.next() != Some(HEADER) {
        return Err(invalid());
    }
    let mut originals = BTreeMap::new();
    let mut windows: Vec<Window> = vec![];
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        if let ["window", selected] = fields.as_slice() {
            windows.push(Window {
                selected: selected.parse().map_err(|_| invalid())?,
                tabs: vec![],
            });
            continue;
        }
        let [kind, path, stamp, backing, cursor, words, view] = fields[..] else {
            return Err(invalid());
        };
        let path = PathBuf::from(path);
        let document = match kind {
            "gallery" => Document::Gallery,
            "settings" => Document::Settings,
            "paste" if !backing.is_empty() => Document::Media(TabTarget::UntitledImage),
            "image" | "video" => Document::Media(TabTarget::Media {
                path: path.clone(),
                kind: if kind == "image" {
                    MediaKind::Image
                } else {
                    MediaKind::Video
                },
            }),
            "audio" => Document::Media(TabTarget::AudioFolder {
                folder: path.parent().ok_or_else(invalid)?.to_owned(),
                current: path.clone(),
            }),
            _ => return Err(invalid()),
        };
        let version = if path.as_os_str().is_empty() {
            None
        } else {
            let file = FileOperationSource::capture(&path).map_err(|_| invalid())?;
            if numbers(&file.restart_stamp()) != stamp {
                return Err(invalid());
            }
            Some(file)
        };
        let original = if backing.is_empty() {
            None
        } else {
            let src = backing_path(&dir, backing)?;
            if !originals.contains_key(&src) {
                let file = FileOperationSource::capture(&src).map_err(|_| invalid())?;
                originals.insert(
                    src.clone(),
                    RetainedSource::reopen_snapshot(&file).map_err(|_| invalid())?,
                );
            }
            originals.get(&src).cloned()
        };
        let cursor = if cursor.is_empty() {
            None
        } else {
            let (time, playing) = cursor.split_once(',').ok_or_else(invalid)?;
            Some((
                MediaTime::from_nanoseconds(time.parse().map_err(|_| invalid())?),
                playing == "1",
            ))
        };
        let media = if let Document::Media(target) = &document {
            target.media_kind()
        } else {
            MediaKind::Image
        };
        let words = words
            .split(',')
            .map(str::parse)
            .collect::<std::result::Result<Vec<i64>, _>>()
            .map_err(|_| invalid())?;
        let history = EditHistory::from_restart_journal(&words, media).ok_or_else(invalid)?;
        windows.last_mut().ok_or_else(invalid)?.tabs.push(Entry {
            document,
            original,
            version,
            cursor,
            view: (!view.is_empty()).then(|| View::decode(view)).transpose()?,
            history,
        });
    }
    if windows.is_empty() || windows.iter().any(|w| w.selected >= w.tabs.len()) {
        return Err(invalid());
    }
    Ok((
        Bundle {
            dir,
            token,
            files: originals.into_keys().collect(),
            keep: true,
        },
        windows,
    ))
}

pub(crate) struct Restore {
    window: Window,
    // Cleanup requires positive acknowledgement by every window. An early
    // return, startup failure or dropped pending window leaves recovery intact.
    remaining: Arc<std::sync::Mutex<(usize, Bundle)>>,
}

impl WindowHost {
    pub(crate) fn resume_update(&mut self, token: String) -> Result<()> {
        let (bundle, windows) = read(token)?;
        let remaining = Arc::new(std::sync::Mutex::new((windows.len(), bundle)));
        let mut keys: Vec<_> = self.windows.keys().copied().collect();
        while keys.len() < windows.len() {
            keys.push(self.add_application(None).map_err(|_| invalid())?);
        }
        for (key, window) in keys.into_iter().zip(windows) {
            let app = self.windows.get_mut(&key).ok_or_else(invalid)?;
            app.restart_window = Some(Restore {
                window,
                remaining: remaining.clone(),
            });
        }
        Ok(())
    }
}

impl<N: Fn(AppEvent) + Send + Sync + 'static> Application<N> {
    pub(crate) fn restore_window(&mut self, restore: Restore) -> Result<()> {
        let gallery = self.tabs.open_gallery();
        let mut ids = Vec::new();
        for tab in restore.window.tabs {
            let id = match tab.document {
                Document::Gallery => gallery,
                Document::Settings => self.tabs.open_keyboard_settings(),
                Document::Media(TabTarget::UntitledImage) => {
                    let pasted = PastedImage::reopen(tab.original.ok_or_else(invalid)?)
                        .map_err(|_| invalid())?;
                    self.open_pasted_image(pasted).map_err(|_| invalid())?;
                    let id = self.tabs.active_id().ok_or_else(invalid)?;
                    self.edits.insert(id, tab.history);
                    self.refresh_image_edits();
                    if let Some(view) = tab.view {
                        self.restore_update_view(view);
                    }
                    id
                }
                Document::Media(target) => {
                    let id = self.tabs.open_target(target);
                    self.seed_tab_preferences(id);
                    self.edits.insert(id, tab.history);
                    self.source_versions.insert(id, tab.version);
                    if let Some(original) = tab.original {
                        self.source_backings.insert(id, original);
                    }
                    if let Some(view) = tab.view {
                        self.restart_views.insert(id, view);
                    }
                    if let Some(cursor) = tab.cursor {
                        self.restart_positions.insert(id, cursor);
                    }
                    id
                }
            };
            ids.push(id);
        }
        if !ids.contains(&gallery) {
            self.tabs.take_gallery(gallery);
        }
        for (index, &id) in ids.iter().enumerate() {
            self.tabs.reorder(id, index);
        }
        let active = ids[restore.window.selected];
        self.tabs.activate(active);
        if let Some(tab) = self.tabs.active() {
            if self.displayed_tab != Some(active) {
                self.load_document(
                    tab.target.current_path().map(Path::to_owned),
                    tab.target.media_kind(),
                    false,
                );
            }
        } else {
            self.retain_image_tab();
            self.clear_active_media();
            self.refresh_gallery_source();
        }
        let mut guard = restore.remaining.lock().map_err(|_| invalid())?;
        guard.0 -= 1;
        if guard.0 == 0 {
            guard.1.keep = false;
        }
        Ok(())
    }
}
