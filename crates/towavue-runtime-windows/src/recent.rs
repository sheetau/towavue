use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

mod error;
pub use error::RecentFailure;
use error::invalid_reason;
use towavue_core::localization::Text;

mod commands;
mod pending;
#[cfg(test)]
mod removal_tests;
pub use commands::LIMIT as COMMAND_HISTORY_LIMIT;
use pending::Pending;

const FILE_LIMIT: usize = 10_000;
const FOLDER_LIMIT: usize = 40;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const HEADER: &str = "towavue recent files v4";
const KIND_HEADER: &str = "towavue recent files v3";
const TIMESTAMP_HEADER: &str = "towavue recent files v2";
const LEGACY_HEADER: &str = "towavue recent files v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RecentKind {
    File,
    Folder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub kind: RecentKind,
    /// Last open in UTC milliseconds since Unix epoch; legacy entries stay unknown.
    pub opened_at: Option<u64>,
}

impl RecentEntry {
    /// Convert at history delivery, not on each UI frame. No filesystem access.
    pub fn opened_month(&self) -> Option<(u16, u16)> {
        self.opened_date().map(|(year, month, _)| (year, month))
    }

    /// Local calendar date of the recorded visit; legacy dates remain unknown.
    pub fn opened_date(&self) -> Option<(u16, u16, u16)> {
        let ticks = self
            .opened_at?
            .checked_mul(10_000)?
            .checked_add(116_444_736_000_000_000)?;
        crate::file_details::local_date(ticks)
    }
}

pub struct RecentUpdate {
    /// None while a newer command edit is pending or its store is unavailable.
    pub commands: Option<Vec<towavue_core::CommandId>>,
    pub saved_folders: Vec<PathBuf>,
    pub entries: Vec<RecentEntry>,
    /// Explicitly removed derived folders, until a later serialized open restores them.
    pub hidden_folders: Vec<PathBuf>,
    pub gallery_entries: Vec<RecentEntry>,
    /// Gallery-only omissions. Persisted history and resume positions are untouched.
    pub missing_files: Vec<PathBuf>,
    pub error: Option<RecentFailure>,
}

#[derive(Default)]
struct Mailbox {
    saved_folders: Vec<PathBuf>,
    pending: Pending,
    gallery: Pending,
    commands: Vec<(towavue_core::CommandId, bool)>,
    clear: bool,
    refresh_gallery: bool,
    refresh_history: bool,
    completed: Option<RecentUpdate>,
    closed: bool,
}

impl Mailbox {
    fn history_pending_is_empty(&self) -> bool {
        self.pending.is_empty() && self.gallery.is_empty() && self.saved_folders.is_empty()
    }
}

pub struct RecentFiles {
    shared: Arc<(Mutex<Mailbox>, Condvar)>,
    worker: Option<JoinHandle<()>>,
    cancellation: crate::Cancellation,
}

impl RecentFiles {
    pub fn new(path: PathBuf, notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        Self::with_presence_probe(path, notify, |path| path.try_exists())
    }

    /// Validate new file visits with the same cached preview used by Gallery.
    /// Existing history and explicit folder visits are not decoded or removed.
    pub fn with_preview_cache(
        path: PathBuf,
        cache: crate::PreviewCache,
        scan_gallery: bool,
        notify: impl Fn() + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::with_probes(
            path,
            scan_gallery,
            notify,
            |path| path.try_exists(),
            move |path, cancellation| {
                towavue_core::MediaKind::from_path(path).is_some_and(|kind| {
                    cache
                        .cancellable(cancellation.clone())
                        .thumbnail_view(path, kind)
                        .is_ok()
                })
            },
        )
    }

    fn with_presence_probe(
        path: PathBuf,
        notify: impl Fn() + Send + 'static,
        exists: impl FnMut(&Path) -> std::io::Result<bool> + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::with_probes(path, true, notify, exists, |_, _| true)
    }

