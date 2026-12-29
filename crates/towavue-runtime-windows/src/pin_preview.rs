//! One idle, latest-request lane for visible folder stacks. Neither directory
//! handles nor filesystem probes belong to the event loop.
use std::collections::VecDeque;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use towavue_core::{ListingOrder, MediaKind};
use windows::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::core::PCWSTR;

use crate::{
    Cancellation, FolderOrderProvider, PreviewCache, PreviewImage, preview::browser::BrowserCache,
};

pub const PIN_IMAGES: usize = 5;
const RETAINED: usize = 24;

#[derive(Clone, PartialEq, Eq)]
struct PinFolder {
    pub path: PathBuf,
    /// A current, unfiltered head already enumerated by the main browser.
    head: Option<Vec<PathBuf>>,
}
pub struct PinImage {
    pub key: String,
    pub image: PreviewImage,
    pub kind: MediaKind,
}
pub struct PinStack {
    pub path: PathBuf,
    pub images: Vec<Arc<PinImage>>,
}

#[derive(Clone, Default)]
struct Request {
    folders: Vec<PinFolder>,
    order: ListingOrder,
    cancellation: Cancellation,
}

pub struct PinLoader {
    request: Request,
    sender: mpsc::Sender<Request>,
    results: mpsc::Receiver<(Cancellation, PinStack)>,
}

impl PinLoader {
    pub fn new(cache: PreviewCache, notify: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        let (sender, requests) = mpsc::channel::<Request>();
        let (output, results) = mpsc::channel();
        let wic = crate::image::jpeg_wic_preview::worker_enabled();
        std::thread::Builder::new()
            .name("towavue-pin-previews".into())
            .spawn(move || {
                let _wic = crate::image::jpeg_wic_preview::WorkerScope::new(wic);
                let browser = BrowserCache::new(cache).deferred();
                let mut shell = None;
                let mut rows = VecDeque::<Row>::new();
                let mut request = Request::default();
                let mut last_check = Instant::now();
                loop {
                    let fresh = if request.folders.is_empty() {
                        match requests.recv() {
                            Ok(next) => {
                                request = next;
                                true
                            }
                            Err(_) => break,
                        }
                    } else {
                        match requests.recv_timeout(Duration::from_secs(1)) {
                            Ok(next) => {
                                request = next;
                                true
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => false,
                        }
                    };
                    let check = fresh || last_check.elapsed() >= Duration::from_secs(15);
                    if check {
                        last_check = Instant::now();
                    }
                    let cancel = &request.cancellation;
                    for folder in &request.folders {
                        if cancel.is_cancelled() {
                            break;
                        }
                        let mut row = rows
                            .iter()
                            .position(|r| r.path == folder.path)
                            .and_then(|i| rows.remove(i))
                            .unwrap_or_else(|| Row::new(&folder.path));
                        // A latched signal costs one nonblocking kernel check. Probe
                        // path replacement and missed events much less frequently.
                        if !check
                            && row.watch.as_ref().is_some_and(|w| !w.dirty())
                            && row.retry.is_none()
                        {
                            rows.push_back(row);
                            continue;
                        }
                        let changed = row.update(folder, request.order, cancel, &browser, |path| {
                            if shell.is_none() {
                                shell = Shell::new();
                            }
                            shell.as_mut()?.head(path, request.order, cancel)
                        });
                        if !cancel.is_cancelled() && (fresh || changed) {
                            let stack = PinStack {
                                path: row.path.clone(),
                                images: row.images.clone(),
                            };
                            if output.send((cancel.clone(), stack)).is_err() {
                                return;
                            }
                            notify();
                        }
                        rows.push_back(row);
                        while rows.len() > RETAINED.max(request.folders.len()) {
                            rows.pop_front();
                        }
                        browser.flush();
                    }
                }
            })?;
        Ok(Self {
            request: Request::default(),
            sender,
            results,
        })
    }
    /// Compare borrowed visible paths before cloning anything into the worker.
    pub fn request(
        &mut self,
        paths: &[PathBuf],
        order: ListingOrder,
        source: Option<(&Path, &[&Path])>,
    ) {
        let head = |path: &Path| {
            source
                .filter(|(folder, _)| *folder == path)
                .map(|(_, head)| &head[..head.len().min(PIN_IMAGES)])
        };
        if self.request.order == order
            && self.request.folders.len() == paths.len()
            && self.request.folders.iter().zip(paths).all(|(old, path)| {
                old.path == *path
                    && match (&old.head, head(path)) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.iter().map(PathBuf::as_path).eq(b.iter().copied()),
                        _ => false,
                    }
            })
        {
            return;
        }
        let folders = paths
            .iter()
            .map(|path| PinFolder {
                path: path.clone(),
                head: head(path).map(|h| h.iter().map(|p| p.to_path_buf()).collect()),
            })
            .collect();
        self.request.cancellation.cancel();
        self.request = Request {
            folders,
            order,
            cancellation: Cancellation::default(),
        };
        let _ = self.sender.send(self.request.clone());
    }
    pub fn completed(&self) -> impl Iterator<Item = PinStack> + '_ {
        self.results
            .try_iter()
            .filter_map(|(token, row)| (!token.is_cancelled()).then_some(row))
    }
}
impl Drop for PinLoader {
    fn drop(&mut self) {
        self.request.cancellation.cancel();
    }
}

