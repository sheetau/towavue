//! Count direct media files without opening them or asking Shell for a sorted view.
use std::collections::VecDeque;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use towavue_core::MediaKind;
use windows::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::PCWSTR;

use crate::Cancellation;

const RETAINED: usize = 24;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct MediaCounts {
    pub images: usize,
    pub videos: usize,
    pub audio: usize,
}

fn count(folder: &Path, cancel: &Cancellation) -> Option<MediaCounts> {
    let mut counts = MediaCounts::default();
    for entry in fs::read_dir(folder).ok()? {
        if cancel.is_cancelled() {
            return None;
        }
        let entry = entry.ok()?;
        // DirEntry uses the enumeration data, even for cloud placeholders.
        if !entry.file_type().ok()?.is_file() {
            continue;
        }
        match MediaKind::from_path(Path::new(&entry.file_name())) {
            Some(MediaKind::Image) => counts.images += 1,
            Some(MediaKind::Video) => counts.videos += 1,
            Some(MediaKind::Audio) => counts.audio += 1,
            None => {}
        }
    }
    Some(counts)
}

#[derive(Clone, Default)]
struct Request {
    paths: Arc<[PathBuf]>,
    cancel: Cancellation,
}

struct ResultRow {
    cancel: Cancellation,
    path: PathBuf,
    counts: Option<MediaCounts>,
}

/// Only the worker owns watch handles and probes the filesystem. A new
/// viewport cancels enumeration and invalidates any unread results.
pub struct PinCounts {
    request: Request,
    sender: mpsc::Sender<Request>,
    results: mpsc::Receiver<ResultRow>,
    displayed: VecDeque<(PathBuf, MediaCounts)>,
}
impl PinCounts {
    pub fn new(notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (sender, requests) = mpsc::channel::<Request>();
        let (output, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("towavue-pin-counts".into())
            .spawn(move || {
                let mut rows = VecDeque::<Row>::new();
                let mut request = Request::default();
                let mut last_check = Instant::now();
                loop {
                    let next = if request.paths.is_empty() {
                        let Ok(next) = requests.recv() else { break };
                        Some(next)
                    } else {
                        match requests.recv_timeout(Duration::from_secs(1)) {
                            Ok(next) => Some(next),
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                        }
                    };
                    let fresh = next.is_some();
                    if let Some(next) = next {
                        request = next;
                    }
                    let check = fresh || last_check.elapsed() >= Duration::from_secs(15);
                    if check {
                        last_check = Instant::now();
                    }
                    for path in request.paths.iter() {
                        if request.cancel.is_cancelled() {
                            break;
                        }
                        let mut row = rows
                            .iter()
                            .position(|r| r.path == *path)
                            .and_then(|i| rows.remove(i))
                            .unwrap_or_else(|| Row::new(path));
                        let previous = row.counts;
                        if check || row.watch.as_ref().is_some_and(Changes::dirty) {
                            row.update(&request.cancel);
                        }
                        if !request.cancel.is_cancelled() && (fresh || previous != row.counts) {
                            if output
                                .send(ResultRow {
                                    cancel: request.cancel.clone(),
                                    path: path.clone(),
                                    counts: row.counts,
                                })
                                .is_err()
                            {
                                return;
                            }
                            notify();
                        }
                        rows.push_back(row);
                        while rows.len() > RETAINED.max(request.paths.len()) {
                            rows.pop_front();
                        }
                    }
                }
            })?;
        Ok(Self {
            request: Request::default(),
            sender,
            results,
            displayed: VecDeque::new(),
        })
    }

    pub fn request(&mut self, paths: &[PathBuf]) {
        if self.request.paths.as_ref() != paths {
            self.request.cancel.cancel();
            self.request = Request {
                paths: paths.into(),
                cancel: Cancellation::default(),
            };
            let _ = self.sender.send(self.request.clone());
        }
        for result in self.results.try_iter() {
            if result.cancel.is_cancelled() {
                continue;
            }
            self.displayed.retain(|(path, _)| *path != result.path);
            if let Some(counts) = result.counts {
                self.displayed.push_back((result.path, counts));
            }
        }
        while self.displayed.len() > RETAINED.max(paths.len()) {
            self.displayed.pop_front();
        }
    }
    pub fn get(&self, path: &Path) -> Option<MediaCounts> {
        self.displayed
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, c)| *c)
    }
}
impl Drop for PinCounts {
    fn drop(&mut self) {
        self.request.cancel.cancel();
    }
}