    fn with_probes(
        path: PathBuf,
        scan_gallery: bool,
        notify: impl Fn() + Send + 'static,
        mut exists: impl FnMut(&Path) -> std::io::Result<bool> + Send + 'static,
        mut previewable: impl FnMut(&Path, &crate::Cancellation) -> bool + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new((Mutex::new(Mailbox::default()), Condvar::new()));
        let worker_shared = Arc::clone(&shared);
        let cancellation = crate::Cancellation::default();
        let worker_cancellation = cancellation.clone();
        let worker = thread::Builder::new()
            .name("towavue-recent-files".into())
            .spawn(move || {
                let (mutex, ready) = &*worker_shared;
                let command_path = path.with_file_name("command-history.txt");
                let mut saved_pending = Vec::new();
                let mut saved_folders = Vec::new();
                let mut load_saved = true;
                let mut command_history = Vec::new();
                let mut command_pending = Vec::new();
                let mut load_commands = true;
                let mut load_files = true;
                let mut paths = Vec::new();
                let mut hidden_folders = Vec::new();
                let mut pending = Pending::default();
                let mut gallery = Pending::default();
                let mut archive = StoredHistory::default();
                let mut clear = false;
                // A direct media launch needs picker history, but no Gallery
                // source I/O until that view is actually activated.
                let mut refresh_gallery = scan_gallery;
                let mut initial_scan = true;
                let mut missing_files = Vec::new();
                loop {
                    // A successfully opened source must not retain an older missing mark.
                    let opened: HashSet<_> = gallery
                        .opens
                        .iter()
                        .map(|entry: &RecentEntry| &entry.path)
                        .chain(gallery.renames.iter().map(|(_, target)| target))
                        .collect();
                    missing_files.retain(|path| !opened.contains(path));
                    let file_error = if load_files
                        || clear
                        || !pending.is_empty()
                        || !gallery.is_empty()
                    {
                        match update_histories(&path, &pending, &mut gallery, clear, &mut archive) {
                            Ok(loaded) => {
                                paths = loaded.entries;
                                hidden_folders = loaded.hidden_folders;
                                load_files = false;
                                pending = Pending::default();
                                clear = false;
                                None
                            }
                            Err(error) => {
                                if clear {
                                    paths.clear();
                                    hidden_folders.clear();
                                }
                                apply_pending(&mut paths, &mut hidden_folders, &pending);
                                apply_pending(
                                    &mut archive.entries,
                                    &mut archive.hidden_folders,
                                    &gallery,
                                );
                                Some(error)
                            }
                        }
                    } else {
                        None
                    };
                    let mut commands_available = true;
                    let mut command_failure = None;
                    if load_commands || !command_pending.is_empty() {
                        match commands::update(&command_path, &command_pending) {
                            Ok(loaded) => {
                                command_history = loaded;
                                command_pending.clear();
                                load_commands = false;
                            }
                            Err(command_error) => {
                                commands_available = false;
                                command_failure = Some(command_error);
                            }
                        }
                    }
                    let saved_error = if load_saved || !saved_pending.is_empty() {
                        match update_saved_folders(&path, &saved_pending) {
                            Ok(folders) => {
                                saved_folders = folders;
                                saved_pending.clear();
                                load_saved = false;
                                None
                            }
                            Err(error) => Some(error),
                        }
                    } else {
                        None
                    };
                    let error = RecentFailure::new(file_error.or(saved_error), command_failure);
                    let retained: HashSet<_> =
                        archive.entries.iter().map(|entry| &entry.path).collect();
                    missing_files.retain(|path| retained.contains(path));
                    let publish = |missing_files: &[PathBuf]| {
                        let mut mailbox = mutex.lock().expect("recent mailbox");
                        if !mailbox.closed && !mailbox.clear && mailbox.history_pending_is_empty() {
                            mailbox.completed = Some(RecentUpdate {
                                commands: (commands_available && mailbox.commands.is_empty())
                                    .then(|| command_history.clone()),
                                saved_folders: saved_folders.clone(),
                                entries: paths.clone(),
                                hidden_folders: hidden_folders.clone(),
                                gallery_entries: archive.entries.clone(),
                                missing_files: missing_files.to_vec(),
                                error: error.clone(),
                            });
                            drop(mailbox);
                            notify();
                        }
                    };
                    // Deliver newest-first history before any source filesystem call.
                    // Keep the previous mask during refresh. At startup, report confirmed
                    // gaps near the front before a slow older path can stall the scan.
                    publish(&missing_files);
                    if refresh_gallery
                        && let Some(missing) = missing_paths(
                            &archive.entries,
                            || {
                                let mailbox = mutex.lock().expect("recent mailbox");
                                mailbox.closed
                                    || mailbox.clear
                                    || !mailbox.history_pending_is_empty()
                                    || !mailbox.commands.is_empty()
                            },
                            &mut exists,
                            |prefix| {
                                if initial_scan && prefix.len() > missing_files.len() {
                                    missing_files = prefix.to_vec();
                                    publish(&missing_files);
                                }
                            },
                        )
                    {
                        initial_scan = false;
                        if missing != missing_files {
                            missing_files = missing;
                            publish(&missing_files);
                        }
                        refresh_gallery = false;
                    }
                    let mut mailbox = ready
                        .wait_while(mutex.lock().expect("recent mailbox"), |mailbox| {
                            !mailbox.closed
                                && mailbox.history_pending_is_empty()
                                && !mailbox.clear
                                && mailbox.commands.is_empty()
                                && !mailbox.refresh_gallery
                                && !mailbox.refresh_history
                        })
                        .expect("recent mailbox");
                    if mailbox.history_pending_is_empty()
                        && mailbox.commands.is_empty()
                        && !mailbox.clear
                        && mailbox.closed
                    {
                        break;
                    }
                    for change in std::mem::take(&mut mailbox.commands) {
                        command_pending
                            .retain(|old: &(towavue_core::CommandId, bool)| old.0 != change.0);
                        command_pending.push(change);
                    }
                    let refresh = std::mem::take(&mut mailbox.refresh_gallery);
                    let reload_history = std::mem::take(&mut mailbox.refresh_history);
                    load_files |= refresh || reload_history;
                    load_commands |= reload_history;
                    load_saved |= reload_history;
                    for folder in std::mem::take(&mut mailbox.saved_folders) {
                        push_saved_folder(&mut saved_pending, folder);
                    }
                    refresh_gallery |= refresh;
                    if std::mem::take(&mut mailbox.clear) {
                        pending = Pending::default();
                        clear = true;
                    }
                    let mut incoming = std::mem::take(&mut mailbox.pending);
                    let mut gallery_incoming = std::mem::take(&mut mailbox.gallery);
                    drop(mailbox);
                    // No source IO or decoding holds the mailbox lock. Later clears/removals
                    // suppress publication and remain ordered after this batch. Validate only
                    // new opens, not retries of a failed history write or loaded archives.
                    let mut checked = std::collections::HashMap::new();
                    for batch in [&mut incoming, &mut gallery_incoming] {
                        batch.opens.retain(|entry| {
                            // Documents arrive only after a successful read or
                            // save. The media preview decoder cannot validate them.
                            entry.kind == RecentKind::Folder
                                || towavue_core::is_reference(&entry.path)
                                || *checked.entry(entry.path.clone()).or_insert_with(|| {
                                    previewable(&entry.path, &worker_cancellation)
                                })
                        });
                    }
                    gallery.merge(gallery_incoming);
                    pending.merge(incoming);
                }
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
            cancellation,
        })
    }

    /// Only palette activation enters MRU; menu/shortcut dispatch is not recorded.
    pub fn record_command(&self, command: towavue_core::CommandId) {
        self.queue_command(command, true);
    }

    pub fn remove_command(&self, command: towavue_core::CommandId) {
        self.queue_command(command, false);
    }

    fn queue_command(&self, command: towavue_core::CommandId, remember: bool) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        // One final operation per finite registered command, in last-action order.
        mailbox.commands.retain(|old| old.0 != command);
        mailbox.commands.push((command, remember));
        if let Some(completed) = &mut mailbox.completed {
            completed.commands = None;
        }
        ready.notify_one();
    }

    /// Remove only history; loaded tabs, resume positions and source files are untouched.
    pub fn remove(&self, path: PathBuf, kind: RecentKind) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        mailbox.gallery.remove(path.clone(), kind);
        mailbox.pending.remove(path, kind);
        mailbox.completed = None;
        ready.notify_one();
    }

    /// Retain the last-opened timestamp, position and independent picker membership.
    pub fn rename_file(&self, source: PathBuf, target: PathBuf) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        mailbox.gallery.rename(source.clone(), target.clone());
        mailbox.pending.rename(source, target);
        mailbox.completed = None;
        ready.notify_one();
    }

    pub fn remove_from_picker(&self, path: PathBuf, kind: RecentKind) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        mailbox.pending.remove(path, kind);
        mailbox.completed = None;
        ready.notify_one();
    }

    /// A passive visit spanning a picker clear still belongs in Gallery.
    pub fn record_visit(&self, path: PathBuf, include_picker: bool) {
        self.record_kind(path, RecentKind::File, include_picker);
    }

    pub fn record(&self, path: PathBuf) {
        self.record_kind(path, RecentKind::File, true);
    }

    pub fn record_saved_folder(&self, path: PathBuf) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        push_saved_folder(&mut mailbox.saved_folders, path);
        mailbox.completed = None;
        ready.notify_one();
    }

    pub fn record_folder(&self, path: PathBuf) {
        self.record_kind(path, RecentKind::Folder, true);
    }

    /// Reload both histories on picker entry; no source stat scan or polling timer.
    pub fn refresh(&self) {
        let (mutex, ready) = &*self.shared;
        mutex.lock().expect("recent mailbox").refresh_history = true;
        ready.notify_one();
    }

    /// Recheck Gallery on activation, never on the UI thread or every redraw.
    /// Only confirmed absence hides a card; IO errors retain it and a later check
    /// can restore a reconnected or recreated source without losing its history.
    pub fn refresh_gallery(&self) {
        let (mutex, ready) = &*self.shared;
        mutex.lock().expect("recent mailbox").refresh_gallery = true;
        ready.notify_one();
    }

    /// Clear the two picker lists. Gallery visits, including queued visits, survive.
    pub fn clear(&self) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        mailbox.pending = Pending::default();
        mailbox.completed = None;
        mailbox.clear = true;
        ready.notify_one();
    }

    fn record_kind(&self, path: PathBuf, kind: RecentKind, include_picker: bool) {
        let entry = RecentEntry {
            path,
            kind,
            opened_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|time| u64::try_from(time.as_millis()).ok()),
        };
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("recent mailbox");
        if include_picker {
            mailbox.pending.record(entry.clone());
        }
        if kind != RecentKind::File || !towavue_core::is_reference(&entry.path) {
            mailbox.gallery.record(entry);
        }
        mailbox.completed = None;
        ready.notify_one();
    }

    pub fn take_completed(&self) -> Option<RecentUpdate> {
        self.shared
            .0
            .lock()
            .expect("recent mailbox")
            .completed
            .take()
    }
}

