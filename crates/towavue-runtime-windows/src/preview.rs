use std::collections::hash_map::DefaultHasher;
use std::collections::{HashSet, VecDeque};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use thiserror::Error;
use towavue_core::MediaKind;

use crate::Cancellation;

#[path = "browser_preview.rs"]
pub(crate) mod browser;
#[cfg(test)]
#[path = "shell_thumbnail_trial.rs"]
mod shell_thumbnail_trial;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CACHE_LIMIT_BYTES: u64 = 64 * 1024 * 1024;
const PUBLICATION_LOCK: &str = ".publication.lock";
const WARMING_RESERVE_BYTES: u64 = 256 * 1024;
const MEMORY_LIMIT_BYTES: usize = 16 * 1024 * 1024;
const STATIC_THUMBNAIL_BYTE_LIMIT: usize = 128 * 1024 * 1024;
const IMAGE_PREVIEW_FILE_LIMIT: usize = 1024 * 1024;
const THUMBNAIL_VIEW_VIDEO_FILTER: &str = "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1,format=rgba,pad=240:160:(ow-iw)/2:(oh-ih)/2:color=black@0";
// These on-disk keys predate Folder view. Both thumbnail views reuse
// existing previews without decoding the same media again after an upgrade.
const IMAGE_PREVIEW_VARIANT: &str = "filmstrip-image-v5";
#[path = "video_preview_sheet.rs"]
mod video_sheet;
pub use video_sheet::{VideoPreviewSheet, VideoSheetLayout};
#[cfg(test)]
#[path = "preview_sharing_tests.rs"]
mod sharing_tests;
static NEXT_TEMPORARY: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
thread_local! {
    static REDECODE_MEDIA_PNG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NATIVE_DURATION_PROBE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

type InFlight = Arc<(Mutex<HashSet<String>>, Condvar)>;

struct GenerationLease {
    pending: InFlight,
    key: String,
}

impl Drop for GenerationLease {
    fn drop(&mut self) {
        let (pending, ready) = &*self.pending;
        pending
            .lock()
            .expect("preview generation")
            .remove(&self.key);
        ready.notify_all();
    }
}

#[derive(Default)]
struct PreviewMemory {
    entries: VecDeque<PreviewEntry>,
    bytes: usize,
    durations: VecDeque<(String, Duration)>,
}

struct PreviewEntry {
    key: String,
    image: PreviewImage,
    source_size: Option<(u32, u32)>,
}

pub(super) struct ImagePublication {
    key: String,
    image: PreviewImage,
    source_size: Option<(u32, u32)>,
}

pub struct CachedImagePreview {
    pub image: PreviewImage,
    pub source_size: (u32, u32),
}

impl PreviewMemory {
    fn duration(&mut self, key: &str) -> Option<Duration> {
        let index = self
            .durations
            .iter()
            .position(|(stored, _)| stored == key)?;
        let entry = self.durations.remove(index)?;
        let duration = entry.1;
        self.durations.push_back(entry);
        Some(duration)
    }

    fn insert_encoded(&mut self, key: String, image: PreviewImage, bytes: &[u8]) {
        let source_size = thumbnail_source_size(bytes).or_else(|| {
            self.entries
                .iter()
                .find(|entry| entry.key == key)
                .and_then(|entry| entry.source_size)
        });
        self.insert(key.clone(), image);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.key == key) {
            entry.source_size = source_size;
        }
    }

    fn get(&mut self, key: &str) -> Option<PreviewImage> {
        let index = self.entries.iter().position(|entry| entry.key == key)?;
        let entry = self.entries.remove(index)?;
        let image = entry.image.clone();
        self.entries.push_back(entry);
        Some(image)
    }

    fn insert(&mut self, key: String, image: PreviewImage) {
        if let Some(index) = self.entries.iter().position(|entry| entry.key == key) {
            let previous = self.entries.remove(index).expect("existing preview");
            self.bytes -= previous.image.rgba.len();
        }
        let bytes = image.rgba.len();
        if bytes > MEMORY_LIMIT_BYTES {
            return;
        }
        while self.entries.len() >= 64 || self.bytes + bytes > MEMORY_LIMIT_BYTES {
            let oldest = self.entries.pop_front().expect("preview to evict");
            self.bytes -= oldest.image.rgba.len();
        }
        self.bytes += bytes;
        self.entries.push_back(PreviewEntry {
            key,
            image,
            source_size: None,
        });
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewImage {
    pub width: u32,
    pub height: u32,
    // Share immutable preview pixels across cache hits and queued consumers.
    // Arc<Vec<_>> preserves a decoder's existing allocation, unlike Vec -> Arc<[_]>.
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Clone)]
pub struct MediaPreview {
    pub image: PreviewImage,
    pub duration: Option<Duration>,
}

#[derive(Debug, Error)]
pub enum PreviewError {
    #[error("preview cancelled")]
    Cancelled,
    #[error("preview cache I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not decode generated preview: {0}")]
    Decode(#[from] image::ImageError),
    #[error("could not start {program}: {source}")]
    Start {
        program: &'static str,
        source: std::io::Error,
    },
    #[error("FFmpeg preview generation failed: {0}")]
    Generate(String),
    #[error("FFmpeg preview generation failed: {}", .0.in_language(towavue_core::localization::Language::English))]
    Message(towavue_core::localization::Text),
    #[error("no video frame at the requested preview position")]
    NoFrame,
    #[error("preview input preparation failed: {0}")]
    Seek(#[from] crate::DecodeError),
    #[error("media duration is unavailable or invalid")]
    InvalidDuration,
    #[error("LOCALAPPDATA is unavailable")]
    NoLocalAppData,
    #[error("preview warming deferred")]
    WarmingDeferred,
}

#[derive(Clone)]
pub struct PreviewCache {
    root: PathBuf,
    cancellation: Option<Cancellation>,
    memory: Arc<Mutex<PreviewMemory>>,
    in_flight: InFlight,
    spare_only: bool,
    transient: bool,
}

impl PreviewCache {
    pub fn local() -> Result<Self, PreviewError> {
        let root = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or(PreviewError::NoLocalAppData)?
            .join("towavue")
            .join("preview-cache");
        Self::new(root)
    }

    pub fn new(root: PathBuf) -> Result<Self, PreviewError> {
        if let Err(error) = fs::create_dir_all(&root) {
            crate::diagnostic!("towavue: could not create preview cache: {error}");
        }
        Ok(Self {
            root,
            cancellation: None,
            memory: Arc::default(),
            in_flight: Arc::default(),
            spare_only: false,
            transient: false,
        })
    }

    /// Read existing thumbnails, but keep search generations out of the browser caches.
    pub fn transient(&self) -> Self {
        Self {
            memory: Arc::default(),
            in_flight: Arc::default(),
            transient: true,
            ..self.clone()
        }
    }

    pub fn cancellable(&self, cancellation: Cancellation) -> Self {
        Self {
            root: self.root.clone(),
            cancellation: Some(cancellation),
            memory: Arc::clone(&self.memory),
            in_flight: Arc::clone(&self.in_flight),
            spare_only: self.spare_only,
            transient: self.transient,
        }
    }

    /// Warm one persistent thumbnail without evicting existing disk or memory entries.
    /// False stops the speculative pass when storage is full, busy or unavailable.
    /// Ordinary foreground loading remains independent of this admission decision.
    pub fn warm_thumbnail_view(
        &self,
        source: &Path,
        kind: MediaKind,
    ) -> Result<bool, PreviewError> {
        self.check_cancelled()?;
        if source
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("bmp"))
        {
            return Ok(true); // BMP thumbnails are intentionally memory-only.
        }
        {
            let Some(_publication) = self.publication_lock() else {
                return Ok(false);
            };
            let available = self.spare_capacity(WARMING_RESERVE_BYTES);
            self.check_cancelled()?;
            if !available {
                return Ok(false);
            }
        }
        let warming = Self {
            root: self.root.clone(),
            cancellation: self.cancellation.clone(),
            memory: Arc::default(),
            in_flight: Arc::clone(&self.in_flight),
            spare_only: true,
            transient: false,
        };
        match warming.thumbnail_view(source, kind) {
            Ok(_) => Ok(true),
            Err(PreviewError::WarmingDeferred) => Ok(false),
            Err(error) => Err(error),
        }
    }

    // Persistent lock identity coordinates cache instances/processes. Never hold
    // it while decoding; optional foreground persistence must not wait for it.
    fn publication_lock(&self) -> Option<fs::File> {
        fs::create_dir_all(&self.root).ok()?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join(PUBLICATION_LOCK))
            .ok()?;
        lock.try_lock().ok()?;
        Some(lock)
    }

    fn spare_capacity(&self, additional: u64) -> bool {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return false;
        };
        let mut total = additional;
        for entry in entries {
            if self.check_cancelled().is_err() {
                return false;
            }
            let Ok(entry) = entry else {
                return false;
            };
            let Ok(metadata) = entry.metadata() else {
                return false;
            };
            if metadata.is_file() {
                total = total.saturating_add(metadata.len());
            }
            if total > CACHE_LIMIT_BYTES {
                return false;
            }
        }
        total <= CACHE_LIMIT_BYTES
    }

    fn check_cancelled(&self) -> Result<(), PreviewError> {
        check_cancelled(self.cancellation.as_ref())
    }

    /// Video thumbnails fit within a square of `width` pixels with square-pixel output.
    pub fn thumbnail(
        &self,
        source: &Path,
        position: Duration,
        width: u32,
    ) -> Result<PreviewImage, PreviewError> {
        self.thumbnail_for_track(source, None, position, width)
    }

    pub fn thumbnail_for_track(
        &self,
        source: &Path,
        track: Option<towavue_core::VideoTrackId>,
        position: Duration,
        width: u32,
    ) -> Result<PreviewImage, PreviewError> {
        self.check_cancelled()?;
        if MediaKind::from_path(source) == Some(MediaKind::Video) {
            if width == 0 {
                return Err(PreviewError::Generate(
                    "invalid thumbnail dimensions".into(),
                ));
            }
            return self.video_frame_for_track(
                source,
                track,
                position,
                &format!("thumbnail-video-v4-{}-{width}{}", position.as_nanos(), track.map_or(String::new(), |track| format!("-stream-{}", track.index()))),
                &format!("scale={width}:{width}:force_original_aspect_ratio=decrease:reset_sar=1,format=rgba"),
            );
        }
        let key = cache_key(
            source,
            &format!("thumbnail-v3-{}-{width}", position.as_millis()),
        )?;
        self.load_or_generate(key, || {
            frame_preview(
                source,
                position,
                &format!("scale={width}:-2:force_original_aspect_ratio=decrease"),
                self.cancellation.as_ref(),
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn disk_entry_keys(&self) -> HashSet<String> {
        fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let mut name = entry.file_name().into_string().ok()?;
                name.make_ascii_lowercase();
                if !name.ends_with(".png") {
                    return None;
                }
                name.truncate(name.len() - 4);
                Some(name)
            })
            .collect()
    }

    pub(crate) fn cached_thumbnail_view(
        &self,
        source: &Path,
        kind: MediaKind,
    ) -> Result<Option<MediaPreview>, PreviewError> {
        self.check_cancelled()?;
        let identity = source_identity(source)?;
        let variant = thumbnail_view_variant(kind);
        let key = variant_key(source, &identity, variant);
        let preview = self.memory_preview(source, kind, &identity, &key);
        self.check_cancelled()?;
        if preview.is_some() && cache_key(source, variant)? != key {
            return Ok(None);
        }
        Ok(preview)
    }

    // The caller validates a hit before publishing. All variants in this probe
    // must refer to the same canonical path, size and modification time.
    fn memory_preview(
        &self,
        path: &Path,
        kind: MediaKind,
        identity: &DefaultHasher,
        key: &str,
    ) -> Option<MediaPreview> {
        let duration_key =
            (kind != MediaKind::Image).then(|| variant_key(path, identity, "duration-v1"));
        let mut memory = self.memory.lock().expect("preview memory");
        let duration = match duration_key {
            Some(key) => Some(memory.duration(&key)?),
            None => None,
        };
        memory
            .get(key)
            .map(|image| MediaPreview { image, duration })
    }

    // Publish pixels before optional cache encoding/writes, without the repeated
    // speculative probe. Later original opens still need the shared PNG cache.
    pub(crate) fn browser_image(
        &self,
        source: &Path,
    ) -> Result<(MediaPreview, Option<ImagePublication>), PreviewError> {
        self.check_cancelled()?;
        let key = cache_key(source, IMAGE_PREVIEW_VARIANT)?;
        let cached = self.memory.lock().expect("preview memory").get(&key);
        if let Some(image) = cached {
            self.check_cancelled()?;
            return Ok((
                MediaPreview {
                    image,
                    duration: None,
                },
                None,
            ));
        }
        let _lease = self.claim_generation(&key)?;
        let cached = self.memory.lock().expect("preview memory").get(&key);
        if let Some(image) = cached {
            self.check_cancelled()?;
            return Ok((
                MediaPreview {
                    image,
                    duration: None,
                },
                None,
            ));
        }
        if let Some(preview) = self.cached_image(source)? {
            return Ok((
                MediaPreview {
                    image: preview.image,
                    duration: None,
                },
                None,
            ));
        }
        let current = || self.check_cancelled().is_ok();
        let jpeg = image::ImageFormat::from_path(source).ok() == Some(image::ImageFormat::Jpeg);
        let direct = if jpeg {
            crate::image::jpeg_thumbnail(source, crate::image::IMAGE_BYTE_LIMIT, &current)
        } else {
            crate::image::first_image_preview(source, crate::image::IMAGE_BYTE_LIMIT, &current)
        }
        .ok()
        .flatten();
        let memory_only = !jpeg && direct.is_some();
        let direct = direct
            .or_else(|| static_thumbnail_pixels(source, STATIC_THUMBNAIL_BYTE_LIMIT, &current));
        self.check_cancelled()?;
        let (image, source_size) = if let Some(preview) = direct {
            (preview.image, Some(preview.source_size))
        } else {
            (
                decode_png(&frame_preview(
                    source,
                    Duration::ZERO,
                    "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1",
                    self.cancellation.as_ref(),
                )?)?,
                None,
            )
        };
        self.check_cancelled()?;
        if cache_key(source, IMAGE_PREVIEW_VARIANT)? != key {
            return Err(PreviewError::Generate(
                "Source changed during preview generation".into(),
            ));
        }
        let mut memory = self.memory.lock().expect("preview memory");
        memory.insert(key.clone(), image.clone());
        memory
            .entries
            .back_mut()
            .expect("bounded browser preview")
            .source_size = source_size;
        let publication = (!memory_only).then(|| ImagePublication {
            key,
            image: image.clone(),
            source_size,
        });
        Ok((
            MediaPreview {
                image,
                duration: None,
            },
            publication,
        ))
    }

    pub(super) fn publish_browser_image(&self, source: &Path, publication: ImagePublication) {
        use image::ImageEncoder;
        let current = || {
            self.check_cancelled().is_ok()
                && cache_key(source, IMAGE_PREVIEW_VARIANT).ok().as_ref() == Some(&publication.key)
        };
        if !current() {
            return;
        }
        let mut bytes = Vec::new();
        let image = &publication.image;
        if image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                &image.rgba,
                image.width,
                image.height,
                image::ExtendedColorType::Rgba8,
            )
            .is_err()
        {
            return;
        }
        if let Some(size) = publication.source_size {
            bytes = thumbnail_size_chunk(bytes, size);
        }
        if !current() {
            return;
        }
        let Some(_lock) = self.publication_lock() else {
            return;
        };
        let temporary = self.root.join(format!(
            "{}.{}.{}.tmp",
            publication.key,
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        let path = self.root.join(format!("{}.png", publication.key));
        if let Err(error) = fs::write(&temporary, bytes).and_then(|()| fs::rename(&temporary, path))
        {
            let _ = fs::remove_file(&temporary);
            crate::diagnostic!("towavue: could not store preview cache: {error}");
        }
        if let Err(error) = self.prune() {
            crate::diagnostic!("towavue: could not prune preview cache: {error}");
        }
    }

    pub fn thumbnail_view(
        &self,
        source: &Path,
        kind: MediaKind,
    ) -> Result<MediaPreview, PreviewError> {
        self.check_cancelled()?;
        if kind != MediaKind::Image {
            return self.timed_thumbnail_view(source, kind);
        }
        let image = {
            let key = cache_key(source, IMAGE_PREVIEW_VARIANT)?;
            let cached = self.memory.lock().expect("preview memory").get(&key);
            if let Some(image) = cached {
                self.check_cancelled()?;
                image
            } else if image::ImageFormat::from_path(source).ok() != Some(image::ImageFormat::Jpeg)
                && !self.root.join(format!("{key}.png")).is_file()
                && let Some(preview) =
                    self.prepare_image_preview(source, crate::image::IMAGE_BYTE_LIMIT, &|| {
                        self.check_cancelled().is_ok()
                    })
            {
                // Plain BMP row sampling is cheaper than encoding/reloading a cache PNG.
                preview.image
            } else {
                self.load_or_generate_ready(key.clone(), || {
                    let current = || self.check_cancelled().is_ok();
                    let direct = if image::ImageFormat::from_path(source).ok()
                        == Some(image::ImageFormat::Jpeg)
                    {
                        crate::image::jpeg_thumbnail(
                            source,
                            crate::image::IMAGE_BYTE_LIMIT,
                            &current,
                        )
                    } else {
                        crate::image::first_image_preview(
                            source,
                            crate::image::IMAGE_BYTE_LIMIT,
                            &current,
                        )
                    }
                    .ok()
                    .flatten()
                    .and_then(|preview| {
                        let image = image::RgbaImage::from_raw(
                            preview.image.width,
                            preview.image.height,
                            Arc::unwrap_or_clone(preview.image.rgba),
                        )?;
                        let image = image::DynamicImage::ImageRgba8(image);
                        let bytes = thumbnail_png(&image, preview.source_size, &current)?;
                        Some((
                            bytes,
                            Some(PreviewImage {
                                width: image.width(),
                                height: image.height(),
                                rgba: image.into_rgba8().into_raw().into(),
                            }),
                        ))
                    })
                    .or_else(|| {
                        static_thumbnail_ready(source, STATIC_THUMBNAIL_BYTE_LIMIT, &current)
                            .map(|(bytes, image)| (bytes, Some(image)))
                    });
                    self.check_cancelled()?;
                    let prepared = if let Some(prepared) = direct {
                        prepared
                    } else {
                        (
                            frame_preview(
                                source,
                                Duration::ZERO,
                                "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1",
                                self.cancellation.as_ref(),
                            )?,
                            None,
                        )
                    };
                    if cache_key(source, IMAGE_PREVIEW_VARIANT)? != key {
                        return Err(PreviewError::Generate(
                            "Source changed during preview generation".into(),
                        ));
                    }
                    Ok(prepared)
                })?
            }
        };
        Ok(MediaPreview {
            image,
            duration: None,
        })
    }

    fn timed_thumbnail_view(
        &self,
        source: &Path,
        kind: MediaKind,
    ) -> Result<MediaPreview, PreviewError> {
        let variant = thumbnail_view_variant(kind);
        let key = cache_key(source, variant)?;
        let mut probed_duration = None;
        let image = self.load_or_generate_ready(key.clone(), || {
            let mut input = None;
            let duration = self.duration_and_input(source, &mut input).ok();
            probed_duration = Some(duration);
            self.check_cancelled()?;
            let prepared = if kind == MediaKind::Audio {
                let pixels = crate::waveform::native::decode_with_input(
                    source,
                    240,
                    160,
                    &self.cancellation.clone().unwrap_or_default(),
                    input,
                )?;
                ready_preview_png(pixels)?
            } else {
                self.generate_video_frame(
                    source,
                    input,
                    None,
                    duration.unwrap_or_default().mul_f64(0.1),
                    THUMBNAIL_VIEW_VIDEO_FILTER,
                )?
            };
            if cache_key(source, variant)? != key {
                return Err(PreviewError::Generate(
                    "Source changed during preview generation".into(),
                ));
            }
            Ok(prepared)
        })?;
        let duration = probed_duration.unwrap_or_else(|| self.duration(source).ok());
        self.check_cancelled()?;
        Ok(MediaPreview { image, duration })
    }

    fn video_frame_for_track(
        &self,
        source: &Path,
        track: Option<towavue_core::VideoTrackId>,
        position: Duration,
        variant: &str,
        filter: &str,
    ) -> Result<PreviewImage, PreviewError> {
        let key = cache_key(source, variant)?;
        self.load_or_generate_ready(key.clone(), || {
            let prepared = self.generate_video_frame(source, None, track, position, filter)?;
            self.check_cancelled()?;
            if cache_key(source, variant)? != key {
                return Err(PreviewError::Generate(
                    "Source changed during preview generation".into(),
                ));
            }
            Ok(prepared)
        })
    }

    fn generate_video_frame(
        &self,
        source: &Path,
        input: Option<ffmpeg_next::format::context::Input>,
        track: Option<towavue_core::VideoTrackId>,
        position: Duration,
        filter: &str,
    ) -> Result<(Vec<u8>, Option<PreviewImage>), PreviewError> {
        let mut frame = None;
        let result = crate::decode::preview_video_frames_for_track(
            source,
            input,
            track,
            &[position],
            filter,
            &|| {
                self.cancellation
                    .as_ref()
                    .is_some_and(Cancellation::is_cancelled)
            },
            |_, image| frame = Some(image),
        );
        self.check_cancelled()?;
        match result {
            Ok(()) => {
                let frame = frame.ok_or(PreviewError::NoFrame)?;
                let image = image::RgbaImage::from_raw(
                    frame.width,
                    frame.height,
                    Arc::unwrap_or_clone(frame.rgba),
                )
                .expect("packed preview frame");
                ready_preview_png(image)
            }
            Err(error) => {
                crate::diagnostic!(
                    "towavue: auxiliary preview decoder unavailable; using frame fallback: {error}"
                );
                Ok((
                    frame_preview_for_track(
                        source,
                        track,
                        position,
                        filter,
                        self.cancellation.as_ref(),
                    )?,
                    None,
                ))
            }
        }
    }

    pub fn waveform(
        &self,
        source: &Path,
        width: u32,
        height: u32,
    ) -> Result<PreviewImage, PreviewError> {
        self.waveform_using(source, width, height, || {
            crate::waveform::native::decode(
                source,
                width,
                height,
                &self.cancellation.clone().unwrap_or_default(),
            )
        })
    }

    /// Source-time overview for video track selection, including leading silence
    /// and an audio tail shorter than the video. Track identity owns its cache key.
    pub fn video_waveform(
        &self,
        source: &Path,
        track: Option<towavue_core::AudioTrackId>,
        width: u32,
        height: u32,
    ) -> Result<PreviewImage, PreviewError> {
        self.waveform_overview(source, true, track, width, height)
            .map(|(image, _)| image)
    }

    /// Cache one lossless f32 per column for the timeline. The image is scaled
    /// for the unedited source, while the peaks let the UI rescale edits without I/O.
    pub fn waveform_overview(
        &self,
        source: &Path,
        video: bool,
        track: Option<towavue_core::AudioTrackId>,
        width: u32,
        height: u32,
    ) -> Result<(PreviewImage, Vec<f32>), PreviewError> {
        self.check_cancelled()?;
        if !(1..=8192).contains(&width) || !(1..=1024).contains(&height) {
            return Err(PreviewError::Message(
                towavue_core::localization::Text::WaveformInvalidInput,
            ));
        }
        let variant = if video {
            format!(
                "video-waveform-v3-float-{}-{width}",
                track.map_or_else(|| "default".into(), |track| track.index().to_string())
            )
        } else {
            format!("audio-overview-v1-float-{width}")
        };
        let key = cache_key(source, &variant)?;
        let raw = self.load_or_generate_ready(key.clone(), || {
            let values = if video {
                let duration = self.duration(source)?;
                let duration = towavue_core::MediaTime::from_nanoseconds(
                    i64::try_from(duration.as_nanos())
                        .map_err(|_| PreviewError::InvalidDuration)?,
                );
                let plan = towavue_core::EditTimeline::new(duration, Default::default())
                    .ok_or(PreviewError::InvalidDuration)?;
                crate::timeline_audio_track_waveform(
                    source,
                    track,
                    &plan,
                    1.0,
                    1.0,
                    width,
                    &self.cancellation.clone().unwrap_or_default(),
                )?
            } else {
                let cancellation = self.cancellation.clone().unwrap_or_default();
                crate::waveform::native::columns(source, width, None, false, move || {
                    cancellation.is_cancelled()
                })?
            };
            self.check_cancelled()?;
            if cache_key(source, &variant)? != key {
                return Err(PreviewError::Generate(
                    "Source changed during preview generation".into(),
                ));
            }
            // PNG is only a lossless byte container here, never a display texture.
            let bytes = values.into_iter().flat_map(f32::to_le_bytes).collect();
            ready_preview_png(
                image::RgbaImage::from_raw(width, 1, bytes).ok_or(PreviewError::InvalidDuration)?,
            )
        })?;
        let values: Vec<_> = raw
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(f32::from_le_bytes)
            .collect();
        if raw.width != width || raw.height != 1 || values.iter().any(|v| !v.is_finite() || *v < 0.)
        {
            return Err(PreviewError::Generate("invalid cached waveform".into()));
        }
        let image = crate::waveform::rasterize_columns(&values, height);
        Ok((
            PreviewImage {
                width,
                height,
                rgba: image.into_raw().into(),
            },
            values,
        ))
    }

    fn waveform_using(
        &self,
        source: &Path,
        width: u32,
        height: u32,
        generate: impl FnOnce() -> Result<image::RgbaImage, PreviewError>,
    ) -> Result<PreviewImage, PreviewError> {
        self.check_cancelled()?;
        if width == 0 || height == 0 {
            return Err(PreviewError::Generate("invalid waveform dimensions".into()));
        }
        let key = cache_key(source, &format!("waveform-v5-float-{width}-{height}"))?;
        self.load_or_generate_ready(key, || ready_preview_png(generate()?))
    }

    /// Historical helper-process backend, only for same-cache-path comparisons.
    #[cfg(feature = "waveform-verification")]
    pub fn verification_cli_waveform(
        &self,
        source: &Path,
        width: u32,
        height: u32,
    ) -> Result<PreviewImage, PreviewError> {
        self.waveform_using(source, width, height, || {
            let (_, stream) = crate::decode::preview_input_for_track(
                source,
                None,
                ffmpeg_next::media::Type::Audio,
                Duration::ZERO,
                &|| {
                    self.cancellation
                        .as_ref()
                        .is_some_and(Cancellation::is_cancelled)
                },
            )?;
            let command = hidden_command(
                &tool_path("ffmpeg.exe")?,
                [
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    &source.display().to_string(),
                    "-map",
                    &format!("0:{stream}"),
                    "-ac",
                    "2",
                    "-c:a",
                    "pcm_f32le",
                    "-f",
                    "f32le",
                    "pipe:1",
                ],
            );
            let cancellation = self.cancellation.clone().unwrap_or_default();
            let result = cancellation.read_output(command, move |reader| {
                Ok(crate::waveform::read_stereo(reader, width, height))
            });
            self.check_cancelled()?;
            let (status, image, diagnostics) = result.map_err(|source| PreviewError::Start {
                program: "FFmpeg",
                source,
            })?;
            if !status.success() {
                return Err(PreviewError::Generate(
                    String::from_utf8_lossy(&diagnostics).trim().into(),
                ));
            }
            image.map_err(|error| PreviewError::Generate(error.to_string()))
        })
    }

    pub fn duration(&self, source: &Path) -> Result<Duration, PreviewError> {
        self.duration_and_input(source, &mut None)
    }

    fn duration_and_input(
        &self,
        source: &Path,
        probed: &mut Option<ffmpeg_next::format::context::Input>,
    ) -> Result<Duration, PreviewError> {
        self.check_cancelled()?;
        self.duration_with(cache_key(source, "duration-v1")?, || {
            self.probe_duration(source, probed)
        })
    }

    fn duration_with(
        &self,
        key: String,
        probe: impl FnOnce() -> Result<Duration, PreviewError>,
    ) -> Result<Duration, PreviewError> {
        let _lease = self.claim_generation(&key)?;
        {
            let mut memory = self.memory.lock().expect("preview memory");
            if let Some(duration) = memory.duration(&key) {
                return Ok(duration);
            }
        }
        let duration = probe()?;
        self.check_cancelled()?;
        let mut memory = self.memory.lock().expect("preview memory");
        if memory.durations.len() == 64 {
            memory.durations.pop_front();
        }
        memory.durations.push_back((key, duration));
        Ok(duration)
    }

    fn probe_duration(
        &self,
        source: &Path,
        probed: &mut Option<ffmpeg_next::format::context::Input>,
    ) -> Result<Duration, PreviewError> {
        #[cfg(test)]
        if !NATIVE_DURATION_PROBE.get() {
            return self.probe_duration_cli(source);
        }
        self.check_cancelled()?;
        ffmpeg_next::init().map_err(|_| PreviewError::InvalidDuration)?;
        let cancellation = self.cancellation.clone().unwrap_or_default();
        // The calling worker owns the input and its interrupt closure until drop.
        // Only the cold-thumbnail caller retains the probed input on this worker.
        let result =
            ffmpeg_next::format::input_with_interrupt(source, move || cancellation.is_cancelled());
        self.check_cancelled()?;
        // The buffered input is usable even when the container has no duration.
        let input = probed.insert(result.map_err(|_| PreviewError::InvalidDuration)?);
        let duration = input.duration();
        if duration == ffmpeg_next::ffi::AV_NOPTS_VALUE {
            return Err(PreviewError::InvalidDuration);
        }
        let mut seconds = duration as f64 / 1_000_000.0;
        if input
            .format()
            .name()
            .split(',')
            .any(|name| matches!(name, "matroska" | "webm"))
        {
            seconds -= crate::decode::input_origin(input) as f64 / 1_000_000.0;
        }
        Duration::try_from_secs_f64(seconds).map_err(|_| PreviewError::InvalidDuration)
    }

    #[cfg(test)]
    fn probe_duration_cli(&self, source: &Path) -> Result<Duration, PreviewError> {
        let executable = tool_path("ffprobe.exe")?;
        let command = hidden_command(
            &executable,
            [
                "-v",
                "error",
                "-show_entries",
                "format=format_name,start_time,duration",
                "-of",
                "default=noprint_wrappers=1",
                &source.display().to_string(),
            ],
        );
        let output = run_command(command, self.cancellation.as_ref(), "FFprobe")?;
        if !output.status.success() {
            return Err(PreviewError::InvalidDuration);
        }
        probed_duration(&String::from_utf8_lossy(&output.stdout))
    }

    fn load_or_generate(
        &self,
        key: String,
        generate: impl FnOnce() -> Result<Vec<u8>, PreviewError>,
    ) -> Result<PreviewImage, PreviewError> {
        self.load_or_generate_ready(key, || generate().map(|bytes| (bytes, None)))
    }

    // Locally encoded thumbnails can transfer their original RGBA allocation.
    // Existing disk entries and encoded-only generators still pass through decode_png.
    fn load_or_generate_ready(
        &self,
        key: String,
        generate: impl FnOnce() -> Result<(Vec<u8>, Option<PreviewImage>), PreviewError>,
    ) -> Result<PreviewImage, PreviewError> {
        self.check_cancelled()?;
        if let Some(image) = self.memory.lock().expect("preview memory").get(&key) {
            self.check_cancelled()?;
            return Ok(image);
        }
        // Coalesce only this key. Never hold a cache mutex during decode or disk I/O.
        let _lease = self.claim_generation(&key)?;
        self.check_cancelled()?;
        let cached = self.memory.lock().expect("preview memory").get(&key);
        if let Some(image) = cached {
            self.check_cancelled()?;
            return Ok(image);
        }
        let path = self.root.join(format!("{key}.png"));
        if let Ok(bytes) = fs::read(&path)
            && let Ok(image) = decode_png(&bytes)
        {
            self.check_cancelled()?;
            self.memory
                .lock()
                .expect("preview memory")
                .insert_encoded(key, image.clone(), &bytes);
            return Ok(image);
        }
        let (bytes, ready) = generate()?;
        let image = match ready {
            Some(image) => image,
            None => decode_png(&bytes)?,
        };
        self.check_cancelled()?;
        if self.transient {
            return Ok(image);
        }
        let temporary = self.root.join(format!(
            "{key}.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        // Disk persistence is optional once valid pixels are available.
        let stored = self.publication_lock().map(|_publication| {
            if self.spare_only && !self.spare_capacity(bytes.len() as u64) {
                return Err(std::io::Error::other(
                    "preview warming has no spare capacity",
                ));
            }
            let stored = fs::write(&temporary, &bytes)
                .and_then(|()| fs::rename(&temporary, &path))
                .inspect_err(|_| {
                    let _ = fs::remove_file(&temporary);
                });
            if !self.spare_only
                && let Err(error) = self.prune()
            {
                crate::diagnostic!("towavue: could not prune preview cache: {error}");
            }
            stored
        });
        if self.spare_only && !matches!(stored, Some(Ok(()))) {
            self.check_cancelled()?;
            return Err(PreviewError::WarmingDeferred);
        }
        if let Some(Err(error)) = &stored {
            crate::diagnostic!("towavue: could not store preview cache: {error}");
        }
        self.check_cancelled()?;
        // Disk failures must not force every waiting caller to decode the same media.
        self.memory
            .lock()
            .expect("preview memory")
            .insert_encoded(key, image.clone(), &bytes);
        Ok(image)
    }

    fn claim_generation(&self, key: &str) -> Result<GenerationLease, PreviewError> {
        let (pending, ready) = &*self.in_flight;
        let mut pending = pending.lock().expect("preview generation");
        loop {
            self.check_cancelled()?;
            if pending.insert(key.to_owned()) {
                return Ok(GenerationLease {
                    pending: Arc::clone(&self.in_flight),
                    key: key.to_owned(),
                });
            }
            pending = ready
                .wait_timeout(pending, Duration::from_millis(10))
                .expect("preview generation")
                .0;
        }
    }

    pub(crate) fn remember_image(
        &self,
        path: &Path,
        decoded: &crate::DecodedImage,
        current: &dyn Fn() -> bool,
    ) {
        if let Some(frame) = decoded.frames.first() {
            self.remember_pixels(path, frame.width, frame.height, &frame.rgba, current);
        }
    }

    pub(crate) fn prepare_image_preview(
        &self,
        path: &Path,
        byte_limit: usize,
        current: &dyn Fn() -> bool,
    ) -> Option<CachedImagePreview> {
        self.prepare_preview(path, current, || {
            crate::image::first_image_preview(path, byte_limit, current)
                .ok()
                .flatten()
        })
    }

    pub(crate) fn prepare_animation_preview(
        &self,
        path: &Path,
        byte_limit: usize,
        current: &dyn Fn() -> bool,
    ) -> Option<CachedImagePreview> {
        self.prepare_preview(path, current, || {
            let frame = crate::image::first_animation_frame(path, byte_limit, current).ok()??;
            Some(CachedImagePreview {
                source_size: (frame.width, frame.height),
                image: preview_pixels(frame.width, frame.height, &frame.rgba, current)?,
            })
        })
    }

    fn prepare_preview(
        &self,
        path: &Path,
        current: &dyn Fn() -> bool,
        generate: impl FnOnce() -> Option<CachedImagePreview>,
    ) -> Option<CachedImagePreview> {
        if !current() {
            return None;
        }
        if let Ok(Some(preview)) = self.cached_image(path) {
            return Some(preview);
        }
        let key = cache_key(path, IMAGE_PREVIEW_VARIANT).ok()?;
        // Speculation must neither duplicate this key nor delay the original
        // behind another window's preview generator.
        if !self
            .in_flight
            .0
            .lock()
            .expect("preview generation")
            .insert(key.clone())
        {
            return None;
        }
        let _lease = GenerationLease {
            pending: Arc::clone(&self.in_flight),
            key: key.clone(),
        };
        if let Ok(Some(preview)) = self.cached_image(path) {
            return Some(preview);
        }
        let preview = generate()?;
        if !current() || cache_key(path, IMAGE_PREVIEW_VARIANT).ok().as_ref() != Some(&key) {
            return None;
        }
        let mut memory = self.memory.lock().expect("preview memory");
        memory.insert(key, preview.image.clone());
        memory
            .entries
            .back_mut()
            .expect("bounded image preview")
            .source_size = Some(preview.source_size);
        Some(preview)
    }

    pub(crate) fn remember_pixels(
        &self,
        path: &Path,
        source_width: u32,
        source_height: u32,
        pixels: &[u8],
        current: &dyn Fn() -> bool,
    ) {
        if !current() {
            return;
        }
        let Ok(key) = cache_key(path, IMAGE_PREVIEW_VARIANT) else {
            return;
        };
        {
            let mut memory = self.memory.lock().expect("preview memory");
            if let Some(entry) = memory.entries.iter_mut().find(|entry| entry.key == key) {
                entry.source_size = Some((source_width, source_height));
                return;
            }
        }
        let Some(preview) = preview_pixels(source_width, source_height, pixels, current) else {
            return;
        };
        if current() && cache_key(path, IMAGE_PREVIEW_VARIANT).ok().as_ref() == Some(&key) {
            let mut memory = self.memory.lock().expect("preview memory");
            memory.insert(key, preview);
            memory
                .entries
                .back_mut()
                .expect("bounded image preview")
                .source_size = Some((source_width, source_height));
        }
    }

    pub fn cached_image(&self, path: &Path) -> Result<Option<CachedImagePreview>, PreviewError> {
        self.check_cancelled()?;
        let key = cache_key(path, IMAGE_PREVIEW_VARIANT)?;
        let preview = {
            let mut memory = self.memory.lock().expect("preview memory");
            let size = memory
                .entries
                .iter()
                .find(|entry| entry.key == key)
                .and_then(|entry| entry.source_size);
            size.and_then(|source_size| {
                memory
                    .get(&key)
                    .map(|image| CachedImagePreview { image, source_size })
            })
        };
        self.check_cancelled()?;
        if preview.is_some() {
            return Ok(preview);
        }
        self.read_cached_image(path, &key)
    }

    // The scheduling key may predate this read; revalidate the source before publication.
    pub(crate) fn read_cached_image(
        &self,
        path: &Path,
        key: &str,
    ) -> Result<Option<CachedImagePreview>, PreviewError> {
        self.check_cancelled()?;
        let Ok(file) = fs::File::open(self.root.join(format!("{key}.png"))) else {
            return Ok(None);
        };
        let mut bytes = Vec::new();
        let read = file
            .take((IMAGE_PREVIEW_FILE_LIMIT + 1) as u64)
            .read_to_end(&mut bytes);
        self.check_cancelled()?;
        if read.is_err() || bytes.len() > IMAGE_PREVIEW_FILE_LIMIT {
            return Ok(None);
        }
        let Some(source_size) = thumbnail_source_size(&bytes) else {
            return Ok(None);
        };
        let Ok(image) = decode_png(&bytes) else {
            return Ok(None);
        };
        self.check_cancelled()?;
        if cache_key(path, IMAGE_PREVIEW_VARIANT)? != key {
            return Ok(None);
        }
        self.memory.lock().expect("preview memory").insert_encoded(
            key.to_owned(),
            image.clone(),
            &bytes,
        );
        Ok(Some(CachedImagePreview { image, source_size }))
    }

    fn prune(&self) -> Result<(), PreviewError> {
        let mut entries = fs::read_dir(&self.root)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name() != PUBLICATION_LOCK)
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                metadata.is_file().then(|| {
                    (
                        entry,
                        metadata.len(),
                        metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    )
                })
            })
            .collect::<Vec<_>>();
        let mut total = entries.iter().map(|(_, length, _)| length).sum::<u64>();
        if total <= CACHE_LIMIT_BYTES {
            return Ok(());
        }
        entries.sort_by_key(|(_, _, modified)| *modified);
        for (entry, length, _) in entries {
            if total <= CACHE_LIMIT_BYTES {
                break;
            }
            if fs::remove_file(entry.path()).is_ok() {
                total = total.saturating_sub(length);
            }
        }
        Ok(())
    }
}

fn preview_pixels(
    source_width: u32,
    source_height: u32,
    pixels: &[u8],
    current: &dyn Fn() -> bool,
) -> Option<PreviewImage> {
    let scale = (240.0 / f64::from(source_width))
        .min(160.0 / f64::from(source_height))
        .min(1.0);
    let width = (f64::from(source_width) * scale).round().max(1.0) as u32;
    let height = (f64::from(source_height) * scale).round().max(1.0) as u32;
    if (width, height) == (source_width, source_height) {
        return Some(PreviewImage {
            width,
            height,
            rgba: pixels.to_vec().into(),
        });
    }
    let mut rows = crate::image::thumbnail::Rows::new(source_width, source_height, width, height);
    for (y, row) in pixels.chunks_exact(source_width as usize * 4).enumerate() {
        if !current() {
            return None;
        }
        rows.push(y as u32, |x| {
            row[x * 4..x * 4 + 4].try_into().expect("RGBA pixel")
        });
    }
    Some(rows.finish())
}

fn thumbnail_view_variant(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => IMAGE_PREVIEW_VARIANT,
        MediaKind::Video => "filmstrip-video-v5",
        MediaKind::Audio => "waveform-v5-float-240-160",
    }
}

fn cache_key(source: &Path, variant: &str) -> Result<String, PreviewError> {
    Ok(variant_key(source, &source_identity(source)?, variant))
}

fn source_identity(source: &Path) -> Result<DefaultHasher, PreviewError> {
    let metadata = source.metadata()?;
    let modified = metadata
        .modified()?
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let mut hasher = DefaultHasher::new();
    source
        .canonicalize()
        .unwrap_or_else(|_| source.to_owned())
        .to_string_lossy()
        .to_lowercase()
        .hash(&mut hasher);
    metadata.len().hash(&mut hasher);
    modified.hash(&mut hasher);
    Ok(hasher)
}

fn variant_key(source: &Path, identity: &DefaultHasher, variant: &str) -> String {
    let mut hasher = identity.clone();
    // Old AVIF thumbnails can contain unmerged alpha, untransformed pixels or
    // colors expanded with the wrong range/matrix/chroma siting, or omitted tile alpha.
    // Invalidate only this format, retaining warm caches for other images.
    let variant = if variant == IMAGE_PREVIEW_VARIANT
        && source
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("avif"))
    {
        "filmstrip-avif-v6"
    } else {
        variant
    };
    variant.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

fn static_thumbnail_ready(
    source: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
) -> Option<(Vec<u8>, PreviewImage)> {
    let preview = static_thumbnail_pixels(source, byte_limit, current)?;
    let small = image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(
        preview.image.width,
        preview.image.height,
        Arc::unwrap_or_clone(preview.image.rgba),
    )?);
    let bytes = thumbnail_png(&small, preview.source_size, current)?;
    let image = PreviewImage {
        width: small.width(),
        height: small.height(),
        rgba: small.into_rgba8().into_raw().into(),
    };
    Some((bytes, image))
}