struct Row {
    path: PathBuf,
    stamp: Option<(u64, u64)>,
    watch: Option<Changes>,
    counts: Option<MediaCounts>,
}
impl Row {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            stamp: None,
            watch: None,
            counts: None,
        }
    }
    fn update(&mut self, cancel: &Cancellation) {
        let Some(stamp) = local_stamp(&self.path) else {
            self.stamp = None;
            self.watch = None;
            self.counts = None;
            return;
        };
        if self.stamp == Some(stamp) && self.watch.as_ref().is_none_or(|w| !w.dirty()) {
            return;
        }
        // Arm before reading. Changes during enumeration stay latched until
        // the next pass, including while this row is offscreen.
        let watch = Changes::new(&self.path);
        let counts = count(&self.path, cancel);
        if !cancel.is_cancelled() {
            self.watch = watch;
            self.stamp = counts.map(|_| stamp);
            self.counts = counts;
        }
    }
}

struct Changes(HANDLE);
impl Changes {
    fn new(path: &Path) -> Option<Self> {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        // Edits to file contents cannot change counts. Watch names only.
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME;
        // SAFETY: wide is terminated and borrowed only for this call. The
        // returned handle stays on this worker and is closed once by Drop.
        unsafe { FindFirstChangeNotificationW(PCWSTR(wide.as_ptr()), false, flags) }
            .ok()
            .map(Self)
    }
    fn dirty(&self) -> bool {
        // SAFETY: the worker owns this live handle. Replace it before each
        // new enumeration, so a change during enumeration remains signalled.
        unsafe { WaitForSingleObject(self.0, 0) != WAIT_TIMEOUT }
    }
}
impl Drop for Changes {
    fn drop(&mut self) {
        // SAFETY: exclusively owned change notification, no pending waiter.
        let _ = unsafe { FindCloseChangeNotification(self.0) };
    }
}

fn available(path: &Path) -> Option<fs::Metadata> {
    let m = fs::symlink_metadata(path).ok()?;
    let skip = FILE_ATTRIBUTE_REPARSE_POINT
        | FILE_ATTRIBUTE_OFFLINE
        | FILE_ATTRIBUTE_RECALL_ON_OPEN
        | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
    (m.file_attributes() & skip.0 == 0).then_some(m)
}
fn local_stamp(folder: &Path) -> Option<(u64, u64)> {
    let Component::Prefix(prefix) = folder.components().next()? else {
        return None;
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return None;
    };
    if !folder.is_absolute() {
        return None;
    }
    let root = [drive as u16, 58, 92, 0];
    // SAFETY: root is a terminated drive root, valid through the call.
    const DRIVE_FIXED: u32 = 3;
    if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != DRIVE_FIXED {
        return None;
    }
    for ancestor in folder
        .ancestors()
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        available(ancestor)?;
    }
    let m = available(folder)?;
    m.is_dir()
        .then_some((m.creation_time(), m.last_write_time()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_nonlocal_paths_before_opening_them() {
        for path in [
            r"\\example.invalid\media\photos",
            r"\\?\UNC\host\share",
            r"C:relative",
            r"..\folder",
        ] {
            assert!(local_stamp(Path::new(path)).is_none());
        }
    }

    #[test]
    fn names_only_counts_reuse_and_refresh_after_visible_and_hidden_edits() {
        let path = std::env::temp_dir().join(format!("towavue-pin-counts-{}", std::process::id()));
        fs::create_dir(&path).expect("folder");
        fs::create_dir(path.join("nested.png")).expect("directory with media extension");
        for name in [
            "nested.png/child.png",
            "a.JPG",
            "b.mp4",
            "c.wav",
            "d.AVIF",
            "notes.txt",
        ] {
            fs::write(path.join(name), []).expect("placeholder");
        }
        let token = Cancellation::default();
        let mut row = Row::new(&path);
        row.update(&token);
        let initial = MediaCounts {
            images: 2,
            videos: 1,
            audio: 1,
        };
        assert_eq!(row.counts, Some(initial));
        let handle = row.watch.as_ref().expect("watch").0;
        row.update(&token);
        assert_eq!(row.watch.as_ref().expect("same watch").0, handle);
        drop(row);
        let (tx, rx) = mpsc::channel();
        let mut worker = PinCounts::new(move || {
            let _ = tx.send(());
        })
        .expect("worker");
        let paths = std::slice::from_ref(&path);
        let receive = |worker: &mut PinCounts| {
            rx.recv_timeout(Duration::from_secs(8))
                .expect("visible update");
            worker.request(paths);
            worker.get(&path)
        };
        worker.request(paths);
        assert_eq!(receive(&mut worker), Some(initial));
        fs::rename(path.join("b.mp4"), path.join("b.mp3")).expect("rename");
        assert_eq!(
            receive(&mut worker),
            Some(MediaCounts {
                images: 2,
                videos: 0,
                audio: 2
            })
        );
        worker.request(&[]);
        fs::remove_file(path.join("a.JPG")).expect("remove");
        assert!(rx.recv_timeout(Duration::from_millis(1150)).is_err());
        worker.request(paths);
        assert_eq!(
            receive(&mut worker),
            Some(MediaCounts {
                images: 1,
                videos: 0,
                audio: 2
            })
        );
        drop(worker);
        fs::remove_dir_all(path).expect("remove fixture");
    }
}
