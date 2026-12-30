//! Host-owned persistence for explicit viewing and output choices.
mod pins;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEADER: &str = "towavue viewing preferences v1";
const QUIET: Duration = Duration::from_millis(200);

/// Move a pin into the target row while retaining the order of all other rows.
pub fn move_pinned_folder(pins: &mut [PathBuf], folder: &Path, target: &Path) -> bool {
    let index = |p: &Path| pins.iter().position(|pin| pin == p);
    let (Some(from), Some(to)) = (index(folder), index(target)) else {
        return false;
    };
    if from < to {
        pins[from..=to].rotate_left(1);
    } else if from > to {
        pins[to..=from].rotate_right(1);
    }
    from != to
}

/// Stable keys and validated scalar values; no UI or native objects are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ViewPreference {
    Resize,
    VolumeStep,
    SeekStep,
    SeekMultiplier,
    ExpandedMedia,
    FullscreenSeekBar,
    SubtitleScale,
    SubtitleEdge,
    Nearest,
    Minification,
    FolderLoop,
    MediaOrder,
    FolderOrder,
    ReuseFolderTab,
    GroupDroppedImages,
    AudioRepeat,
    AudioShuffle,
    EverythingDialogs,
    TabIcons,
    TransparencyBackground,
    FilmstripVisible,
    FilmstripExtent,
    FilmstripFiltered,
    FilmstripPosition,
    ReadingPages,
    ReadingAxis,
    ReadingReversed,
    VideoQuality,
    HardwareEncode,
    TimelineHeight,
    AnimationTimelineHeight,
}

impl ViewPreference {
    pub const ALL: [Self; 31] = [
        Self::Resize,
        Self::VolumeStep,
        Self::SeekStep,
        Self::SeekMultiplier,
        Self::ExpandedMedia,
        Self::FullscreenSeekBar,
        Self::SubtitleScale,
        Self::SubtitleEdge,
        Self::Nearest,
        Self::Minification,
        Self::FolderLoop,
        Self::MediaOrder,
        Self::FolderOrder,
        Self::ReuseFolderTab,
        Self::GroupDroppedImages,
        Self::AudioRepeat,
        Self::AudioShuffle,
        Self::EverythingDialogs,
        Self::TabIcons,
        Self::TransparencyBackground,
        Self::FilmstripVisible,
        Self::FilmstripExtent,
        Self::FilmstripFiltered,
        Self::FilmstripPosition,
        Self::ReadingPages,
        Self::ReadingAxis,
        Self::ReadingReversed,
        Self::VideoQuality,
        Self::HardwareEncode,
        Self::TimelineHeight,
        Self::AnimationTimelineHeight,
    ];

    fn key(self) -> &'static str {
        match self {
            Self::Resize => "resize",
            Self::VolumeStep => "volume-step",
            Self::SeekStep => "seek-step",
            Self::SeekMultiplier => "seek-multiplier",
            Self::ExpandedMedia => "expanded-media",
            Self::FullscreenSeekBar => "fullscreen-seek-bar",
            Self::SubtitleScale => "subtitle-scale",
            Self::SubtitleEdge => "subtitle-edge",
            Self::Nearest => "nearest",
            Self::Minification => "minification",
            Self::MediaOrder => "media-order",
            Self::FolderOrder => "folder-order",
            Self::FolderLoop => "folder-loop",
            Self::GroupDroppedImages => "group-dropped-images",
            Self::AudioRepeat => "audio-repeat",
            Self::AudioShuffle => "audio-shuffle",
            Self::EverythingDialogs => "everything-dialogs",
            Self::TabIcons => "tab-icons",
            Self::TransparencyBackground => "transparency-background",
            Self::FilmstripVisible => "filmstrip-visible",
            Self::FilmstripExtent => "filmstrip-extent",
            Self::FilmstripFiltered => "filmstrip-filtered",
            Self::FilmstripPosition => "filmstrip-position",
            Self::ReuseFolderTab => "reuse-folder-tab",
            Self::ReadingPages => "reading-pages",
            Self::ReadingAxis => "reading-axis",
            Self::ReadingReversed => "reading-reversed",
            Self::VideoQuality => "video-quality",
            Self::HardwareEncode => "hardware-encode",
            Self::TimelineHeight => "timeline-height",
            Self::AnimationTimelineHeight => "animation-timeline-height",
        }
    }

    pub fn default_value(self) -> u16 {
        match self {
            Self::VolumeStep | Self::SeekMultiplier => 2,
            Self::SeekStep => 5,
            Self::SubtitleScale => 100,
            Self::TimelineHeight | Self::AnimationTimelineHeight => 96,
            Self::Minification
            | Self::FolderLoop
            | Self::GroupDroppedImages
            | Self::EverythingDialogs
            | Self::TabIcons => 1,
            Self::FilmstripExtent => 96,
            Self::ReadingPages => 202,
            _ => 0,
        }
    }

    fn valid(self, value: u16) -> bool {
        match self {
            Self::Resize | Self::VideoQuality | Self::ReuseFolderTab | Self::AudioRepeat => {
                value <= 2
            }
            Self::MediaOrder | Self::FolderOrder => {
                towavue_core::ListingOrder::decode(value, self == Self::FolderOrder).is_some()
            }
            Self::FilmstripPosition => value <= 3,
            Self::FilmstripExtent => (48..=144).contains(&value),
            Self::SeekStep => (1..=60).contains(&value),
            Self::SeekMultiplier => (2..=20).contains(&value),
            Self::SubtitleScale => (50..=300).contains(&value),
            Self::SubtitleEdge => value <= 51,
            Self::VolumeStep => matches!(value, 2 | 5 | 10),
            Self::TimelineHeight | Self::AnimationTimelineHeight => (64..=16384).contains(&value),
            Self::ReadingPages => {
                (2..=10).contains(&(value / 100)) && (1..=value / 100).contains(&(value % 100))
            }
            _ => value <= 1,
        }
    }
}