fn static_thumbnail_pixels(
    source: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
) -> Option<CachedImagePreview> {
    let format = image::ImageFormat::from_path(source).ok();
    if format == Some(image::ImageFormat::Png)
        && let Some(preview) = crate::image::png_thumbnail(source, byte_limit, current)
            .ok()
            .flatten()
    {
        return Some(preview);
    }
    let frame = if format == Some(image::ImageFormat::Avif) {
        // Static prefetch excludes AVIF sequences; use the first oriented frame.
        crate::image::first_animation_frame(source, byte_limit, current).ok()??
    } else {
        match crate::image::decode_image_for_prefetch(source, byte_limit, current).ok()? {
            Some(image) => image.frames.into_iter().next()?,
            None => crate::image::first_animation_frame(source, byte_limit, current).ok()??,
        }
    };
    let source_size = (frame.width, frame.height);
    if frame.width > 240 || frame.height > 160 {
        let image = preview_pixels(frame.width, frame.height, &frame.rgba, current)?;
        return Some(CachedImagePreview { source_size, image });
    }
    let image = image::RgbaImage::from_raw(frame.width, frame.height, frame.rgba)?;
    let small = image::DynamicImage::ImageRgba8(image).resize(
        240,
        160,
        image::imageops::FilterType::Nearest,
    );
    // Keep the decoded/sampled pixels instead of decoding our new cache PNG again.
    let image = PreviewImage {
        width: small.width(),
        height: small.height(),
        rgba: small.into_rgba8().into_raw().into(),
    };
    current().then_some(CachedImagePreview { source_size, image })
}