impl Drop for RecentFiles {
    fn drop(&mut self) {
        // Stop native preview work and owned helper processes before joining. An
        // unverified visit is omitted on shutdown; accepted history still drains.
        self.cancellation.cancel();
        let (mutex, ready) = &*self.shared;
        mutex.lock().expect("recent mailbox").closed = true;
        ready.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn trim_pending(pending: &mut Vec<RecentEntry>) {
    // Pending opens are oldest first; keep each group's newest bounded set.
    pending.reverse();
    trim_entries(pending);
    pending.reverse();
}

fn trim_entries(entries: &mut Vec<RecentEntry>) {
    let mut files = 0;
    let mut folders = 0;
    entries.retain(|entry| {
        let count = match entry.kind {
            RecentKind::File => &mut files,
            RecentKind::Folder => &mut folders,
        };
        *count += 1;
        *count <= entry_limit(entry.kind)
    });
}

fn entry_limit(kind: RecentKind) -> usize {
    match kind {
        RecentKind::File => FILE_LIMIT,
        RecentKind::Folder => FOLDER_LIMIT,
    }
}

fn remember(paths: &mut Vec<RecentEntry>, pending: &[RecentEntry]) {
    let previous = std::mem::take(paths);
    // Later queued opens win ties; existing unknown-date order remains stable.
    paths.extend(pending.iter().rev().cloned());
    paths.extend(previous);
    paths.sort_by_key(|entry| std::cmp::Reverse(entry.opened_at));
    let mut seen = HashSet::with_capacity(paths.len());
    paths.retain(|entry| seen.insert(entry.path.clone()));
    trim_entries(paths);
}

fn missing_paths(
    paths: &[RecentEntry],
    mut interrupted: impl FnMut() -> bool,
    exists: &mut impl FnMut(&Path) -> std::io::Result<bool>,
    mut report: impl FnMut(&[PathBuf]),
) -> Option<Vec<PathBuf>> {
    let mut missing = Vec::new();
    for (index, entry) in paths
        .iter()
        .filter(|entry| entry.kind == RecentKind::File)
        .enumerate()
    {
        // Do not make an open, clear or shutdown wait for the entire archive.
        // An individual synchronous filesystem query can still block on Windows.
        if interrupted() {
            return None;
        }
        if matches!(exists(&entry.path), Ok(false)) {
            missing.push(entry.path.clone());
            if missing.len() == 1 {
                report(&missing);
            }
        }
        // Bound extra history snapshots independently of archive size.
        if index == 63 && missing.len() > 1 {
            report(&missing);
        }
    }
    Some(missing)
}

#[derive(Clone, Default)]
struct StoredHistory {
    entries: Vec<RecentEntry>,
    hidden_folders: Vec<PathBuf>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct PickerCounts {
    pub images: usize,
    pub videos: usize,
    pub audio: usize,
    pub other: usize,
    pub folders: usize,
}

/// Count the persisted picker snapshot on the native dialog worker. The file
/// is replaced atomically, and a missing store represents an empty history.
pub(crate) fn picker_counts(path: &Path) -> Result<PickerCounts, RecentFailure> {
    use towavue_core::MediaKind;
    let history = read_history(path).map_err(RecentFailure::from)?;
    let mut counts = PickerCounts::default();
    let mut folders = HashSet::new();
    for entry in &history.entries {
        match entry.kind {
            RecentKind::File => {
                match MediaKind::from_path(&entry.path) {
                    Some(MediaKind::Image) => counts.images += 1,
                    Some(MediaKind::Video) => counts.videos += 1,
                    Some(MediaKind::Audio) => counts.audio += 1,
                    None => counts.other += 1,
                }
                if let Some(parent) = entry.path.parent() {
                    folders.insert(parent);
                }
            }
            RecentKind::Folder => {
                folders.insert(entry.path.as_path());
            }
        }
    }
    for folder in &history.hidden_folders {
        folders.remove(folder.as_path());
    }
    counts.folders = folders.len();
    Ok(counts)
}

#[cfg(test)]
fn read(path: &Path) -> std::io::Result<Vec<RecentEntry>> {
    Ok(read_history(path)?.entries)
}

fn read_history(path: &Path) -> std::io::Result<StoredHistory> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(StoredHistory::default());
        }
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_BYTES {
        return Err(invalid_reason(Text::RecentHistorySize));
    }
    let mut lines = text.lines();
    let header = lines.next();
    if !matches!(
        header,
        Some(HEADER | KIND_HEADER | TIMESTAMP_HEADER | LEGACY_HEADER)
    ) {
        return Err(invalid_reason(Text::RecentHistoryFormat));
    }
    let mut paths = Vec::new();
    let mut hidden_folders = Vec::new();
    let mut hidden_seen = HashSet::new();
    let mut seen = HashSet::new();
    let mut files = 0;
    let mut folders = 0;
    for line in lines {
        if header == Some(HEADER)
            && let Some(value) = line.strip_prefix("H\t")
        {
            let folder = PathBuf::from(value);
            if !folder.is_absolute() || value.contains('\0') || hidden_folders.len() >= FILE_LIMIT {
                return Err(invalid_reason(Text::RecentRemovedFolder));
            }
            if hidden_seen.insert(folder.clone()) {
                hidden_folders.push(folder);
            }
            continue;
        }
        let (kind, line) = if matches!(header, Some(HEADER | KIND_HEADER)) {
            match line.split_once('\t') {
                Some(("F", rest)) => (RecentKind::File, rest),
                Some(("D", rest)) => (RecentKind::Folder, rest),
                _ => {
                    return Err(invalid_reason(Text::RecentEntryKind));
                }
            }
        } else {
            (RecentKind::File, line)
        };
        let (opened_at, value) = if header == Some(LEGACY_HEADER) {
            (None, line)
        } else {
            let (stamp, value) = line
                .split_once('\t')
                .ok_or_else(|| invalid_reason(Text::RecentTimestampEntry))?;
            let stamp = if stamp == "-" {
                None
            } else {
                Some(
                    stamp
                        .parse::<u64>()
                        .ok()
                        .filter(|value| *value <= 253_402_300_799_999)
                        .ok_or_else(|| invalid_reason(Text::RecentTimestamp))?,
                )
            };
            (stamp, value)
        };
        let path = PathBuf::from(value);
        let count = match kind {
            RecentKind::File => &mut files,
            RecentKind::Folder => &mut folders,
        };
        if !path.is_absolute() || line.contains('\0') || *count == entry_limit(kind) {
            return Err(invalid_reason(Text::RecentEntry));
        }
        if seen.insert(path.clone()) {
            *count += 1;
            paths.push(RecentEntry {
                path,
                kind,
                opened_at,
            });
        }
    }
    Ok(StoredHistory {
        entries: paths,
        hidden_folders,
    })
}

#[cfg(test)]
fn update(path: &Path, entries: &[RecentEntry], clear: bool) -> std::io::Result<Vec<RecentEntry>> {
    let folder_visibility = entries
        .iter()
        .filter_map(|entry| match entry.kind {
            RecentKind::File => entry.path.parent().map(|path| (path.to_path_buf(), true)),
            RecentKind::Folder => Some((entry.path.clone(), true)),
        })
        .collect();
    let pending = Pending {
        opens: entries.to_vec(),
        folder_visibility,
        ..Default::default()
    };
    Ok(update_pending(path, &pending, clear)?.entries)
}

fn apply_pending(
    paths: &mut Vec<RecentEntry>,
    hidden_folders: &mut Vec<PathBuf>,
    pending: &Pending,
) {
    if pending.is_empty() {
        return;
    }
    for (source, target) in &pending.renames {
        // Keep the source's position even if the destination has stale history.
        if paths
            .iter()
            .any(|entry| entry.kind == RecentKind::File && entry.path == *source)
        {
            paths.retain_mut(|entry| {
                if entry.kind == RecentKind::File && entry.path == *source {
                    entry.path.clone_from(target);
                    true
                } else {
                    entry.path != *target
                }
            });
        }
    }
    let removals: HashSet<_> = pending
        .removals
        .iter()
        .map(|(path, kind)| (path.as_path(), *kind))
        .collect();
    paths.retain(|entry| !removals.contains(&(entry.path.as_path(), entry.kind)));
    remember(paths, &pending.opens);
    let mut references = 0;
    paths.retain(|entry| {
        if entry.kind == RecentKind::File && towavue_core::is_reference(&entry.path) {
            references += 1;
            references <= 10
        } else {
            true
        }
    });
    let mut hidden: HashSet<_> = std::mem::take(hidden_folders).into_iter().collect();
    for (folder, visible) in &pending.folder_visibility {
        if *visible {
            hidden.remove(folder);
        } else {
            hidden.insert(folder.clone());
        }
    }
    // Only file-derived folders need an exclusion after their explicit entry is removed.
    // The bound follows retained file history, without deleting any child entries.
    let parents: HashSet<_> = paths
        .iter()
        .filter(|entry| entry.kind == RecentKind::File)
        .filter_map(|entry| entry.path.parent())
        .collect();
    hidden.retain(|folder| parents.contains(folder.as_path()));
    hidden_folders.extend(hidden);
    hidden_folders.sort();
}

fn lock_history(path: &Path) -> std::io::Result<File> {
    let parent = path
        .parent()
        .ok_or_else(|| invalid_reason(Text::RecentHistoryParent))?;
    fs::create_dir_all(parent)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}

// Pending folders are oldest first. The persisted and published lists are newest first.
fn push_saved_folder(folders: &mut Vec<PathBuf>, path: PathBuf) {
    folders.retain(|old| !old.as_os_str().eq_ignore_ascii_case(path.as_os_str()));
    folders.push(path);
    if folders.len() > 5 {
        folders.remove(0);
    }
}

fn update_saved_folders(path: &Path, pending: &[PathBuf]) -> std::io::Result<Vec<PathBuf>> {
    let _lock = lock_history(path)?;
    let saved_path = path.with_extension("saved-folders.txt");
    let mut history = read_history(&saved_path)?;
    let mut folders = Vec::new();
    for entry in history.entries.drain(..).rev() {
        push_saved_folder(&mut folders, entry.path);
    }
    for folder in pending {
        push_saved_folder(&mut folders, folder.clone());
    }
    folders.reverse();
    if !pending.is_empty() {
        history.entries = folders
            .iter()
            .map(|folder| RecentEntry {
                path: folder.clone(),
                kind: RecentKind::Folder,
                opened_at: None,
            })
            .collect();
        write_history(&saved_path, &history)?;
    }
    Ok(folders)
}

fn update_histories(
    path: &Path,
    picker: &Pending,
    gallery: &mut Pending,
    clear_picker: bool,
    archive: &mut StoredHistory,
) -> std::io::Result<StoredHistory> {
    // Serialize migration and both stores with the original cross-window lock.
    // Preserve the legacy data before a picker mutation can discard it.
    let _lock = lock_history(path)?;
    let archive_path = path.with_extension("gallery.txt");
    let migrated = archive_path.try_exists()?;
    let legacy = if migrated {
        None
    } else {
        Some(read_history(path)?)
    };
    let mut loaded = match &legacy {
        Some(history) => history.clone(),
        None => read_history(&archive_path)?,
    };
    if !gallery.is_empty() || (!migrated && (clear_picker || !picker.is_empty())) {
        apply_pending(&mut loaded.entries, &mut loaded.hidden_folders, gallery);
        write_history(&archive_path, &loaded)?;
    }
    // A failed picker write may be retried after another window edits Gallery.
    // Never replay an archive edit that has already reached disk.
    *archive = loaded;
    *gallery = Pending::default();
    let mut recent = match (clear_picker, legacy) {
        (true, _) => StoredHistory::default(),
        (false, Some(history)) => history,
        (false, None) => read_history(path)?,
    };
    if clear_picker || !picker.is_empty() {
        apply_pending(&mut recent.entries, &mut recent.hidden_folders, picker);
        write_history(path, &recent)?;
    }
    Ok(recent)
}

#[cfg(test)]
fn update_pending(path: &Path, pending: &Pending, clear: bool) -> std::io::Result<StoredHistory> {
    let _lock = lock_history(path)?;
    let mut history = if clear {
        StoredHistory::default()
    } else {
        read_history(path)?
    };
    if pending.is_empty() && !clear {
        return Ok(history);
    }
    apply_pending(&mut history.entries, &mut history.hidden_folders, pending);
    write_history(path, &history)?;
    Ok(history)
}

fn write_history(path: &Path, history: &StoredHistory) -> std::io::Result<()> {
    let paths = &history.entries;
    let mut text = format!("{HEADER}\n");
    for item in paths {
        if item
            .opened_at
            .is_some_and(|stamp| stamp > 253_402_300_799_999)
        {
            return Err(invalid_reason(Text::RecentTimestampRange));
        }
        let value = item
            .path
            .to_str()
            .filter(|value| !value.contains(['\n', '\r', '\0']))
            .filter(|_| item.path.is_absolute())
            .ok_or_else(|| invalid_reason(Text::RecentPathEncoding))?;
        text.push_str(match item.kind {
            RecentKind::File => "F\t",
            RecentKind::Folder => "D\t",
        });
        if let Some(stamp) = item.opened_at {
            text.push_str(&stamp.to_string());
        } else {
            text.push('-');
        }
        text.push('\t');
        text.push_str(value);
        text.push('\n');
    }
    for folder in &history.hidden_folders {
        let value = folder
            .to_str()
            .filter(|value| !value.contains(['\n', '\r', '\0']))
            .filter(|_| folder.is_absolute())
            .ok_or_else(|| invalid_reason(Text::RecentRemovedFolderEncoding))?;
        text.push_str("H\t");
        text.push_str(value);
        text.push('\n');
    }
    if text.len() as u64 > MAX_BYTES {
        return Err(invalid_reason(Text::RecentHistorySize));
    }
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_extension(format!("{}.{}.tmp", std::process::id(), nonce));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_history_bypasses_media_previews_and_keeps_ten_picker_entries() {
        let path = fixture("reference-documents");
        let recent =
            RecentFiles::with_probes(path.clone(), false, || {}, |_| Ok(true), |_, _| false)
                .expect("worker");
        for i in 0..12 {
            recent.record(path.with_file_name(format!("{i}.ref")));
        }
        recent.record(path.with_file_name("bad.png"));
        drop(recent);
        let entries = read(&path).expect("picker history");
        assert_eq!(entries.len(), 10);
        assert!(entries[0].path.ends_with("11.ref"));
        assert!(entries[9].path.ends_with("2.ref"));
        assert!(
            read(&path.with_extension("gallery.txt"))
                .expect("gallery")
                .is_empty()
        );
        clean(&path);
    }

    #[test]
    fn preview_validation_registers_valid_files_without_publishing_invalid_visits() {
        let path = fixture("preview-validation");
        let root = path.parent().expect("owned root");
        let valid = root.join("valid.png");
        let corrupt = root.join("corrupt.png");
        let unsupported = root.join("unsupported.txt");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([20, 40, 60, 255]))
            .save(&valid)
            .expect("valid image");
        fs::write(&corrupt, b"invalid image").expect("corrupt fixture");
        fs::write(&unsupported, b"unsupported").expect("unsupported fixture");
        let cache = crate::PreviewCache::new(root.join("cache")).expect("cache");
        let (tx, rx) = std::sync::mpsc::channel();
        let recent = RecentFiles::with_preview_cache(path.clone(), cache, true, move || {
            let _ = tx.send(());
        })
        .expect("worker");
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("initial history");
        recent.take_completed();
        recent.record(corrupt.clone());
        recent.record(unsupported.clone());
        recent.record(valid.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            rx.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("validated visit");
            if let Some(update) = recent.take_completed() {
                assert!(
                    !update
                        .entries
                        .iter()
                        .any(|entry| entry.path == corrupt || entry.path == unsupported)
                );
                if update.entries.iter().any(|entry| entry.path == valid) {
                    break;
                }
            }
        }
        drop(recent);
        let saved = read(&path).expect("saved history");
        assert_eq!(
            saved.iter().map(|entry| &entry.path).collect::<Vec<_>>(),
            [&valid]
        );
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn slow_preview_does_not_hold_mailbox_or_resurrect_a_cleared_visit() {
        let path = fixture("preview-clear");
        let media = path.with_file_name("image.png");
        let (start_tx, start_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let (tx, rx) = std::sync::mpsc::channel();
        let recent = RecentFiles::with_probes(
            path.clone(),
            true,
            move || {
                let _ = tx.send(());
            },
            |_| Ok(true),
            move |_, _| {
                start_tx.send(()).expect("validation started");
                release_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("release validation");
                true
            },
        )
        .expect("worker");
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("initial history");
        recent.take_completed();
        recent.record(media);
        start_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("in-flight preview");
        recent.clear();
        assert!(recent.take_completed().is_none());
        release_tx.send(()).expect("release");
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("cleared history");
        assert!(
            recent
                .take_completed()
                .expect("cleared snapshot")
                .entries
                .is_empty()
        );
        drop(recent);
        assert!(read(&path).expect("saved history").is_empty());
        clean(&path);
    }

    #[test]
    fn recent_worker_preserves_both_invalid_histories_and_localizes_shared_failures() {
        use std::error::Error;
        use towavue_core::localization::Language;
        let path = fixture("localized-failures");
        let commands = path.with_file_name("command-history.txt");
        fs::write(&path, b"unknown files").expect("files fixture");
        fs::write(&commands, b"unknown commands").expect("commands fixture");
        let media = path.with_file_name("source.png");
        fs::write(&media, b"untouched media").expect("owned source");
        let (send, receive) = std::sync::mpsc::channel();
        let recent = RecentFiles::new(path.clone(), move || {
            let _ = send.send(());
        })
        .expect("worker");
        receive
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("initial failure");
        let update = recent.take_completed().expect("published failures");
        assert!(update.commands.is_none() && update.entries.is_empty());
        let failure = update.error.expect("both stores failed");
        assert_eq!(
            failure.to_string(),
            "Recent files unavailable: Unrecognized recent files format; existing file was retained.; Command history unavailable: Unrecognized command history format; existing file was retained."
        );
        let japanese = "最近使ったファイルを取得できません: 最近使ったファイルの履歴形式が不明です。既存のファイルは保持しました。; コマンド履歴を取得できません: コマンド履歴の形式が不明です。既存のファイルは保持しました。";
        assert_eq!(failure.message(Language::Japanese), japanese);
        assert_eq!(failure.clone().message(Language::Japanese), japanese);
        assert_eq!(
            failure
                .source()
                .expect("original I/O")
                .downcast_ref::<std::io::Error>()
                .expect("I/O type")
                .kind(),
            std::io::ErrorKind::Other
        );
        recent.record(media.clone());
        recent.record_command(towavue_core::CommandId::OpenFile);
        drop(recent);
        assert_eq!(fs::read(&path).expect("files retained"), b"unknown files");
        assert_eq!(
            fs::read(&commands).expect("commands retained"),
            b"unknown commands"
        );
        assert_eq!(
            fs::read(&media).expect("source retained"),
            b"untouched media"
        );
        fs::remove_file(commands).expect("owned command fixture");
        fs::remove_file(media).expect("owned source fixture");
        clean(&path);
    }

    fn update(path: &Path, pending: &[RecentEntry]) -> std::io::Result<Vec<RecentEntry>> {
        super::update(path, pending, false)
    }

    #[test]
    fn saved_folders_survive_picker_clear_and_restart_without_gallery_visits() {
        let path = fixture("saved-folders");
        let root = path.parent().expect("fixture");
        let worker = RecentFiles::new(path.clone(), || {}).expect("worker");
        for index in [0, 1, 2, 3, 4, 5, 2] {
            worker.record_saved_folder(root.join(index.to_string()));
        }
        worker.clear();
        drop(worker);
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = RecentFiles::new(path.clone(), move || {
            let _ = tx.send(());
        })
        .expect("worker");
        rx.recv_timeout(std::time::Duration::from_secs(5))
            .expect("history reloaded");
        let update = worker.take_completed().expect("published history");
        assert_eq!(
            update.saved_folders,
            [2, 5, 4, 3, 1].map(|n| root.join(n.to_string()))
        );
        assert!(update.entries.is_empty() && update.gallery_entries.is_empty());
        assert!(update.error.is_none());
        drop(worker);
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    fn fixture(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("towavue-recent-{name}-{}", std::process::id()));
        fs::create_dir_all(&root).expect("owned test directory");
        root.join("recent-files.txt")
    }

    fn clean(path: &Path) {
        if path.exists() {
            fs::remove_file(path).expect("remove owned history");
        }
        let archive = path.with_extension("gallery.txt");
        if archive.exists() {
            fs::remove_file(archive).expect("remove owned Gallery history");
        }
        fs::remove_file(path.with_extension("lock")).expect("remove owned lock");
        let command_lock = path.with_file_name("command-history.lock");
        if command_lock.exists() {
            fs::remove_file(command_lock).expect("remove owned command lock");
        }
        fs::remove_dir(path.parent().expect("directory")).expect("no temporary files left");
    }

    #[test]
    fn direct_launch_loads_history_without_probing_until_gallery_activation() {
        use std::sync::mpsc;
        use std::time::Duration;
        let path = fixture("defer-gallery");
        let absent = path.with_file_name("absent.png");
        let expected = update(
            &path,
            &[RecentEntry {
                path: absent.clone(),
                kind: RecentKind::File,
                opened_at: None,
            }],
        )
        .expect("history");
        let (tx, rx) = mpsc::channel();
        let (entered, probes) = mpsc::channel();
        let recent = RecentFiles::with_probes(
            path.clone(),
            false,
            move || {
                let _ = tx.send(());
            },
            move |p| {
                entered.send(p.to_owned()).expect("probe receiver");
                Ok(false)
            },
            |_, _| true,
        )
        .expect("history worker");
        let timeout = Duration::from_secs(5);
        rx.recv_timeout(timeout).expect("initial history");
        assert_eq!(
            recent.take_completed().expect("initial snapshot").entries,
            expected
        );
        recent.refresh();
        rx.recv_timeout(timeout).expect("picker reload");
        assert!(probes.try_recv().is_err());
        recent.refresh_gallery();
        assert_eq!(probes.recv_timeout(timeout).expect("gallery probe"), absent);
        loop {
            rx.recv_timeout(timeout).expect("mask update");
            if recent
                .take_completed()
                .is_some_and(|u| u.missing_files == std::slice::from_ref(&absent))
            {
                break;
            }
        }
        drop(recent);
        assert_eq!(read(&path).expect("read history"), expected);
        clean(&path);
    }

    #[test]
    fn history_arrives_before_a_blocked_presence_probe_and_clear_rejects_its_snapshot() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};
        for clear in [false, true] {
            let path = fixture(if clear {
                "early-clear"
            } else {
                "early-history"
            });
            let entries: Vec<_> = (0..FILE_LIMIT)
                .map(|index| RecentEntry {
                    path: path.parent().expect("root").join(format!("{index:05}.png")),
                    kind: RecentKind::File,
                    opened_at: Some(index as u64),
                })
                .collect();
            let expected = update(&path, &entries).expect("seed archive");
            let original = fs::read(&path).expect("history");
            let (notified, updates) = mpsc::channel();
            let (entered, probes) = mpsc::channel();
            let (release, gate) = mpsc::channel();
            let mut probes_left = if clear { 1 } else { 2 };
            let started = Instant::now();
            let recent = RecentFiles::with_presence_probe(
                path.clone(),
                move || {
                    let _ = notified.send(());
                },
                move |source| {
                    if probes_left > 0 {
                        probes_left -= 1;
                        entered.send(source.to_owned()).expect("probe entered");
                        gate.recv_timeout(Duration::from_secs(5))
                            .expect("release probe");
                    }
                    Ok(false)
                },
            )
            .expect("worker");
            assert_eq!(
                probes.recv_timeout(Duration::from_secs(5)).expect("probe"),
                expected[0].path
            );
            updates
                .recv_timeout(Duration::from_secs(5))
                .expect("early notification");
            let early = recent
                .take_completed()
                .expect("history before probe completes");
            assert_eq!(early.entries, expected);
            assert!(early.missing_files.is_empty() && early.error.is_none());
            eprintln!(
                "EARLY_HISTORY entries={} delivery_ms={:.3} blocked_probe=true clear={clear}",
                early.entries.len(),
                started.elapsed().as_secs_f64() * 1000.0
            );
            if clear {
                recent.clear();
                assert!(recent.take_completed().is_none());
            }
            release.send(()).expect("release");
            if !clear {
                assert_eq!(
                    probes
                        .recv_timeout(Duration::from_secs(5))
                        .expect("second probe"),
                    expected[1].path
                );
                updates
                    .recv_timeout(Duration::from_secs(5))
                    .expect("first missing");
                let prefix = recent.take_completed().expect("early missing source");
                assert_eq!(
                    prefix.missing_files,
                    std::slice::from_ref(&expected[0].path)
                );
                assert_eq!(prefix.gallery_entries, expected);
                release.send(()).expect("release second probe");
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            let final_update = loop {
                updates
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .expect("final notification");
                if let Some(update) = recent.take_completed()
                    && update.missing_files.len() == expected.len()
                {
                    break update;
                }
            };
            if clear {
                assert!(final_update.entries.is_empty());
                assert_eq!(final_update.gallery_entries, expected);
            } else {
                assert_eq!(final_update.entries, expected);
                assert_eq!(
                    final_update.missing_files,
                    expected
                        .iter()
                        .map(|entry| entry.path.clone())
                        .collect::<Vec<_>>()
                );
                assert_eq!(fs::read(&path).expect("unchanged history"), original);
            }
            drop(recent);
            clean(&path);
        }
    }

    #[test]
    fn gallery_refresh_hides_only_absent_files_without_rewriting_history() {
        let path = fixture("gallery-presence");
        let root = path.parent().expect("parent");
        let present = root.join("present.png");
        let missing = root.join("missing.mp4");
        let folder = root.join("missing-folder");
        let unreadable = root.join("invalid?.png");
        assert!(
            unreadable.try_exists().is_err(),
            "invalid Windows path control"
        );
        fs::write(&present, b"original source").expect("owned source");
        let entries: Vec<_> = [&present, &missing, &folder, &unreadable]
            .into_iter()
            .enumerate()
            .map(|(index, path)| RecentEntry {
                path: path.clone(),
                kind: if path == &folder {
                    RecentKind::Folder
                } else {
                    RecentKind::File
                },
                opened_at: Some(index as u64),
            })
            .collect();
        update(&path, &entries).expect("seed history");
        let original = fs::read(&path).expect("history bytes");
        let (sender, receiver) = std::sync::mpsc::channel();
        let recent = RecentFiles::new(path.clone(), move || {
            let _ = sender.send(());
        })
        .expect("worker");
        let delivered = |expected: &[PathBuf]| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                receiver
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .expect("worker notification");
                if let Some(update) = recent.take_completed() {
                    assert!(update.error.is_none());
                    if update.missing_files == expected {
                        return update;
                    }
                }
            }
        };
        let initial = delivered(std::slice::from_ref(&missing));
        assert_eq!(initial.missing_files, std::slice::from_ref(&missing));
        assert_eq!(initial.entries.len(), 4);
        fs::remove_file(&present).expect("remove owned source");
        fs::write(&missing, b"restored source").expect("restore owned source");
        recent.refresh_gallery();
        let refreshed = delivered(std::slice::from_ref(&present));
        assert_eq!(refreshed.missing_files, std::slice::from_ref(&present));
        assert_eq!(refreshed.entries, initial.entries);
        assert_eq!(fs::read(&path).expect("history unchanged"), original);