#[derive(Clone)]
enum Choice {
    Scalar(u16),
    Gallery(Option<PathBuf>),
}

const GALLERY_FOLDER: &str = "gallery-folder";
const MAX_RECORD_BYTES: usize = 4096 + 4 * 32767;

#[derive(Clone)]
struct Record {
    observed: u128,
    value: Choice,
}
type Records = BTreeMap<&'static str, Record>;

#[derive(Default)]
struct Mailbox {
    pending: Records,
    pins: Arc<Vec<PathBuf>>,
    pin_edits: Vec<pins::Edit>,
    current: Records,
    changed: Option<Instant>,
    observed: u128,
    closed: bool,
}

/// Open at host startup, before seeding tabs. Only the initial profile read is
/// synchronous; input callbacks enqueue snapshots without filesystem work.
/// Final owner drop drains the latest write before joining the worker.
pub struct ViewPreferences {
    shared: Arc<(Mutex<Mailbox>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl ViewPreferences {
    pub fn open(path: PathBuf, failed: impl Fn(io::Error) + Send + 'static) -> io::Result<Self> {
        let record = read(&path)?;
        let pin_path = path.with_extension("pins");
        let pins = pins::read(&pin_path).unwrap_or_else(|error| {
            failed(error);
            Vec::new()
        });
        let shared = Arc::new((
            Mutex::new(Mailbox {
                observed: record
                    .values()
                    .map(|record| record.observed)
                    .max()
                    .unwrap_or(0),
                current: record,
                pins: Arc::new(pins),
                ..Default::default()
            }),
            Condvar::new(),
        ));
        let state = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("towavue-view-preferences".into())
            .spawn(move || {
                loop {
                    let (lock, ready) = &*state;
                    let mut mailbox = ready
                        .wait_while(lock.lock().expect("view preference mailbox"), |mailbox| {
                            mailbox.pending.is_empty()
                                && mailbox.pin_edits.is_empty()
                                && !mailbox.closed
                        })
                        .expect("view preference mailbox");
                    while !mailbox.closed {
                        let Some(delay) = mailbox
                            .changed
                            .and_then(|time| QUIET.checked_sub(time.elapsed()))
                        else {
                            break;
                        };
                        mailbox = ready
                            .wait_timeout(mailbox, delay)
                            .expect("view preference mailbox")
                            .0;
                    }
                    if mailbox.pending.is_empty() && mailbox.pin_edits.is_empty() {
                        if mailbox.closed {
                            break;
                        }
                        continue;
                    }
                    let record = std::mem::take(&mut mailbox.pending);
                    let edits = std::mem::take(&mut mailbox.pin_edits);
                    drop(mailbox);
                    if !edits.is_empty()
                        && let Err(error) = pins::write(&pin_path, edits)
                    {
                        failed(error);
                    }
                    if !record.is_empty()
                        && let Err(error) = write(&path, record)
                    {
                        failed(error);
                    }
                }
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn value(&self, key: ViewPreference) -> u16 {
        self.shared
            .0
            .lock()
            .expect("view preference mailbox")
            .current
            .get(key.key())
            .and_then(|record| match record.value {
                Choice::Scalar(value) => Some(value),
                _ => None,
            })
            .unwrap_or_else(|| key.default_value())
    }

    /// Merge only the changed choice. An older window must not save its other
    /// local settings over choices subsequently adjusted in another window.
    pub fn remember(&self, key: ViewPreference, value: u16) -> io::Result<()> {
        if !key.valid(value) {
            return Err(invalid());
        }
        self.enqueue(key.key(), Choice::Scalar(value));
        Ok(())
    }

    pub fn pinned_folders(&self) -> Arc<Vec<PathBuf>> {
        self.shared
            .0
            .lock()
            .expect("view preference mailbox")
            .pins
            .clone()
    }

    pub fn set_folder_pin(&self, folder: PathBuf, pinned: bool) {
        self.edit_pin(pins::Edit::Set(folder, pinned));
    }

    pub fn move_folder_pin(&self, folder: PathBuf, target: PathBuf) {
        self.edit_pin(pins::Edit::Move(folder, target));
    }

    fn edit_pin(&self, edit: pins::Edit) {
        let mut mailbox = self.shared.0.lock().expect("view preference mailbox");
        if edit.apply(Arc::make_mut(&mut mailbox.pins)) {
            mailbox.pin_edits.push(edit);
            mailbox.changed = Some(Instant::now());
            self.shared.1.notify_one();
        }
    }

    pub fn gallery_folder(&self) -> Option<PathBuf> {
        let mailbox = self.shared.0.lock().expect("view preference mailbox");
        match &mailbox.current.get(GALLERY_FOLDER)?.value {
            Choice::Gallery(path) => path.clone(),
            _ => None,
        }
    }

    pub fn remember_gallery_folder(&self, path: Option<PathBuf>) {
        self.enqueue(GALLERY_FOLDER, Choice::Gallery(path));
    }

    fn enqueue(&self, key: &'static str, value: Choice) {
        let mut mailbox = self.shared.0.lock().expect("view preference mailbox");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        mailbox.observed = now.max(mailbox.observed.saturating_add(1));
        let record = Record {
            observed: mailbox.observed,
            value,
        };
        mailbox.current.insert(key, record.clone());
        mailbox.pending.insert(key, record);
        mailbox.changed = Some(Instant::now());
        self.shared.1.notify_one();
    }
}

impl Drop for ViewPreferences {
    fn drop(&mut self) {
        self.shared
            .0
            .lock()
            .expect("view preference mailbox")
            .closed = true;
        self.shared.1.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        crate::RecoveryDetail::from(towavue_core::localization::Text::ViewPreferenceInvalid),
    )
}

fn read(path: &Path) -> io::Result<Records> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Records::new()),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    file.take(MAX_RECORD_BYTES as u64 + 1)
        .read_to_string(&mut text)?;
    let mut lines = text.lines();
    if text.len() > MAX_RECORD_BYTES || lines.next() != Some(HEADER) {
        return Err(invalid());
    }
    let mut records = Records::new();
    for line in lines {
        let fields: Vec<_> = line.split(' ').collect();
        if fields.len() != 3 {
            return Err(invalid());
        }
        // Older profiles stored the retired Folder view layout here.
        if fields[0] == "filmstrip-grid" {
            continue;
        }
        let (key, value) = if fields[0] == GALLERY_FOLDER {
            use std::os::windows::ffi::OsStringExt;
            let raw = fields[2];
            if raw.len() % 4 != 0 || raw.len() > 4 * 32767 || !raw.is_ascii() {
                return Err(invalid());
            }
            let wide = (0..raw.len())
                .step_by(4)
                .map(|i| u16::from_str_radix(&raw[i..i + 4], 16).map_err(|_| invalid()))
                .collect::<io::Result<Vec<_>>>()?;
            let folder =
                (!wide.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_wide(&wide)));
            (GALLERY_FOLDER, Choice::Gallery(folder))
        } else {
            let key = ViewPreference::ALL
                .into_iter()
                .find(|key| key.key() == fields[0])
                .ok_or_else(invalid)?;
            let value = fields[2].parse().map_err(|_| invalid())?;
            if !key.valid(value) {
                return Err(invalid());
            }
            (key.key(), Choice::Scalar(value))
        };
        let record = Record {
            observed: fields[1].parse().map_err(|_| invalid())?,
            value,
        };
        if records.insert(key, record).is_some() {
            return Err(invalid());
        }
    }
    Ok(records)
}

fn write_lock(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or_else(invalid)?;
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

fn write(path: &Path, updates: Records) -> io::Result<()> {
    let _lock = write_lock(path)?;
    // Recheck under the cross-process lock. Unknown/external content is never
    // truncated, and delayed older observations cannot replace a newer setting.
    let mut records = read(path)?;
    for (key, record) in updates {
        if records
            .get(&key)
            .is_none_or(|old| old.observed <= record.observed)
        {
            records.insert(key, record);
        }
    }
    replace(path, |output| write_records(output, records))
}

fn replace(path: &Path, emit: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temporary = path.with_extension(format!("{}.{next}.tmp", std::process::id()));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let result = (|| {
        let mut output = io::BufWriter::new(&file);
        emit(&mut output)?;
        output.flush()?;
        drop(output);
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn write_records(output: &mut dyn Write, records: Records) -> io::Result<()> {
    writeln!(output, "{HEADER}")?;
    for (key, record) in records {
        write!(output, "{key} {} ", record.observed)?;
        match record.value {
            Choice::Scalar(value) => write!(output, "{value}")?,
            Choice::Gallery(Some(path)) => {
                use std::os::windows::ffi::OsStrExt;
                for unit in path.as_os_str().encode_wide() {
                    write!(output, "{unit:04x}")?;
                }
            }
            Choice::Gallery(None) => {}
        }
        writeln!(output)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