fn thumbnail_png(
    small: &image::DynamicImage,
    source_size: (u32, u32),
    current: &dyn Fn() -> bool,
) -> Option<Vec<u8>> {
    if !current() {
        return None;
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    small.write_to(&mut bytes, image::ImageFormat::Png).ok()?;
    current().then(|| thumbnail_size_chunk(bytes.into_inner(), source_size))
}

fn thumbnail_size_chunk(mut bytes: Vec<u8>, source_size: (u32, u32)) -> Vec<u8> {
    // The private ancillary chunk follows IHDR in our cache PNGs, never source files.
    let mut chunk = Vec::with_capacity(20);
    chunk.extend_from_slice(&8_u32.to_be_bytes());
    chunk.extend_from_slice(b"tvSz");
    chunk.extend_from_slice(&source_size.0.to_be_bytes());
    chunk.extend_from_slice(&source_size.1.to_be_bytes());
    chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
    bytes.splice(33..33, chunk);
    bytes
}

fn thumbnail_source_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let header = bytes.get(..53)?;
    if &header[..16] != b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"
        || &header[33..41] != b"\0\0\0\x08tvSz"
        || crc32fast::hash(&header[37..49]) != u32::from_be_bytes(header[49..53].try_into().ok()?)
    {
        return None;
    }
    let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
    if !(1..=240).contains(&width) || !(1..=160).contains(&height) {
        return None;
    }
    let width = u32::from_be_bytes(header[41..45].try_into().ok()?);
    let height = u32::from_be_bytes(header[45..49].try_into().ok()?);
    let bytes = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(4)?;
    (width != 0 && height != 0 && bytes <= crate::image::IMAGE_BYTE_LIMIT as u64)
        .then_some((width, height))
}