        // Successful opens clear their stale marks without restatting all history.
        fs::write(&present, b"original source").expect("restore source");
        recent.record(present.clone());
        assert!(delivered(&[]).missing_files.is_empty());
        fs::remove_file(&present).expect("remove owned source");
        recent.refresh_gallery();
        assert_eq!(
            delivered(std::slice::from_ref(&present)).missing_files,
            std::slice::from_ref(&present)
        );
        recent.clear();
        let cleared = delivered(std::slice::from_ref(&present));
        assert!(cleared.entries.is_empty());
        assert_eq!(cleared.gallery_entries.len(), 4);
        drop(recent);
        assert_eq!(
            fs::read(&missing).expect("source retained"),
            b"restored source"
        );
        fs::remove_file(missing).expect("remove owned source");
        clean(&path);
    }

    #[test]
    fn timestamp_history_migrates_without_inferring_folder_kind_from_paths() {
        let path = fixture("typed-migration");
        let source = path.parent().expect("parent").join("old.png");
        let original = format!("{TIMESTAMP_HEADER}\n12345\t{}\n", source.display());
        fs::write(&path, &original).expect("v2 fixture");
        let loaded = update(&path, &[]).expect("load v2");
        assert_eq!(loaded[0].kind, RecentKind::File);
        assert_eq!(loaded[0].opened_at, Some(12_345));
        assert_eq!(fs::read(&path).expect("unchanged"), original.as_bytes());
        let folder = RecentEntry {
            path: path.parent().expect("parent").join("folder.mp4"),
            kind: RecentKind::Folder,
            opened_at: Some(20_000),
        };
        let migrated = update(&path, std::slice::from_ref(&folder)).expect("record folder");
        assert_eq!(migrated, [folder, loaded[0].clone()]);
        assert_eq!(read(&path).expect("v3 round trip"), migrated);
        clean(&path);
    }

    #[test]
    fn file_and_folder_limits_are_independent_in_storage_and_pending_batches() {
        let path = fixture("groups");
        let mut pending = Vec::new();
        for kind in [RecentKind::File, RecentKind::Folder] {
            for index in 0..entry_limit(kind) + 15 {
                pending.push(RecentEntry {
                    path: path
                        .parent()
                        .expect("parent")
                        .join(format!("{kind:?}-{index}")),
                    kind,
                    opened_at: Some(index as u64),
                });
            }
        }
        trim_pending(&mut pending);
        assert_eq!(pending.len(), FILE_LIMIT + FOLDER_LIMIT);
        let stored = update(&path, &pending).expect("store both groups");
        assert_eq!(stored.len(), FILE_LIMIT + FOLDER_LIMIT);
        for kind in [RecentKind::File, RecentKind::Folder] {
            let group: Vec<_> = stored.iter().filter(|entry| entry.kind == kind).collect();
            let limit = entry_limit(kind);
            assert_eq!(group.len(), limit);
            assert_eq!(group[0].opened_at, Some(limit as u64 + 14));
            assert_eq!(group[limit - 1].opened_at, Some(15));
        }
        assert_eq!(read(&path).expect("reload"), stored);
        clean(&path);
    }

    #[test]
    fn queued_clear_discards_earlier_opens_but_flushes_later_groups_without_touching_sources() {
        let path = fixture("clear-queue");
        let source = path.parent().expect("parent").join("source.png");
        fs::write(&source, b"untouched source").expect("owned source");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))
            .expect("owned lock");
        lock.lock().expect("hold initial worker read");
        let recent = RecentFiles::new(path.clone(), || {}).expect("worker");
        recent.record(source.clone());
        recent.record_folder(path.parent().expect("parent").join("old-folder"));
        recent.clear();
        let file = path.parent().expect("parent").join("new.png");
        let folder = path.parent().expect("parent").join("new-folder");
        recent.record(file.clone());
        recent.record_folder(folder.clone());
        drop(lock);
        drop(recent);
        let archive = read(&path.with_extension("gallery.txt")).expect("Gallery");
        assert_eq!(archive.len(), 4);
        assert!(archive.iter().any(|entry| entry.path == source));
        let stored = read(&path).expect("flushed");
        assert_eq!(stored.len(), 2);
        assert!(
            stored
                .iter()
                .any(|entry| entry.path == file && entry.kind == RecentKind::File)
        );
        assert!(
            stored
                .iter()
                .any(|entry| entry.path == folder && entry.kind == RecentKind::Folder)
        );
        assert_eq!(
            fs::read(&source).expect("source survives"),
            b"untouched source"
        );
        fs::remove_file(source).expect("remove owned source");
        clean(&path);
    }

    #[test]
    fn explicit_clear_can_replace_corrupt_history_and_an_idle_worker_does_not_restore_it() {
        let path = fixture("clear-workers");
        fs::write(&path, b"invalid history").expect("corrupt fixture");
        assert!(
            super::update(&path, &[], true)
                .expect("explicit clear")
                .is_empty()
        );
        let old = RecentEntry {
            path: path.parent().expect("parent").join("old.png"),
            kind: RecentKind::File,
            opened_at: Some(1),
        };
        update(&path, &[old]).expect("old record");
        let (sent, events) = std::sync::mpsc::channel();
        let idle = RecentFiles::new(path.clone(), move || {
            let _ = sent.send(());
        })
        .expect("idle worker");
        events
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("old history loaded");
        let clearing = RecentFiles::new(path.clone(), || {}).expect("clearing worker");
        clearing.clear();
        drop(clearing);
        assert!(read(&path).expect("cleared").is_empty());
        let new = path.parent().expect("parent").join("new.png");
        idle.record(new.clone());
        drop(idle);
        let stored = read(&path).expect("new record only");
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].path, new);
        clean(&path);
    }

    #[test]
    fn legacy_history_stays_unchanged_until_an_open_records_a_real_timestamp() {
        let path = fixture("migration");
        let source = path.parent().expect("directory").join("legacy.png");
        let original = format!("{LEGACY_HEADER}\n{}\n", source.display());
        fs::write(&path, &original).expect("legacy fixture");
        let loaded = update(&path, &[]).expect("load without migration");
        assert_eq!(
            loaded,
            [RecentEntry {
                kind: RecentKind::File,
                path: source.clone(),
                opened_at: None
            }]
        );
        assert_eq!(fs::read(&path).expect("original"), original.as_bytes());
        let fresh = RecentEntry {
            kind: RecentKind::File,
            path: path.parent().expect("directory").join("fresh.png"),
            opened_at: Some(12_345),
        };
        let migrated = update(&path, std::slice::from_ref(&fresh)).expect("record and migrate");
        assert_eq!(migrated, [fresh, loaded[0].clone()]);
        assert_eq!(read(&path).expect("reload"), migrated);
        assert!(
            fs::read_to_string(&path)
                .expect("v3 file")
                .starts_with(HEADER)
        );
        assert!(
            !source.exists(),
            "history must not stat or create the referenced media"
        );
        clean(&path);
    }

    #[test]
    fn delayed_batches_preserve_newer_timestamps_and_chronological_order() {
        let path = fixture("delayed");
        let a = path.parent().expect("directory").join("a.png");
        let b = path.parent().expect("directory").join("b.png");
        let recent = RecentEntry {
            kind: RecentKind::File,
            path: a.clone(),
            opened_at: Some(300),
        };
        update(&path, std::slice::from_ref(&recent)).expect("newer worker");
        let older = [
            RecentEntry {
                kind: RecentKind::File,
                path: b,
                opened_at: Some(200),
            },
            RecentEntry {
                kind: RecentKind::File,
                path: a,
                opened_at: Some(100),
            },
        ];
        assert_eq!(
            update(&path, &older).expect("delayed worker"),
            [recent, older[0].clone()]
        );
        clean(&path);
    }

    #[test]
    fn batched_revisits_keep_newest_kind_timestamp_and_stable_unknown_order() {
        let entry = |name, kind, opened_at| RecentEntry {
            path: PathBuf::from(name),
            kind,
            opened_at,
        };
        let mut stored = vec![
            entry("a", RecentKind::File, Some(30)),
            entry("b", RecentKind::Folder, Some(20)),
            entry("c", RecentKind::File, None),
            entry("d", RecentKind::File, None),
        ];
        let pending = vec![
            entry("a", RecentKind::Folder, Some(10)),
            entry("e", RecentKind::File, Some(30)),
            entry("b", RecentKind::File, Some(30)),
            entry("c", RecentKind::Folder, None),
            entry("e", RecentKind::Folder, Some(30)),
        ];
        remember(&mut stored, &pending);
        assert_eq!(
            stored,
            [
                pending[4].clone(),
                pending[2].clone(),
                entry("a", RecentKind::File, Some(30)),
                pending[3].clone(),
                entry("d", RecentKind::File, None),
            ]
        );
    }

    #[test]
    fn large_archive_round_trip_presence_and_interrupt_costs() {
        let path = fixture("large-archive");
        // Daily opens spanning decades, with ordinary UTF-8 paths longer than 100 bytes.
        let entries: Vec<_> = (0..FILE_LIMIT)
            .map(|index| RecentEntry {
                path: path.parent().expect("parent").join(format!(
                    "long archive 日本語 folder name for history scale testing/{index:05}.png"
                )),
                kind: RecentKind::File,
                opened_at: Some(946_684_800_000 + index as u64 * 86_400_000),
            })
            .collect();
        let started = std::time::Instant::now();
        let stored = update(&path, &entries).expect("seed full archive");
        let write_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(stored.len(), FILE_LIMIT);
        assert!(fs::metadata(&path).expect("history").len() > 1024 * 1024);
        let started = std::time::Instant::now();
        assert_eq!(read(&path).expect("reload archive"), stored);
        let read_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = std::time::Instant::now();
        assert_eq!(
            stored.iter().filter_map(RecentEntry::opened_month).count(),
            FILE_LIMIT
        );
        let months_ms = started.elapsed().as_secs_f64() * 1000.0;
        let started = std::time::Instant::now();
        assert_eq!(
            missing_paths(&stored, || false, &mut |path| path.try_exists(), |_| {})
                .expect("presence scan")
                .len(),
            FILE_LIMIT
        );
        let presence_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut queries = 0;
        assert!(
            missing_paths(
                &stored,
                || {
                    queries += 1;
                    queries == 17
                },
                &mut |path| path.try_exists(),
                |_| {},
            )
            .is_none()
        );
        assert_eq!(
            queries, 17,
            "pending work stops a scan before walking the archive"
        );
        let mut revisit = entries[0].clone();
        revisit.opened_at = Some(entries.last().expect("last").opened_at.expect("date") + 1);
        let started = std::time::Instant::now();
        let revised = update(&path, std::slice::from_ref(&revisit)).expect("single revisit");
        let revisit_ms = started.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(revised.len(), FILE_LIMIT);
        assert_eq!(revised[0], revisit);
        assert!(revised.last().expect("old date").opened_at < Some(978_307_200_000));
        assert!(
            super::update(&path, &[], true)
                .expect("clear archive")
                .is_empty()
        );
        assert!(read(&path).expect("cleared persisted file").is_empty());
        eprintln!(
            "RECENT_ARCHIVE entries={FILE_LIMIT} write_ms={write_ms:.3} read_ms={read_ms:.3} months_ms={months_ms:.3} presence_ms={presence_ms:.3} revisit_ms={revisit_ms:.3}; generated absent local paths, warm filesystem, no cold/network-device claim"
        );
        clean(&path);
    }

    #[test]
    fn invalid_timestamp_records_preserve_the_existing_file() {
        let path = fixture("timestamps");
        let source = path.parent().expect("directory").join("source.png");
        let fresh = RecentEntry {
            kind: RecentKind::File,
            path: source.clone(),
            opened_at: Some(100),
        };
        for stamp in [
            "bad",
            "-1",
            "1.5",
            "18446744073709551616",
            "253402300800000",
        ] {
            let original = format!("{HEADER}\nF\t{stamp}\t{}\n", source.display());
            fs::write(&path, &original).expect("invalid fixture");
            assert!(update(&path, std::slice::from_ref(&fresh)).is_err());
            assert_eq!(fs::read(&path).expect("preserved"), original.as_bytes());
        }
        let original = format!("{LEGACY_HEADER}\n{}\n", source.display());
        fs::write(&path, &original).expect("valid legacy fixture");
        let invalid = RecentEntry {
            kind: RecentKind::File,
            path: source,
            opened_at: Some(u64::MAX),
        };
        assert!(update(&path, &[invalid]).is_err());
        assert_eq!(fs::read(&path).expect("preserved"), original.as_bytes());
        clean(&path);
    }

    #[test]
    fn known_and_unknown_open_times_have_safe_local_dates() {
        let mut entry = RecentEntry {
            kind: RecentKind::File,
            path: "unused.png".into(),
            opened_at: None,
        };
        assert_eq!(entry.opened_month(), None);
        assert_eq!(entry.opened_date(), None);
        entry.opened_at = Some(15 * 86_400_000);
        assert_eq!(entry.opened_month(), Some((1970, 1)));
        assert!(matches!(entry.opened_date(), Some((1970, 1, 15 | 16))));
        entry.opened_at = Some(u64::MAX);
        assert_eq!(entry.opened_month(), None);
        assert_eq!(entry.opened_date(), None);
    }

    #[test]
    fn recent_order_is_bounded_and_unicode_round_trips_without_statting_sources() {
        let path = fixture("order");
        let entries: Vec<_> = (0..FILE_LIMIT + 5)
            .map(|index| {
                let path = path
                    .parent()
                    .expect("fixture parent")
                    .join(format!("日本語 & media {index}.png"));
                RecentEntry {
                    kind: RecentKind::File,
                    path,
                    opened_at: Some(index as u64),
                }
            })
            .collect();
        let result = update(&path, &entries).expect("store");
        assert_eq!(result.len(), FILE_LIMIT);
        assert_eq!(result[0], entries[FILE_LIMIT + 4]);
        assert_eq!(result[FILE_LIMIT - 1], entries[5]);
        let mut revisited = entries[10].clone();
        revisited.opened_at = Some(FILE_LIMIT as u64 + 100);
        let result = update(&path, &[revisited.clone()]).expect("revisit");
        assert_eq!(result[0], revisited);
        assert_eq!(read(&path).expect("reload"), result);
        clean(&path);
    }

    #[test]
    fn corrupt_history_is_preserved_and_worker_still_publishes_current_paths() {
        let path = fixture("corrupt");
        fs::write(&path, b"not a history file").expect("owned bad file");
        let item = path.parent().expect("fixture parent").join("source.png");
        let (sent, events) = std::sync::mpsc::channel();
        let recent = RecentFiles::new(path.clone(), move || {
            let _ = sent.send(());
        })
        .expect("worker");
        recent.record(item.clone());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .expect("update");
            if let Some(update) = recent.take_completed()
                && update.entries.iter().any(|entry| entry.path == item)
            {
                assert!(update.error.is_some());
                break;
            }
        }
        drop(recent);
        assert_eq!(
            fs::read(&path).expect("preserved bytes"),
            b"not a history file"
        );
        clean(&path);
    }

    #[test]
    fn independent_workers_merge_under_file_lock_and_flush_on_drop() {
        let path = fixture("workers");
        let first = RecentFiles::new(path.clone(), || {}).expect("first worker");
        let second = RecentFiles::new(path.clone(), || {}).expect("second worker");
        for index in 0..10 {
            first.record(
                path.parent()
                    .expect("fixture parent")
                    .join(format!("first-{index}.png")),
            );
            second.record(
                path.parent()
                    .expect("fixture parent")
                    .join(format!("second-{index}.mp4")),
            );
        }
        drop(first);
        drop(second);
        let result = read(&path).expect("merged file");
        assert_eq!(result.len(), 20);
        assert!(result.iter().all(|entry| entry.opened_at.is_some()));
        for prefix in ["first", "second"] {
            let matching: Vec<_> = result
                .iter()
                .filter(|item| {
                    item.path
                        .file_name()
                        .expect("fixture filename")
                        .to_string_lossy()
                        .starts_with(prefix)
                })
                .collect();
            assert!(
                matching[0]
                    .path
                    .file_stem()
                    .expect("fixture stem")
                    .to_string_lossy()
                    .ends_with('9')
            );
        }
        clean(&path);
    }
}