struct Shell {
    provider: FolderOrderProvider,
    ready: mpsc::Receiver<()>,
}
impl Shell {
    fn new() -> Option<Self> {
        let (sender, ready) = mpsc::channel();
        let provider = FolderOrderProvider::with_notify(move || {
            let _ = sender.send(());
        })
        .ok()?;
        Some(Self { provider, ready })
    }
    fn head(
        &self,
        path: &Path,
        order: ListingOrder,
        cancel: &Cancellation,
    ) -> Option<Vec<PathBuf>> {
        self.provider.set_orders(order, Default::default());
        let generation = self.provider.request(Some(path.to_owned()));
        while !cancel.is_cancelled() {
            if let Some(result) = self.provider.take_completed()
                && result.generation == generation
            {
                return Some(
                    result
                        .items
                        .into_iter()
                        .take(PIN_IMAGES)
                        .map(|item| item.path)
                        .collect(),
                );
            }
            if let Err(mpsc::RecvTimeoutError::Disconnected) =
                self.ready.recv_timeout(Duration::from_millis(40))
            {
                break;
            }
        }
        self.provider.request(None);
        None
    }
}

// A bounded set of notification handles catches edits outside the first five
// that can change sort order. No thread per pin. Offscreen signals stay latched.
struct Changes(HANDLE);
impl Changes {
    fn new(path: &Path) -> Option<Self> {
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let flags = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE
            | FILE_NOTIFY_CHANGE_ATTRIBUTES
            | FILE_NOTIFY_CHANGE_CREATION;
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

struct Row {
    path: PathBuf,
    order: ListingOrder,
    stamp: Option<(u64, u64)>,
    watch: Option<Changes>,
    head: Vec<PathBuf>,
    supplied: Option<Vec<PathBuf>>,
    images: Vec<Arc<PinImage>>,
    retry: Option<Instant>,
}
impl Row {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            order: Default::default(),
            stamp: None,
            watch: None,
            head: vec![],
            supplied: None,
            images: vec![],
            retry: None,
        }
    }
    fn update(
        &mut self,
        folder: &PinFolder,
        order: ListingOrder,
        cancel: &Cancellation,
        browser: &BrowserCache,
        enumerate: impl FnOnce(&Path) -> Option<Vec<PathBuf>>,
    ) -> bool {
        let Some(stamp) = local_stamp(&self.path) else {
            let changed = !self.images.is_empty();
            *self = Self::new(&self.path);
            return changed;
        };
        let changed_head = folder.head.is_some() && self.supplied != folder.head;
        let dirty = self.order != order
            || self.stamp != Some(stamp)
            || self.watch.as_ref().is_some_and(Changes::dirty);
        let retry = self.retry.is_some_and(|time| time <= Instant::now());
        if !dirty && !changed_head && !retry && self.watch.is_some() {
            self.supplied.clone_from(&folder.head);
            return false;
        }
        if dirty || changed_head {
            let watch = Changes::new(&self.path);
            let head = if changed_head || self.stamp.is_none() && folder.head.is_some() {
                folder.head.clone()
            } else {
                enumerate(&self.path)
            };
            let Some(head) = head else { return false };
            if cancel.is_cancelled() {
                return false;
            }
            self.head = head;
            self.watch = watch;
            self.stamp = Some(stamp);
            self.order = order;
        }
        self.supplied.clone_from(&folder.head);
        // If interrupted midway, retry this head even if no more changes arrive.
        self.retry = Some(Instant::now());
        let mut images = Vec::with_capacity(PIN_IMAGES);
        let mut failed = false;
        for path in self.head.iter().take(PIN_IMAGES) {
            if cancel.is_cancelled() {
                return false;
            }
            if path.parent() != Some(self.path.as_path())
                || !available(path).is_some_and(|m| m.is_file())
            {
                continue;
            }
            let Some(kind) = MediaKind::from_path(path) else {
                continue;
            };
            let Some(key) = browser.key(path) else {
                continue;
            };
            if let Some(hit) = self.images.iter().find(|image| image.key == key) {
                images.push(hit.clone());
            } else if let Ok(preview) = browser.generate(path, kind, cancel) {
                images.push(Arc::new(PinImage {
                    key,
                    kind,
                    image: preview.image,
                }));
            } else {
                failed = true
            }
        }
        if cancel.is_cancelled() {
            return false;
        }
        self.retry = failed.then(|| Instant::now() + Duration::from_secs(60));
        if images
            .iter()
            .map(|p| &p.key)
            .eq(self.images.iter().map(|p| &p.key))
        {
            return false;
        }
        self.images = images;
        true
    }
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
    fn reuse_head_and_unchanged_pixels_and_notice_content_and_order_changes() {
        let root = std::env::temp_dir().join(format!("towavue-pin-{}", std::process::id()));
        let path = root.join("photos");
        fs::create_dir_all(&path).expect("folder");
        let files: Vec<_> = (0..6)
            .map(|i| {
                let file = path.join(format!("{i}.png"));
                image::RgbImage::new(20 + i, 24).save(&file).expect("image");
                file
            })
            .collect();
        let browser = BrowserCache::new(PreviewCache::new(root.join("cache")).expect("cache"));
        let folder = PinFolder {
            path: path.clone(),
            head: None,
        };
        let mut row = Row::new(&path);
        let token = Cancellation::default();
        let order = ListingOrder::default();
        let head = files[..5].to_vec();
        assert!(row.update(&folder, order, &token, &browser, |_| Some(head.clone())));
        assert_eq!(row.images.len(), 5);
        assert!(row.watch.is_some());
        let first = row.images.clone();
        assert!(!row.update(&folder, order, &token, &browser, |_| panic!(
            "repeated enumeration"
        )));
        fs::write(path.join("ignored.txt"), "unrelated").expect("change");
        assert!(!row.update(&folder, order, &token, &browser, |_| Some(head.clone())));
        assert!(Arc::ptr_eq(&first[0], &row.images[0]));
        image::RgbImage::new(90, 120)
            .save(&files[0])
            .expect("overwrite");
        let deadline = Instant::now() + Duration::from_secs(3);
        while !row.update(&folder, order, &token, &browser, |_| Some(head.clone())) {
            assert!(Instant::now() < deadline, "missed overwrite");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!Arc::ptr_eq(&first[0], &row.images[0]));
        assert!(Arc::ptr_eq(&first[1], &row.images[1]));
        let supplied = PinFolder {
            path: path.clone(),
            head: Some(files[1..].to_vec()),
        };
        assert!(row.update(&supplied, order, &token, &browser, |_| panic!(
            "central list available"
        )));
        assert!(Arc::ptr_eq(&first[1], &row.images[0]));
        drop(row);
        fs::remove_dir_all(root).expect("remove fixtures");
    }
}