fn frame_preview(
    source: &Path,
    position: Duration,
    filter: &str,
    cancellation: Option<&Cancellation>,
) -> Result<Vec<u8>, PreviewError> {
    frame_preview_for_track(source, None, position, filter, cancellation)
}

fn frame_preview_for_track(
    source: &Path,
    track: Option<towavue_core::VideoTrackId>,
    position: Duration,
    filter: &str,
    cancellation: Option<&Cancellation>,
) -> Result<Vec<u8>, PreviewError> {
    let generate = |position| {
        let mut arguments =
            preview_input_arguments_for_track(source, track, position, cancellation)?;
        arguments.extend(["-vf".into(), filter.into(), "-frames:v".into(), "1".into()]);
        run_ffmpeg(&arguments, cancellation)
    };
    match generate(position) {
        Err(PreviewError::NoFrame)
            if !position.is_zero() && MediaKind::from_path(source) == Some(MediaKind::Video) =>
        {
            let last =
                crate::decode::preview_last_video_time_for_track(source, track, position, &|| {
                    cancellation.is_some_and(Cancellation::is_cancelled)
                });
            check_cancelled(cancellation)?;
            let last = last?
                .filter(|last| *last < position)
                .ok_or(PreviewError::NoFrame)?;
            // CLI seek times have microsecond precision; rounding must not exclude the last frame.
            generate(last.saturating_sub(Duration::from_micros(1)))
        }
        result => result,
    }
}

fn run_ffmpeg(
    arguments: &[String],
    cancellation: Option<&Cancellation>,
) -> Result<Vec<u8>, PreviewError> {
    let executable = tool_path("ffmpeg.exe")?;
    let command = hidden_command(
        &executable,
        ["-hide_banner", "-loglevel", "error"]
            .into_iter()
            .map(String::from)
            .chain(arguments.iter().cloned())
            .chain([
                "-f".into(),
                "image2pipe".into(),
                "-vcodec".into(),
                "png".into(),
                "pipe:1".into(),
            ]),
    );
    let output = run_command(command, cancellation, "FFmpeg")?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(PreviewError::Generate(if message.is_empty() {
            format!("process exited with {}", output.status)
        } else {
            message
        }));
    }
    if output.stdout.is_empty() {
        return Err(PreviewError::NoFrame);
    }
    Ok(output.stdout)
}

fn hidden_command(
    executable: &Path,
    arguments: impl IntoIterator<Item = impl AsRef<std::ffi::OsStr>>,
) -> Command {
    let mut command = Command::new(executable);
    command.args(arguments);
    <Command as std::os::windows::process::CommandExt>::creation_flags(
        &mut command,
        CREATE_NO_WINDOW,
    );
    command
}

fn tool_path(name: &'static str) -> Result<PathBuf, PreviewError> {
    crate::media_tools::tool_path(name).map_err(|source| PreviewError::Start {
        program: name,
        source,
    })
}

#[cfg(test)]
fn preview_input_arguments(
    source: &Path,
    position: Duration,
    cancellation: Option<&Cancellation>,
) -> Result<Vec<String>, PreviewError> {
    preview_input_arguments_for_track(source, None, position, cancellation)
}

fn preview_input_arguments_for_track(
    source: &Path,
    track: Option<towavue_core::VideoTrackId>,
    position: Duration,
    cancellation: Option<&Cancellation>,
) -> Result<Vec<String>, PreviewError> {
    check_cancelled(cancellation)?;
    let is_image = MediaKind::from_path(source) == Some(MediaKind::Image);
    let (start, stream) = if is_image {
        (position, 0)
    } else {
        crate::decode::preview_input_for_track(
            source,
            track,
            ffmpeg_next::media::Type::Video,
            position,
            &|| cancellation.is_some_and(Cancellation::is_cancelled),
        )?
    };
    let mut arguments = Vec::new();
    // image2 can skip its only packet even when seeking to zero.
    if !is_image || !start.is_zero() {
        arguments.extend(["-ss".into(), format!("{:.6}", start.as_secs_f64())]);
    }
    arguments.extend([
        "-i".into(),
        source.display().to_string(),
        "-map".into(),
        format!("0:{stream}"),
    ]);
    if start < position {
        arguments.extend([
            "-ss".into(),
            format!("{:.6}", (position - start).as_secs_f64()),
        ]);
    }
    Ok(arguments)
}

fn check_cancelled(cancellation: Option<&Cancellation>) -> Result<(), PreviewError> {
    if cancellation.is_some_and(Cancellation::is_cancelled) {
        Err(PreviewError::Cancelled)
    } else {
        Ok(())
    }
}

fn run_command(
    mut command: Command,
    cancellation: Option<&Cancellation>,
    program: &'static str,
) -> Result<std::process::Output, PreviewError> {
    check_cancelled(cancellation)?;
    let output = match cancellation {
        Some(cancellation) => cancellation.output(command),
        None => command.output(),
    };
    check_cancelled(cancellation)?;
    output.map_err(|source| PreviewError::Start { program, source })
}

#[cfg(test)]
fn probed_duration(text: &str) -> Result<Duration, PreviewError> {
    let field = |prefix| text.lines().find_map(|line| line.strip_prefix(prefix));
    let mut seconds = field("duration=")
        .and_then(|value| value.parse::<f64>().ok())
        .ok_or(PreviewError::InvalidDuration)?;
    if field("format_name=").is_some_and(|name| {
        name.split(',')
            .any(|format| matches!(format, "matroska" | "webm"))
    }) {
        // The pinned Matroska demuxer exposes the segment end, not end minus start.
        if let Some(start) = field("start_time=").filter(|value| *value != "N/A") {
            seconds -= start
                .parse::<f64>()
                .map_err(|_| PreviewError::InvalidDuration)?;
        }
    }
    Duration::try_from_secs_f64(seconds).map_err(|_| PreviewError::InvalidDuration)
}

fn ready_preview_png(
    image: image::RgbaImage,
) -> Result<(Vec<u8>, Option<PreviewImage>), PreviewError> {
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png)?;
    let ready = PreviewImage {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw().into(),
    };
    #[cfg(test)]
    if REDECODE_MEDIA_PNG.get() {
        return Ok((png.into_inner(), None));
    }
    Ok((png.into_inner(), Some(ready)))
}

fn decode_png(bytes: &[u8]) -> Result<PreviewImage, image::ImageError> {
    let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?.into_rgba8();
    Ok(PreviewImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw().into(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview_memory_bounds_pixels_and_entries_and_keeps_recent_hits() {
        use super::*;

        let small = PreviewImage {
            width: 1,
            height: 1,
            rgba: vec![255; 4].into(),
        };
        let mut memory = PreviewMemory::default();
        for index in 0..64 {
            memory.insert(index.to_string(), small.clone());
        }
        assert_eq!(memory.bytes, 256);
        assert_eq!(memory.get("0"), Some(small.clone()));
        memory.insert("64".into(), small.clone());
        assert!(memory.get("1").is_none());
        assert!(memory.get("0").is_some());
        memory.insert("0".into(), small);
        assert_eq!(memory.bytes, 256);
        let large = PreviewImage {
            width: 1024,
            height: 1024,
            rgba: vec![127; 4 * 1024 * 1024].into(),
        };
        for index in 0..5 {
            memory.insert(format!("large-{index}"), large.clone());
        }
        assert_eq!(memory.entries.len(), 4);
        assert_eq!(memory.bytes, MEMORY_LIMIT_BYTES);
        assert!(memory.get("large-0").is_none());
        assert!(memory.get("large-1").is_some());
        memory.insert(
            "too-large".into(),
            PreviewImage {
                width: 4096,
                height: 2048,
                rgba: vec![0; 32 * 1024 * 1024].into(),
            },
        );
        assert_eq!(memory.bytes, MEMORY_LIMIT_BYTES);
        assert!(memory.get("too-large").is_none());
    }

    #[test]
    fn foreground_pixels_seed_shared_previews_without_decoding_again() {
        use super::*;
        use std::sync::mpsc;
        use std::time::Instant;

        let root =
            std::env::temp_dir().join(format!("towavue-shared-preview-{}", std::process::id()));
        fs::create_dir_all(&root).expect("owned fixture directory");
        let path = root.join("portrait.png");
        let pixels = image::RgbaImage::from_fn(600, 800, |x, y| {
            image::Rgba([x as u8, y as u8, 123, (x + y) as u8])
        });
        pixels.save(&path).expect("owned PNG");
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let (sent, ready) = mpsc::channel();
        let loader = crate::ImageLoader::new(cache.clone(), move || {
            let _ = sent.send(());
        })
        .expect("loader");
        let generation = loader.request(vec![path.clone()]);
        ready
            .recv_timeout(Duration::from_secs(5))
            .expect("foreground published");
        let loaded = loader.take_completed().expect("foreground image");
        assert_eq!(loaded.generation, generation);
        assert_eq!(
            loaded.images[0].1.as_ref().expect("decoded").frames[0].rgba,
            pixels.as_raw().as_slice()
        );
        let key = cache_key(&path, IMAGE_PREVIEW_VARIANT).expect("image key");
        let deadline = Instant::now() + Duration::from_secs(5);
        while cache.memory.lock().expect("memory").get(&key).is_none() {
            assert!(
                Instant::now() < deadline,
                "preview follows foreground publication"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let preview = cache
            .clone()
            .thumbnail_view(&path, MediaKind::Image)
            .expect("shared preview");
        assert_eq!((preview.image.width, preview.image.height), (120, 160));
        let loading = cache
            .cached_image(&path)
            .expect("metadata lookup")
            .expect("source-sized preview");
        assert_eq!(loading.source_size, (600, 800));
        assert_eq!(loading.image, preview.image);
        let expected = crate::image::thumbnail::reference(pixels);
        assert_eq!(preview.image.rgba.as_slice(), expected.as_raw());
        assert!(
            fs::read_dir(&cache.root)
                .expect("cache directory")
                .next()
                .is_none(),
            "no PNG encoding or companion process for seeded previews"
        );
        let cancellation = Cancellation::default();
        cancellation.cancel();
        assert!(matches!(
            cache
                .cancellable(cancellation)
                .thumbnail_view(&path, MediaKind::Image),
            Err(PreviewError::Cancelled)
        ));
        let rejected =
            PreviewCache::new(root.join("rejected-cache")).expect("separate empty cache");
        let checks = std::cell::Cell::new(0);
        let decoded = loaded.images[0].1.as_ref().expect("foreground pixels");
        rejected.remember_image(&path, decoded, &|| {
            checks.set(checks.get() + 1);
            checks.get() == 1
        });
        assert_eq!(
            checks.get(),
            2,
            "cancellation checked again before publication"
        );
        assert!(rejected.memory.lock().expect("memory").entries.is_empty());
        checks.set(0);
        rejected.remember_image(&path, decoded, &|| {
            checks.set(checks.get() + 1);
            if checks.get() == 2 {
                fs::write(&path, b"changed source")
                    .expect("change metadata during preview sampling");
            }
            true
        });
        assert!(rejected.memory.lock().expect("memory").entries.is_empty());
        fs::remove_dir(&rejected.root).expect("remove empty rejection cache");
        let changed = cache_key(&path, IMAGE_PREVIEW_VARIANT).expect("changed key");
        assert_ne!(key, changed);
        assert!(
            cache
                .cached_image(&path)
                .expect("changed file lookup")
                .is_none()
        );
        assert!(matches!(
            cache.load_or_generate(changed, || Err(PreviewError::NoFrame)),
            Err(PreviewError::NoFrame)
        ));
        drop(loader);
        fs::remove_file(&path).expect("remove owned source");
        assert!(matches!(
            cache.thumbnail_view(&path, MediaKind::Image),
            Err(PreviewError::Io(_))
        ));
        fs::remove_dir(&cache.root).expect("remove empty cache");
        fs::remove_dir(root).expect("remove empty fixture directory");
    }

    #[test]
    fn generated_preview_memory_is_shared_and_variants_do_not_collide() {
        use super::*;

        let root =
            std::env::temp_dir().join(format!("towavue-preview-memory-{}", std::process::id()));
        let cache = PreviewCache::new(root.clone()).expect("cache");
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 1, image::Rgba([12, 34, 56, 78]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("PNG bytes");
        let expected = cache
            .load_or_generate("first".into(), || Ok(png.into_inner()))
            .expect("generate preview");
        fs::remove_file(root.join("first.png"))
            .expect("remove owned disk entry to prove memory reuse");
        let shared = cache.cancellable(Cancellation::default());
        assert_eq!(
            shared
                .load_or_generate("first".into(), || panic!("must use shared pixels"))
                .expect("memory hit"),
            expected
        );
        assert!(matches!(
            shared.load_or_generate("other-variant".into(), || Err(PreviewError::NoFrame)),
            Err(PreviewError::NoFrame)
        ));
        fs::remove_file(root.join(PUBLICATION_LOCK)).expect("remove owned lock artifact");
        fs::remove_dir(root).expect("remove empty owned cache");
    }

    use std::time::{SystemTime, UNIX_EPOCH};

    use image::{ImageFormat, Rgb, RgbImage};

    use super::*;

    #[test]
    fn an_unavailable_cache_directory_does_not_block_preview_generation() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-cache-directory-{unique}"));
        fs::create_dir(&root).expect("isolated fixture directory");
        let cache_path = root.join("cache");
        fs::write(&cache_path, b"preserve this file").expect("cache path collision");
        let cache = PreviewCache::new(cache_path.clone()).expect("optional cache storage");
        let source = root.join("source.png");
        RgbImage::from_pixel(32, 16, Rgb([20, 40, 60]))
            .save_with_format(&source, ImageFormat::Png)
            .expect("source fixture");
        let source_bytes = fs::read(&source).expect("original source");
        let preview = cache
            .thumbnail_view(&source, MediaKind::Image)
            .expect("generate without disk cache");
        assert_eq!((preview.image.width, preview.image.height), (240, 120));
        assert_eq!(
            fs::read(&cache_path).expect("collision"),
            b"preserve this file"
        );
        assert_eq!(
            cache
                .cached_thumbnail_view(&source, MediaKind::Image)
                .expect("memory lookup")
                .expect("pixels survive disk failure")
                .image,
            preview.image
        );
        fs::remove_file(&cache_path).expect("remove own collision fixture");
        assert_eq!(
            cache
                .thumbnail_view(&source, MediaKind::Image)
                .expect("reuse memory after cache path is available")
                .image,
            preview.image
        );
        assert!(!cache_path.exists(), "a memory hit must not retry disk I/O");
        // A new cache (or a later eviction) can retry optional persistence.
        PreviewCache::new(cache_path.clone())
            .expect("available cache")
            .thumbnail_view(&source, MediaKind::Image)
            .expect("retry persistence");
        let key = cache_key(&source, IMAGE_PREVIEW_VARIANT).expect("cache key");
        assert!(cache_path.join(format!("{key}.png")).is_file());
        assert_eq!(fs::read(&source).expect("unchanged source"), source_bytes);
        fs::remove_dir_all(root).expect("remove isolated fixture");
    }

    #[test]
    fn a_busy_cache_file_does_not_discard_a_generated_preview() {
        use std::os::windows::fs::OpenOptionsExt;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-busy-cache-{unique}"));
        let cache = PreviewCache::new(root.clone()).expect("cache");
        let mut png = std::io::Cursor::new(Vec::new());
        RgbImage::from_pixel(2, 2, Rgb([24, 48, 96]))
            .write_to(&mut png, ImageFormat::Png)
            .expect("fixture PNG");
        let bytes = png.into_inner();
        let expected = decode_png(&bytes).expect("fixture pixels");
        let temporary = root.join("busy.png");
        fs::write(&temporary, b"held cache file").expect("temporary fixture");
        let lock = fs::OpenOptions::new()
            .read(true)
            // A failed replacement must preserve the existing cache file.
            .share_mode(1)
            .open(&temporary)
            .expect("deny replacement while permitting read");
        let result = cache.load_or_generate("busy".into(), || Ok(bytes.clone()));
        assert_eq!(
            result.expect("cache storage is optional after successful generation"),
            expected
        );
        assert_eq!(fs::read(&temporary).expect("held file"), b"held cache file");
        assert_eq!(
            cache
                .load_or_generate("busy".into(), || panic!(
                    "busy disk must not cause another decode"
                ))
                .expect("memory while disk is busy"),
            expected
        );
        drop(lock);
        fs::remove_file(&temporary).expect("release temporary fixture");
        assert_eq!(
            cache
                .load_or_generate("busy".into(), || panic!("reuse memory after lock release"))
                .expect("memory reuse"),
            expected
        );
        assert!(!temporary.exists(), "memory hit does not write the cache");
        let cache = PreviewCache::new(root.clone()).expect("fresh cache retries persistence");
        cache
            .load_or_generate("busy".into(), || Ok(bytes.clone()))
            .expect("retry storage");
        assert_eq!(
            cache
                .load_or_generate("busy".into(), || panic!("valid cache must be reused"))
                .expect("cache hit after retry"),
            expected
        );
        assert!(matches!(
            cache.load_or_generate("failed".into(), || Err(PreviewError::NoFrame)),
            Err(PreviewError::NoFrame)
        ));
        assert!(matches!(
            cache.load_or_generate("invalid".into(), || Ok(vec![0; 8])),
            Err(PreviewError::Decode(_))
        ));
        let cancellation = Cancellation::default();
        assert!(matches!(
            cache
                .cancellable(cancellation.clone())
                .load_or_generate("cancelled".into(), || {
                    cancellation.cancel();
                    Ok(bytes.clone())
                }),
            Err(PreviewError::Cancelled)
        ));
        assert!(!root.join("cancelled.png").exists());
        fs::remove_dir_all(root).expect("remove isolated cache fixture");
        assert_eq!(
            cache
                .load_or_generate("missing-root".into(), || Ok(bytes))
                .expect("a removed cache directory does not discard pixels"),
            expected
        );
        fs::remove_dir_all(&cache.root).expect("remove recreated cache fixture");
    }

    #[test]
    fn thumbnail_view_video_padding_is_transparent_without_erasing_black_content_or_reusing_v4() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-alpha-{unique}"));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        for size in ["128x64", "64x128", "120x80"] {
            let source = root.join(format!("black-{size}.mkv"));
            assert!(
                hidden_command(
                    &tool_path("ffmpeg.exe").expect("FFmpeg"),
                    [
                        "-v",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        &format!("color=black:s={size}:r=5:d=1"),
                        "-c:v",
                        "ffv1"
                    ]
                )
                .arg(&source)
                .status()
                .expect("black fixture")
                .success()
            );
            let old_key = cache_key(&source, "filmstrip-video-v4").expect("old key");
            cache
                .load_or_generate(old_key, || {
                    Ok(ready_preview_png(image::RgbaImage::from_pixel(
                        240,
                        160,
                        image::Rgba([0, 0, 0, 255]),
                    ))?
                    .0)
                })
                .expect("seed opaque legacy padding");
            let card = cache
                .thumbnail_view(&source, MediaKind::Video)
                .expect("card");
            let reference = decode_png(
                &frame_preview(
                    &source,
                    Duration::from_millis(100),
                    "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1,format=rgba",
                    None,
                )
                .expect("unpadded reference"),
            )
            .expect("reference pixels");
            let left = (240 - reference.width) / 2;
            let top = (160 - reference.height) / 2;
            for y in 0..160 {
                for x in 0..240 {
                    let actual = &card.image.rgba[((y * 240 + x) * 4) as usize..][..4];
                    if x >= left
                        && x < left + reference.width
                        && y >= top
                        && y < top + reference.height
                    {
                        let expected = &reference.rgba
                            [(((y - top) * reference.width + x - left) * 4) as usize..][..4];
                        assert_eq!(actual, expected, "source black is unchanged at {x},{y}");
                        assert_eq!(actual[3], 255);
                    } else {
                        assert_eq!(actual[3], 0, "only added padding is transparent at {x},{y}");
                    }
                }
            }
            assert_eq!(
                PreviewCache::new(root.join("cache"))
                    .expect("fresh cache")
                    .thumbnail_view(&source, MediaKind::Video)
                    .expect("persistent card")
                    .image,
                card.image
            );
        }
        fs::remove_dir_all(root).expect("remove owned fixtures");
    }

    #[test]
    fn video_previews_use_the_last_selected_frame_beyond_its_end() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-tail-{unique}"));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let source = root.join("tail.mp4");
        assert!(
            hidden_command(
                &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
                [
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "color=blue:s=160x96:r=5:d=12",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=s=160x96:r=5:d=1",
                    "-f",
                    "lavfi",
                    "-i",
                    "sine=sample_rate=48000:duration=12",
                    "-map",
                    "0:v",
                    "-map",
                    "1:v",
                    "-map",
                    "2:a",
                    "-c:v",
                    "h264_mf",
                    "-c:a",
                    "aac",
                    "-disposition:v:0",
                    "0",
                    "-disposition:v:1",
                    "default",
                ]
            )
            .arg(&source)
            .status()
            .expect("tail fixture")
            .success()
        );
        let last = cache
            .thumbnail(&source, Duration::from_millis(799), 160)
            .expect("last frame");
        for position in [Duration::from_secs(1), Duration::from_secs(10)] {
            let preview = cache
                .thumbnail(&source, position, 160)
                .expect("tail thumbnail");
            assert_eq!(preview, last);
            assert_eq!(
                cache
                    .thumbnail(&source, position, 160)
                    .expect("cached tail"),
                last
            );
        }
        let card = cache
            .thumbnail_view(&source, MediaKind::Video)
            .expect("tail thumbnail_view");
        assert_eq!((card.image.width, card.image.height), (240, 160));
        let mut args =
            preview_input_arguments(&source, Duration::from_millis(799), None).expect("input");
        args.extend([
            "-vf".into(),
            "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1,format=rgba,pad=240:160:(ow-iw)/2:(oh-ih)/2:color=black@0".into(),
            "-frames:v".into(),
            "1".into(),
        ]);
        assert_eq!(
            card.image,
            decode_png(&run_ffmpeg(&args, None).expect("reference card")).expect("PNG")
        );
        let cancellation = Cancellation::default();
        cancellation.cancel();
        assert!(matches!(
            cache
                .cancellable(cancellation)
                .thumbnail(&source, Duration::from_secs(11), 160),
            Err(PreviewError::Cancelled)
        ));
        let checks = std::sync::atomic::AtomicUsize::new(0);
        assert!(matches!(
            crate::decode::preview_last_video_time(&source, Duration::from_secs(10), &|| {
                checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 8
            }),
            Err(crate::DecodeError::ConsumerClosed)
        ));
        assert_eq!(checks.load(std::sync::atomic::Ordering::Relaxed), 9);
        fs::remove_dir_all(root).expect("remove preview fixture");
    }

    #[test]
    fn previews_use_the_playback_streams_not_the_first_streams() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-streams-{unique}"));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let source = root.join("streams.mkv");
        let status = hidden_command(
            &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
            [
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=red:s=320x240:r=10:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=160x96:r=10:d=1",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo:d=1",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:sample_rate=48000:duration=1",
                "-map",
                "0:v",
                "-map",
                "1:v",
                "-map",
                "2:a",
                "-map",
                "3:a",
                "-c:v",
                "h264_mf",
                "-c:a",
                "aac",
                "-disposition:v:0",
                "0",
                "-disposition:v:1",
                "default",
                "-disposition:a:0",
                "0",
                "-disposition:a:1",
                "default",
            ],
        )
        .arg(&source)
        .status()
        .expect("multistream fixture");
        assert!(status.success());
        let mut video_seen = false;
        let mut audible = false;
        crate::decode_file(&source, |output| {
            match output {
                crate::DecodeOutput::Video(frame) => {
                    assert_eq!((frame.width, frame.height), (160, 96));
                    video_seen = true;
                }
                crate::DecodeOutput::Audio(chunk) => {
                    audible |= chunk
                        .bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|bytes| f32::from_le_bytes(*bytes).abs() > 0.01);
                }
            }
            true
        })
        .expect("playback streams");
        assert!(video_seen && audible);
        let thumbnail = cache
            .thumbnail(&source, Duration::ZERO, 160)
            .expect("thumbnail");
        let card = cache
            .thumbnail_view(&source, MediaKind::Video)
            .expect("thumbnail_view");
        let cached = cache
            .cached_thumbnail_view(&source, MediaKind::Video)
            .expect("memory lookup")
            .expect("warm video");
        assert_eq!(cached.image, card.image);
        assert_eq!(cached.duration, card.duration);
        let waveform = cache.waveform(&source, 160, 96).expect("waveform");
        let blue = |image: &PreviewImage| {
            let center = ((image.height / 2 * image.width + image.width / 2) * 4) as usize;
            image.rgba[center] < 10 && image.rgba[center + 2] > 240
        };
        assert!(
            blue(&thumbnail),
            "thumbnail must match the blue playback stream"
        );
        assert_eq!((thumbnail.width, thumbnail.height), (160, 96));
        assert!(
            blue(&card.image),
            "thumbnail_view must match the blue playback stream"
        );
        assert!(
            waveform
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] != 0),
            "waveform must match the audible playback stream"
        );
        fs::remove_dir_all(root).expect("remove owned multistream fixture");
    }

    #[test]
    fn float_waveform_preserves_over_range_peaks_through_cache_and_thumbnail() {
        let root = std::env::temp_dir().join(format!(
            "towavue-float-waveform-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let source = root.join("steps.wav");
        let status = hidden_command(
            &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
            [
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                r"aevalsrc=if(lt(t\,0.5)\,1.25\,-1.5)|0:s=48000:d=1",
                "-c:a",
                "pcm_f32le",
            ],
        )
        .arg(&source)
        .status()
        .expect("float fixture");
        assert!(status.success());
        let get = |cache: &PreviewCache| {
            cache
                .waveform_overview(&source, false, None, 640, 96)
                .expect("overview")
        };
        let overview = get(&cache);
        assert_eq!((overview.1[100], overview.1[500]), (1.25, 1.5));
        assert_eq!(
            overview,
            get(&PreviewCache::new(root.join("cache")).expect("restart"))
        );
        let thumbnail = cache
            .thumbnail_view(&source, MediaKind::Audio)
            .expect("audio thumbnail")
            .image;
        for image in [&overview.0, &thumbnail] {
            let bar = |x: u32| {
                (0..image.height)
                    .filter(|&y| image.rgba[((y * image.width + x) * 4 + 3) as usize] != 0)
                    .count()
            };
            assert_eq!(
                bar(image.width / 4),
                (image.height as f32 * 1.25 / 1.575).round() as usize
            );
            assert_eq!(
                bar(image.width * 3 / 4),
                (image.height as f32 * 1.5 / 1.575).round() as usize
            );
        }
        fs::remove_dir_all(root).expect("remove float fixture");
    }

    #[test]
    fn streaming_waveform_matches_showwavespic_with_bounded_column_error() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-stream-waveform-{unique}"));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        for (duration, width) in [("1.37", 127), ("61.37", 127)] {
            let source = root.join(format!("{duration}.wav"));
            let status = hidden_command(
                &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
                ["-v", "error", "-f", "lavfi", "-i"],
            )
            .arg(format!(
                "aevalsrc=0.7*sin(2*PI*440*t)*(0.5+0.5*sin(2*PI*0.37*t)):s=44100:d={duration}"
            ))
            .args(["-ac", "2", "-c:a", "pcm_s16le"])
            .arg(&source)
            .status()
            .expect("audio fixture");
            assert!(status.success());
            let filter =
                format!("pan=mono|c0=c0,showwavespic=s={width}x96:colors=white:filter=peak");
            let reference = run_ffmpeg(
                &[
                    "-i".into(),
                    source.display().to_string(),
                    "-filter_complex".into(),
                    filter,
                    "-frames:v".into(),
                    "1".into(),
                ],
                None,
            )
            .expect("reference waveform");
            let reference = decode_png(&reference).expect("reference PNG");
            let actual = cache
                .waveform(&source, width, 96)
                .expect("streaming waveform");
            assert_eq!((actual.width, actual.height), (width, 96));
            for x in 0..width as usize {
                let bar = |image: &PreviewImage| {
                    (0..96)
                        .filter(|y| image.rgba[(y * width as usize + x) * 4 + 3] != 0)
                        .count()
                };
                assert!(
                    bar(&actual).abs_diff((bar(&reference) as f32 / 1.2).round() as usize) <= 1,
                    "duration {duration}, column {x}"
                );
            }
            assert_eq!(
                cache.waveform(&source, width, 96).expect("cache hit"),
                actual
            );
        }
        fs::remove_dir_all(root).expect("remove owned waveform fixtures");
    }

    #[test]
    fn cancelled_previews_stop_before_file_access_or_process_start() {
        let cancellation = Cancellation::default();
        cancellation.cancel();
        let cache = PreviewCache {
            in_flight: Arc::default(),
            spare_only: false,
            transient: false,
            root: PathBuf::from("must-not-create-cache"),
            cancellation: Some(cancellation),
            memory: Arc::default(),
        };
        let missing = Path::new("must-not-open-media.mp4");
        assert!(matches!(
            cache.duration(missing),
            Err(PreviewError::Cancelled)
        ));
        assert!(matches!(
            cache.thumbnail(missing, Duration::from_secs(1), 240),
            Err(PreviewError::Cancelled)
        ));
        assert!(matches!(
            cache.waveform(missing, 640, 96),
            Err(PreviewError::Cancelled)
        ));
        assert!(matches!(
            cache.thumbnail_view(missing, MediaKind::Video),
            Err(PreviewError::Cancelled)
        ));
    }

    #[test]
    fn duration_metadata_rejects_invalid_and_unrepresentable_values() {
        for text in [
            "",
            "duration=N/A",
            "duration=NaN",
            "duration=inf",
            "duration=-1",
            "duration=1e100",
            "format_name=matroska,webm\nstart_time=3\nduration=2",
            "format_name=matroska,webm\nstart_time=NaN\nduration=2",
        ] {
            assert!(probed_duration(text).is_err(), "{text}");
        }
        for text in [
            "format_name=matroska,webm\nstart_time=5\nduration=7",
            "format_name=matroska,webm\nstart_time=N/A\nduration=2",
            "format_name=mpegts\nstart_time=11.4\nduration=2",
            "format_name=mov,mp4,m4a,3gp,3g2,mj2\nstart_time=5\nduration=2",
        ] {
            assert_eq!(
                probed_duration(text).expect("valid duration"),
                Duration::from_secs(2)
            );
        }
    }

    #[test]
    fn duration_is_relative_to_input_origin_for_mkv_mp4_and_ts() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-origin-duration-{unique}"));
        let cache = PreviewCache::new(root.join("cache")).expect("cache");
        let source =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
        for extension in ["mkv", "mp4", "ts"] {
            let mut durations = Vec::new();
            for offset in ["0", "5"] {
                let target = root.join(format!("offset-{offset}.{extension}"));
                let output = hidden_command(
                    &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
                    ["-v", "error", "-i"],
                )
                .arg(&source)
                .args(["-map", "0", "-c", "copy", "-output_ts_offset", offset])
                .arg(&target)
                .output()
                .expect("remux timestamp fixture");
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                let duration = cache.duration(&target).expect("normalized duration");
                assert_eq!(
                    cache.probe_duration_cli(&target).expect("CLI duration"),
                    duration
                );
                durations.push(duration);
            }
            // MP4's zero-origin edit list can discard one 1,024-sample AAC priming packet.
            assert!(
                durations[0].abs_diff(durations[1]) < Duration::from_millis(22),
                "{extension}: {durations:?}"
            );
            assert!((2.0..2.1).contains(&durations[1].as_secs_f64()));
        }
        fs::remove_dir_all(root).expect("remove owned duration fixtures");
    }

    #[test]
    fn thumbnail_is_generated_and_reused_from_disk() {
        use std::os::windows::fs::OpenOptionsExt;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-preview-{unique}"));
        let source = root.join("source.png");
        fs::create_dir_all(&root).expect("create preview fixture directory");
        RgbImage::from_pixel(32, 16, Rgb([20, 40, 60]))
            .save_with_format(&source, ImageFormat::Png)
            .expect("write preview fixture");
        let cache = PreviewCache::new(root.join("cache")).expect("create cache");

        let generated = cache
            .thumbnail(&source, Duration::ZERO, 16)
            .expect("generate thumbnail");
        let cached = PreviewCache::new(cache.root.clone())
            .expect("fresh memory cache")
            .thumbnail(&source, Duration::ZERO, 16)
            .expect("read cached thumbnail");

        assert_eq!(generated, cached);
        assert_eq!((generated.width, generated.height), (16, 8));
        cache
            .load_or_generate(cache_key(&source, "filmstrip-v3").expect("old key"), || {
                frame_preview(&source, Duration::ZERO,
                    "scale=240:160:force_original_aspect_ratio=decrease:reset_sar=1,pad=240:160:(ow-iw)/2:(oh-ih)/2", None)
            })
            .expect("seed legacy padded cache");
        let key = cache_key(&source, IMAGE_PREVIEW_VARIANT).expect("card key");
        let temporary = cache.root.join(format!("{key}.png"));
        fs::write(&temporary, b"held cache file").expect("temporary fixture");
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&temporary)
            .expect("deny cache writes and deletion");
        let card = cache
            .thumbnail_view(&source, MediaKind::Image)
            .expect("generated landscape card despite cache contention");
        assert_eq!(fs::read(&temporary).expect("held file"), b"held cache file");
        drop(lock);
        fs::remove_file(temporary).expect("release cache file");
        assert_eq!((card.image.width, card.image.height), (240, 120));
        assert!(card.duration.is_none());
        assert_eq!(
            card.image,
            cache
                .thumbnail_view(&source, MediaKind::Image)
                .expect("cache card after releasing contention")
                .image
        );
        assert_eq!(
            cache
                .cached_image(&source)
                .expect("known thumbnail")
                .expect("direct thumbnail includes source dimensions")
                .source_size,
            (32, 16)
        );
        let decoded = crate::decode_image(&source).expect("original dimensions");
        cache.remember_image(&source, &decoded, &|| true);
        let upgraded = cache
            .cached_image(&source)
            .expect("lookup")
            .expect("upgraded source size");
        assert_eq!(upgraded.source_size, (32, 16));
        assert_eq!(
            upgraded.image, card.image,
            "reuse existing thumbnail pixels when adding dimensions"
        );
        assert!(
            card.image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[0] > 10 && pixel[3] == 255),
            "image card must not contain black padding"
        );
        RgbImage::from_pixel(16, 1024, Rgb([200, 30, 10]))
            .save_with_format(&source, ImageFormat::Png)
            .expect("replace with portrait");
        let portrait = cache
            .thumbnail_view(&source, MediaKind::Image)
            .expect("portrait card");
        assert_eq!((portrait.image.width, portrait.image.height), (3, 160));
        assert_ne!(
            card.image, portrait.image,
            "changed metadata invalidates disk preview"
        );
        assert_eq!(&portrait.image.rgba[..4], &[200, 30, 10, 255]);
        fs::remove_dir_all(root).expect("remove preview fixture");
    }

    #[test]
    fn waveform_and_duration_are_generated_for_audio() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-waveform-{unique}"));
        let source = root.join("source.wav");
        fs::create_dir_all(&root).expect("create waveform fixture directory");
        let status = hidden_command(
            &tool_path("ffmpeg.exe").expect("fixed FFmpeg"),
            [
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.25",
                &source.display().to_string(),
            ],
        )
        .status()
        .expect("start FFmpeg fixture generation");
        assert!(status.success(), "generate waveform fixture");
        let cache = PreviewCache::new(root.join("cache")).expect("create cache");

        let waveform = cache.waveform(&source, 128, 32).expect("generate waveform");
        let duration = cache.duration(&source).expect("probe duration");

        assert_eq!((waveform.width, waveform.height), (128, 32));
        assert!(duration >= Duration::from_millis(200));
        let card = cache
            .thumbnail_view(&source, MediaKind::Audio)
            .expect("audio card");
        let cached = cache
            .cached_thumbnail_view(&source, MediaKind::Audio)
            .expect("memory lookup")
            .expect("warm audio");
        assert_eq!(cached.image, card.image);
        assert_eq!(cached.duration, card.duration);
        assert_eq!((card.image.width, card.image.height), (240, 160));
        assert_eq!(card.duration, Some(duration));
        fs::remove_dir_all(root).expect("remove waveform fixture");
    }

    #[test]
    fn adjacent_helpers_work_without_development_paths_and_never_mix_locations() {
        const CHILD: &str = "TOWAVUE_ADJACENT_HELPER_FIXTURE";
        if let Some(mode) = std::env::var_os(CHILD) {
            let executable = std::env::current_exe().expect("child executable");
            let directory = executable.parent().expect("child directory");
            let cache =
                PreviewCache::new(directory.join(format!("cache-{}", mode.to_string_lossy())))
                    .expect("isolated preview cache");
            let source =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
            assert!(
                cache
                    .duration(&source)
                    .expect("native duration without helpers")
                    > Duration::ZERO
            );
            if mode == "missing-probe" {
                assert!(
                    cache.probe_duration_cli(&source).is_err(),
                    "must not use development FFprobe"
                );
                return;
            }
            let target = directory.join(format!("export-{}.mp4", mode.to_string_lossy()));
            let request = crate::ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind: MediaKind::Video,
                operations: Vec::new(),
                hardware_encode: false,
                video_track: None,
            };
            if mode == "missing-both" {
                assert!(
                    cache.probe_duration_cli(&source).is_err(),
                    "must not use PATH FFprobe"
                );
                assert!(tool_path("ffmpeg.exe").is_err(), "must not use PATH FFmpeg");
                let waveform = cache
                    .waveform(&source, 64, 16)
                    .expect("native waveform without helpers");
                assert_eq!((waveform.width, waveform.height), (64, 16));
                fs::write(&target, b"existing user output").expect("existing target");
                assert!(
                    crate::export_media(&request).is_err(),
                    "export must not use PATH FFmpeg"
                );
                assert_eq!(
                    fs::read(&target).expect("preserved target"),
                    b"existing user output"
                );
                return;
            }
            assert!(cache.probe_duration_cli(&source).expect("adjacent FFprobe") > Duration::ZERO);
            assert!(
                cache
                    .thumbnail(&source, Duration::ZERO, 64)
                    .expect("adjacent thumbnail")
                    .width
                    > 0
            );
            let waveform = cache.waveform(&source, 64, 16).expect("adjacent waveform");
            assert_eq!((waveform.width, waveform.height), (64, 16));
            crate::export_media(&request).expect("adjacent export");
            crate::decode_file(&target, |_| true).expect("reopen exported media");
            return;
        }

        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("towavue-adjacent-{unique}"));
        let application = root.join("日本語 viewer & tools");
        let unrelated = root.join("unrelated working directory");
        let decoy = root.join("other FFmpeg");
        fs::create_dir_all(&application).expect("application directory");
        fs::create_dir_all(&unrelated).expect("unrelated directory");
        fs::create_dir_all(decoy.join("bin")).expect("decoy directory");
        for name in ["ffmpeg.exe", "ffprobe.exe"] {
            fs::write(decoy.join("bin").join(name), b"not an executable").expect("decoy helper");
        }
        let development = PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"));
        for entry in fs::read_dir(development.join("bin")).expect("runtime directory") {
            let entry = entry.expect("runtime file");
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"))
                || entry.file_name() == "ffmpeg.exe"
                || entry.file_name() == "ffprobe.exe"
            {
                fs::copy(&path, application.join(entry.file_name()))
                    .expect("isolated runtime copy");
            }
        }
        let executable = application.join("towavue-helper-fixture.exe");
        fs::copy(
            std::env::current_exe().expect("test executable"),
            &executable,
        )
        .expect("child copy");
        let system =
            PathBuf::from(std::env::var_os("SystemRoot").expect("Windows root")).join("System32");
        for mode in [
            "no-environment",
            "conflicting-environment",
            "missing-probe",
            "missing-both",
        ] {
            if mode == "missing-probe" {
                fs::rename(
                    application.join("ffprobe.exe"),
                    root.join("saved-ffprobe.exe"),
                )
                .expect("remove probe from fixture");
            } else if mode == "missing-both" {
                fs::rename(
                    application.join("ffmpeg.exe"),
                    root.join("saved-ffmpeg.exe"),
                )
                .expect("remove encoder from fixture");
            }
            let mut command = Command::new(&executable);
            command.args(["--exact", "preview::tests::adjacent_helpers_work_without_development_paths_and_never_mix_locations", "--nocapture"])
                .current_dir(&unrelated).env(CHILD, mode).env_remove("FFMPEG_DIR").env("PATH", &system);
            match mode {
                "conflicting-environment" => {
                    command.env("FFMPEG_DIR", &decoy);
                }
                "missing-probe" => {
                    command.env("FFMPEG_DIR", &development);
                }
                "missing-both" => {
                    command.env(
                        "PATH",
                        std::env::join_paths([development.join("bin"), system.clone()])
                            .expect("child PATH"),
                    );
                }
                _ => {}
            }
            <Command as std::os::windows::process::CommandExt>::creation_flags(
                &mut command,
                CREATE_NO_WINDOW,
            );
            let output = command.output().expect("start isolated helper fixture");
            assert!(
                output.status.success(),
                "{mode}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        fs::remove_dir_all(root).expect("remove isolated helper fixture");
    }
}

#[cfg(test)]
#[path = "video_track_tests.rs"]
mod video_track_tests;
