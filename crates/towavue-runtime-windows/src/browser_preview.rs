//! Gallery/ThumbnailView persistence, independent of seek and foreground image caches.
use super::*;
use std::cell::RefCell;

const PUBLICATION_BATCH: usize = 8;
const DISK_LIMIT: u64 = 256 * 1024 * 1024;
const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
const PIXEL_LIMIT: usize = 1024 * 1024 * 4;
const HEADER: usize = 32;
const MASK_MAGIC: &[u8; 8] = b"TOWABR03";
const RGB_MAGIC: &[u8; 8] = b"TOWABR02";
const MAGIC: &[u8; 8] = b"TOWABR01";

#[derive(Clone)]
pub(crate) struct BrowserKeys {
    browser: String,
    shared: String,
}

pub(crate) struct BrowserCache {
    source: PreviewCache,
    root: PathBuf,
    memory: RefCell<VecDeque<(String, MediaPreview)>>,
    deferred: bool,
    pending: RefCell<Vec<PendingPublication>>,
}

struct PendingPublication {
    path: PathBuf,
    key: String,
    preview: MediaPreview,
    cancellation: Cancellation,
    image: Option<ImagePublication>,
}

fn browser_variant(path: &Path) -> &'static str {
    if MediaKind::from_path(path) == Some(MediaKind::Audio) {
        thumbnail_view_variant(MediaKind::Audio)
    } else {
        "browser-v1"
    }
}

impl BrowserCache {
    pub(crate) fn new(source: PreviewCache) -> Self {
        Self {
            root: source.root.join("browser-v1"),
            source,
            memory: RefCell::default(),
            deferred: false,
            pending: RefCell::default(),
        }
    }

    pub(crate) fn deferred(mut self) -> Self {
        self.deferred = true;
        self
    }

    pub(crate) fn flush_if_full(&self) {
        if self.pending.borrow().len() >= PUBLICATION_BATCH {
            self.flush();
        }
    }

    pub(crate) fn flush(&self) {
        let batch = std::mem::take(&mut *self.pending.borrow_mut());
        let records: Vec<_> = batch
            .into_iter()
            .filter_map(|mut entry| {
                if !self.current(&entry) {
                    return None;
                }
                if let Some(image) = entry.image.take() {
                    self.source
                        .cancellable(entry.cancellation.clone())
                        .publish_browser_image(&entry.path, image);
                }
                let bytes = encode(&entry.preview)?;
                Some((entry, bytes))
            })
            .collect();
        if records.is_empty() {
            return;
        }
        // All cooperating processes finish publication and quota maintenance
        // under the same lock. Neither decoding nor shared PNG work holds it.
        let Some(_lock) = self.publication_lock() else {
            return;
        };
        for (entry, bytes) in records {
            if self.current(&entry) {
                self.write_record(&entry.key, &bytes);
            }
        }
        self.prune(DISK_LIMIT);
    }

    fn current(&self, entry: &PendingPublication) -> bool {
        !entry.cancellation.is_cancelled() && self.key(&entry.path).as_deref() == Some(&entry.key)
    }

    fn persist(
        &self,
        path: &Path,
        key: &str,
        preview: &MediaPreview,
        cancellation: &Cancellation,
        image: Option<ImagePublication>,
    ) {
        let pending = PendingPublication {
            path: path.to_owned(),
            key: key.to_owned(),
            preview: preview.clone(),
            cancellation: cancellation.clone(),
            image,
        };
        self.pending.borrow_mut().push(pending);
        if !self.deferred {
            self.flush();
        }
    }

    pub(crate) fn key(&self, path: &Path) -> Option<String> {
        cache_key(path, browser_variant(path)).ok()
    }

    pub(crate) fn memory(&self, key: &str) -> Option<MediaPreview> {
        let mut memory = self.memory.borrow_mut();
        let index = memory.iter().position(|(stored, _)| stored == key)?;
        let entry = memory.remove(index)?;
        let preview = entry.1.clone();
        memory.push_back(entry);
        Some(preview)
    }

    fn remember(&self, key: String, preview: &MediaPreview) {
        let mut memory = self.memory.borrow_mut();
        memory.retain(|(stored, _)| stored != &key);
        let mut bytes = memory
            .iter()
            .map(|(_, p)| p.image.rgba.len())
            .sum::<usize>();
        while memory.len() >= 256 || bytes + preview.image.rgba.len() > MEMORY_LIMIT {
            let Some((_, old)) = memory.pop_front() else {
                return;
            };
            bytes -= old.image.rgba.len();
        }
        memory.push_back((key, preview.clone()));
    }

    pub(crate) fn disk(
        &self,
        path: &Path,
        key: &str,
        cancellation: &Cancellation,
    ) -> Option<MediaPreview> {
        if cancellation.is_cancelled() {
            return None;
        }
        // Exact lookup: cache hits never enumerate the cache or open a media decoder.
        let file = fs::File::open(self.root.join(format!("{key}.rgba"))).ok()?;
        let mut bytes = Vec::new();
        file.take((HEADER + PIXEL_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let preview = decode(&bytes)?;
        if cancellation.is_cancelled() || self.key(path).as_deref() != Some(key) {
            return None;
        }
        self.remember(key.to_owned(), &preview);
        Some(preview)
    }

    pub(crate) fn probe_memory(
        &self,
        path: &Path,
        kind: MediaKind,
        cancellation: &Cancellation,
        keys: &mut Option<BrowserKeys>,
    ) -> Option<MediaPreview> {
        let identity = source_identity(path).ok()?;
        let browser = variant_key(path, &identity, browser_variant(path));
        if let Some(hit) = self.memory(&browser) {
            return Some(hit);
        }
        let shared = variant_key(path, &identity, thumbnail_view_variant(kind));
        let hit = self.source.memory_preview(path, kind, &identity, &shared);
        if let Some(hit) = hit {
            return self.import(path, &browser, hit, cancellation);
        }
        *keys = Some(BrowserKeys { browser, shared });
        None
    }

    fn import(
        &self,
        path: &Path,
        key: &str,
        preview: MediaPreview,
        cancellation: &Cancellation,
    ) -> Option<MediaPreview> {
        if cancellation.is_cancelled() || self.key(path).as_deref() != Some(key) {
            return None;
        }
        self.remember(key.to_owned(), &preview);
        self.persist(path, key, &preview, cancellation, None);
        Some(preview)
    }

    pub(crate) fn probe_disk(
        &self,
        path: &Path,
        kind: MediaKind,
        keys: &BrowserKeys,
        cancellation: &Cancellation,
    ) -> Option<MediaPreview> {
        if let Some(hit) = self.disk(path, &keys.browser, cancellation) {
            return Some(hit);
        }
        // Import legacy PNGs only after a browser miss. Both readers recheck
        // source identity on hits, and generation always starts with fresh keys.
        if kind != MediaKind::Image || cancellation.is_cancelled() {
            return None;
        }
        let image = self
            .source
            .cancellable(cancellation.clone())
            .read_cached_image(path, &keys.shared)
            .ok()??;
        self.import(
            path,
            &keys.browser,
            MediaPreview {
                image: image.image,
                duration: None,
            },
            cancellation,
        )
    }

    pub(crate) fn generate(
        &self,
        path: &Path,
        kind: MediaKind,
        cancellation: &Cancellation,
    ) -> Result<MediaPreview, String> {
        if cancellation.is_cancelled() {
            return Err("Preview request was cancelled".into());
        }
        let key = self.key(path).ok_or("Could not identify preview source")?;
        if let Some(preview) = self
            .memory(&key)
            .or_else(|| self.disk(path, &key, cancellation))
        {
            return Ok(preview);
        }
        let source = self.source.cancellable(cancellation.clone());
        let (preview, image) = if kind == MediaKind::Image {
            source.browser_image(path)
        } else {
            source
                .thumbnail_view(path, kind)
                .map(|preview| (preview, None))
        }
        .map_err(|error| error.to_string())?;
        if cancellation.is_cancelled() || self.key(path).as_deref() != Some(&key) {
            return Err("Preview source changed or request was cancelled".into());
        }
        self.remember(key.clone(), &preview);
        // Persistence is optional and never holds a cache lock during generation.
        self.persist(path, &key, &preview, cancellation, image);
        Ok(preview)
    }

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

    fn write_record(&self, key: &str, bytes: &[u8]) {
        let temporary = self.root.join(format!(
            "{key}.{}.{}.tmp",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        let path = self.root.join(format!("{key}.rgba"));
        if fs::write(&temporary, bytes)
            .and_then(|()| fs::rename(&temporary, &path))
            .is_err()
        {
            let _ = fs::remove_file(temporary);
        }
    }

    // Caller holds the publication lock. Maintenance never runs on a cache hit.
    fn prune(&self, limit: u64) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        let mut entries: Vec<_> = entries
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .path()
                    .extension()
                    .is_some_and(|ext| ext == "rgba" || ext == "tmp")
            })
            .filter_map(|entry| {
                let metadata = entry.metadata().ok()?;
                metadata.is_file().then(|| {
                    (
                        entry.path(),
                        metadata.len(),
                        metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    )
                })
            })
            .collect();
        let mut size: u64 = entries.iter().map(|entry| entry.1).sum();
        if size <= limit {
            return;
        }
        entries.sort_by_key(|entry| entry.2);
        for (path, bytes, _) in entries {
            if size <= limit {
                break;
            }
            if fs::remove_file(path).is_ok() {
                size = size.saturating_sub(bytes);
            }
        }
    }
}

fn checksum(bytes: &[u8]) -> u64 {
    let mut hash = DefaultHasher::new();
    bytes[..24].hash(&mut hash);
    bytes[HEADER..].hash(&mut hash);
    hash.finish()
}

#[derive(Clone, Copy)]
enum PixelStorage {
    Rgba,
    Rgb,
    WaveformMask,
}

impl PixelStorage {
    fn for_pixels(rgba: &[u8]) -> Self {
        if rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0; 4] || *p == [255; 4])
        {
            Self::WaveformMask
        } else if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255) {
            Self::Rgb
        } else {
            Self::Rgba
        }
    }

    fn magic(self) -> &'static [u8; 8] {
        match self {
            Self::Rgba => MAGIC,
            Self::Rgb => RGB_MAGIC,
            Self::WaveformMask => MASK_MAGIC,
        }
    }

    fn payload_size(self, pixels: usize) -> usize {
        match self {
            Self::Rgba => pixels * 4,
            Self::Rgb => pixels * 3,
            Self::WaveformMask => pixels.div_ceil(8),
        }
    }
}

fn encode(preview: &MediaPreview) -> Option<Vec<u8>> {
    let image = &preview.image;
    let size = image.width.checked_mul(image.height)?.checked_mul(4)? as usize;
    if size == 0
        || image.width > 1024
        || image.height > 1024
        || size > PIXEL_LIMIT
        || image.rgba.len() != size
    {
        return None;
    }
    let storage = PixelStorage::for_pixels(&image.rgba);
    let mut bytes = Vec::with_capacity(HEADER + storage.payload_size(size / 4));
    bytes.extend_from_slice(storage.magic());
    bytes.extend_from_slice(&image.width.to_le_bytes());
    bytes.extend_from_slice(&image.height.to_le_bytes());
    let duration = preview
        .duration
        .map(|value| u64::try_from(value.as_micros()).unwrap_or(u64::MAX - 1))
        .unwrap_or(u64::MAX);
    bytes.extend_from_slice(&duration.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    match storage {
        PixelStorage::Rgba => bytes.extend_from_slice(&image.rgba),
        PixelStorage::Rgb => {
            bytes.resize(HEADER + storage.payload_size(size / 4), 0);
            for (rgb, rgba) in bytes[HEADER..]
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(image.rgba.as_chunks::<4>().0)
            {
                rgb.copy_from_slice(&rgba[..3]);
            }
        }
        PixelStorage::WaveformMask => {
            for group in image.rgba.chunks(8 * 4) {
                let mut bits = 0;
                for (index, pixel) in group.as_chunks::<4>().0.iter().enumerate() {
                    bits |= (pixel[0] & 1) << index;
                }
                bytes.push(bits);
            }
        }
    }
    let sum = checksum(&bytes);
    bytes[24..32].copy_from_slice(&sum.to_le_bytes());
    Some(bytes)
}

fn decode(bytes: &[u8]) -> Option<MediaPreview> {
    if bytes.len() < HEADER || bytes.len() > HEADER + PIXEL_LIMIT {
        return None;
    }
    let width = u32::from_le_bytes(bytes[8..12].try_into().ok()?);
    let height = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
    let size = width.checked_mul(height)?.checked_mul(4)? as usize;
    let payload = &bytes[HEADER..];
    let magic: &[u8; 8] = bytes[..8].try_into().ok()?;
    let storage = match magic {
        MAGIC => PixelStorage::Rgba,
        RGB_MAGIC => PixelStorage::Rgb,
        MASK_MAGIC => PixelStorage::WaveformMask,
        _ => return None,
    };
    if size == 0 || width > 1024 || height > 1024 || storage.payload_size(size / 4) != payload.len()
    {
        return None;
    }
    let duration = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let expected = u64::from_le_bytes(bytes[24..32].try_into().ok()?);
    if checksum(bytes) != expected {
        return None;
    }
    let rgba = match storage {
        PixelStorage::Rgba => payload.to_vec(),
        PixelStorage::Rgb => {
            let mut pixels = vec![255; size];
            for (rgba, rgb) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(payload.as_chunks::<3>().0)
            {
                rgba[..3].copy_from_slice(rgb);
            }
            pixels
        }
        PixelStorage::WaveformMask => {
            let mut pixels = vec![0; size];
            for (&bits, group) in payload.iter().zip(pixels.chunks_mut(8 * 4)) {
                for (index, pixel) in group.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    pixel.fill(0u8.wrapping_sub((bits >> index) & 1));
                }
            }
            pixels
        }
    };
    Some(MediaPreview {
        image: PreviewImage {
            width,
            height,
            rgba: rgba.into(),
        },
        duration: (duration != u64::MAX).then(|| Duration::from_micros(duration)),
    })
}

#[cfg(test)]
#[path = "browser_preview_timing.rs"]
mod timing;

#[cfg(test)]
mod tests {
    use super::*;

    impl BrowserCache {
        fn store(&self, key: &str, preview: &MediaPreview) {
            let _lock = self.publication_lock().expect("fixture publication lock");
            self.write_record(key, &encode(preview).expect("fixture pixels"));
        }
    }

    #[test]
    fn browser_pixels_match_shared_generation_and_persist_after_publication() {
        let root = std::env::temp_dir().join(format!(
            "towavue-browser-pixels-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("fixture");
        let pixels = image::RgbaImage::from_fn(311, 187, |x, y| {
            image::Rgba([
                x as u8,
                y as u8,
                (x ^ y) as u8,
                if x % 5 == 0 { 0 } else { 255 },
            ])
        });
        for (index, format) in [
            image::ImageFormat::Png,
            image::ImageFormat::Jpeg,
            image::ImageFormat::Bmp,
            image::ImageFormat::Gif,
            image::ImageFormat::WebP,
            image::ImageFormat::Tiff,
        ]
        .into_iter()
        .enumerate()
        {
            for mislabeled in [false, true] {
                let extension = if mislabeled {
                    "data"
                } else {
                    format.extensions_str()[0]
                };
                let path = root.join(format!("{index}-{mislabeled}.{extension}"));
                let image = image::DynamicImage::ImageRgba8(pixels.clone());
                let image = if format == image::ImageFormat::Jpeg {
                    image::DynamicImage::ImageRgb8(image.into_rgb8())
                } else {
                    image
                };
                image.save_with_format(&path, format).expect("source");
                let legacy = PreviewCache::new(root.join(format!("old-{index}-{mislabeled}")))
                    .expect("old cache");
                let expected = legacy
                    .thumbnail_view(&path, MediaKind::Image)
                    .expect("reference pixels");
                let source = PreviewCache::new(root.join(format!("new-{index}-{mislabeled}")))
                    .expect("new cache");
                let browser = BrowserCache::new(source.clone()).deferred();
                let actual = browser
                    .generate(&path, MediaKind::Image, &Cancellation::default())
                    .expect("browser pixels");
                assert_eq!(actual.image, expected.image, "{format:?}/{mislabeled}");
                let key = browser.key(&path).expect("key");
                let record = browser.root.join(format!("{key}.rgba"));
                assert!(!record.exists(), "pixels are returned before disk work");
                assert!(Arc::ptr_eq(
                    &actual.image.rgba,
                    &browser.memory(&key).expect("published memory").image.rgba
                ));
                assert!(
                    !source
                        .root
                        .join(format!(
                            "{}.png",
                            cache_key(&path, IMAGE_PREVIEW_VARIANT).expect("test fixture")
                        ))
                        .exists(),
                    "no PNG encoding before pixel publication"
                );
                browser.flush();
                assert!(record.is_file());
                if format != image::ImageFormat::Bmp
                    && !(format == image::ImageFormat::Jpeg && mislabeled)
                {
                    let fresh_shared =
                        PreviewCache::new(source.root.clone()).expect("shared cache restart");
                    assert_eq!(
                        fresh_shared
                            .cached_image(&path)
                            .expect("shared read")
                            .expect("shared pixels")
                            .image,
                        expected.image
                    );
                }
                let fresh =
                    BrowserCache::new(PreviewCache::new(source.root.clone()).expect("restart"));
                assert_eq!(
                    fresh
                        .disk(&path, &key, &Cancellation::default())
                        .expect("test fixture")
                        .image,
                    expected.image
                );
            }
        }
        fs::remove_dir_all(root).expect("remove owned fixture");
    }

    #[test]
    fn browser_probes_share_source_identity_but_recheck_disk_hits() {
        let root =
            std::env::temp_dir().join(format!("towavue-browser-probe-{}", std::process::id()));
        let cache = PreviewCache::new(root.clone()).expect("cache");
        let path = root.join("probe.png");
        image::RgbaImage::from_pixel(9, 3, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .expect("image");
        let expected = cache
            .thumbnail_view(&path, MediaKind::Image)
            .expect("legacy image");
        let browser = BrowserCache::new(PreviewCache::new(root.clone()).expect("restart"));
        let cancel = Cancellation::default();
        let mut keys = None;
        assert!(
            browser
                .probe_memory(&path, MediaKind::Image, &cancel, &mut keys)
                .is_none()
        );
        let keys = keys.expect("disk probe keys");
        assert_eq!(keys.browser, browser.key(&path).expect("browser key"));
        assert_eq!(
            keys.shared,
            cache_key(&path, IMAGE_PREVIEW_VARIANT).expect("legacy key")
        );
        assert_eq!(
            browser
                .probe_disk(&path, MediaKind::Image, &keys, &cancel)
                .expect("legacy hit")
                .image,
            expected.image
        );
        fs::write(&path, b"replacement").expect("replace source between probes");
        assert!(
            browser
                .probe_disk(&path, MediaKind::Image, &keys, &cancel)
                .is_none()
        );
        fs::remove_dir_all(root).expect("fixture");
    }

    #[test]
    fn deferred_browser_publication_drops_cancelled_and_changed_sources() {
        let root = std::env::temp_dir().join(format!(
            "towavue-browser-defer-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("fixture");
        for changed in [false, true] {
            let path = root.join(format!("{changed}.png"));
            image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
                .save(&path)
                .expect("image");
            let browser = BrowserCache::new(
                PreviewCache::new(root.join(format!("cache-{changed}"))).expect("test fixture"),
            )
            .deferred();
            let cancellation = Cancellation::default();
            browser
                .generate(&path, MediaKind::Image, &cancellation)
                .expect("pixels");
            let key = browser.key(&path).expect("test fixture");
            if changed {
                fs::write(&path, b"changed source").expect("test fixture");
            } else {
                cancellation.cancel();
            }
            browser.flush();
            assert!(!browser.root.join(format!("{key}.rgba")).exists());
            assert!(browser.pending.borrow().is_empty());
        }
        fs::remove_dir_all(root).expect("test fixture");
    }

    #[test]
    fn batches_publish_at_capacity_and_flush_an_idle_remainder() {
        let root =
            std::env::temp_dir().join(format!("towavue-browser-batch-{}", std::process::id()));
        let source = PreviewCache::new(root.clone()).expect("cache");
        let browser = BrowserCache::new(source).deferred();
        let preview = MediaPreview {
            image: PreviewImage {
                width: 1,
                height: 1,
                rgba: vec![1, 2, 3, 255].into(),
            },
            duration: None,
        };
        let mut records = Vec::new();
        for index in 0..=PUBLICATION_BATCH {
            let path = root.join(format!("{index}.bmp"));
            fs::write(&path, b"batch source").expect("fixture");
            let key = browser.key(&path).expect("identity");
            browser
                .import(&path, &key, preview.clone(), &Cancellation::default())
                .expect("import");
            records.push(browser.root.join(format!("{key}.rgba")));
            browser.flush_if_full();
            let published = records.iter().filter(|record| record.exists()).count();
            assert_eq!(
                published,
                records.len() / PUBLICATION_BATCH * PUBLICATION_BATCH
            );
        }
        browser.flush();
        assert!(records.iter().all(|record| record.is_file()));
        fs::remove_dir_all(root).expect("remove fixture");
    }

    #[test]
    fn restarted_browser_reads_pixels_and_duration_without_opening_media() {
        let root = std::env::temp_dir().join(format!(
            "towavue-browser-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("owned fixture");
        let store = BrowserCache::new(PreviewCache::new(root.join("cache")).expect("cache"));
        for (name, kind) in [
            ("a.bmp", MediaKind::Image),
            ("b.mp4", MediaKind::Video),
            ("c.wav", MediaKind::Audio),
        ] {
            let path = root.join(name);
            // These are deliberately undecodable: success proves cache-only reuse.
            fs::write(&path, b"source identity only").expect("source");
            let key = store.key(&path).expect("key");
            assert_eq!(
                key == cache_key(&path, "browser-v1").expect("legacy key"),
                kind != MediaKind::Audio
            );
            let expected = MediaPreview {
                image: PreviewImage {
                    width: 2,
                    height: 1,
                    rgba: vec![1, 2, 3, 0, 4, 5, 6, 255].into(),
                },
                duration: (kind != MediaKind::Image).then(|| Duration::from_micros(12_345_678)),
            };
            store.store(&key, &expected);
            let fresh = BrowserCache::new(PreviewCache::new(root.join("cache")).expect("restart"));
            let actual = fresh
                .generate(&path, kind, &Cancellation::default())
                .expect("cache hit without decoder");
            assert_eq!(actual.image, expected.image);
            assert_eq!(actual.duration, expected.duration);
            assert!(Arc::ptr_eq(
                &actual.image.rgba,
                &fresh.memory(&key).expect("memory hit").image.rgba
            ));
            let cancelled = Cancellation::default();
            cancelled.cancel();
            assert!(fresh.disk(&path, &key, &cancelled).is_none());
            fs::write(&path, b"changed source identity").expect("change");
            assert!(fresh.disk(&path, &key, &Cancellation::default()).is_none());
        }
        fs::remove_dir_all(root).expect("remove owned fixture");
    }

    #[test]
    fn browser_loader_prioritizes_persisted_audio_and_video_and_palette_keeps_its_cache() {
        let root = std::env::temp_dir().join(format!(
            "towavue-browser-queue-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("owned fixture");
        let uncached = root.join("uncached.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([1, 2, 3, 255]))
            .save(&uncached)
            .expect("owned image");
        let source = PreviewCache::new(root.join("cache")).expect("cache");
        let browser = BrowserCache::new(source.clone());
        let mut request = vec![(uncached.clone(), MediaKind::Image)];
        for (name, kind) in [
            ("video.mp4", MediaKind::Video),
            ("audio.wav", MediaKind::Audio),
        ] {
            let path = root.join(name);
            fs::write(&path, b"deliberately undecodable").expect("source identity");
            let preview = MediaPreview {
                image: PreviewImage {
                    width: 1,
                    height: 1,
                    rgba: vec![1, 2, 3, 255].into(),
                },
                duration: Some(Duration::from_secs(42)),
            };
            browser.store(&browser.key(&path).expect("key"), &preview);
            request.push((path, kind));
        }
        let (notify, ready) = std::sync::mpsc::channel();
        let loader = crate::PreviewLoader::new(source, move || {
            let _ = notify.send(());
        })
        .expect("worker");
        loader.request(request.clone());
        for _ in 0..3 {
            ready
                .recv_timeout(Duration::from_secs(10))
                .expect("preview");
        }
        let completed = loader.take_completed();
        assert_eq!(
            completed.iter().map(|item| &item.path).collect::<Vec<_>>(),
            [&request[1].0, &request[2].0, &request[0].0]
        );
        for item in &completed[..2] {
            assert_eq!(
                item.result.as_ref().expect("cache only").duration,
                Some(Duration::from_secs(42))
            );
        }
        assert!(completed[2].result.is_ok());
        // Pixels are notified before optional cache writes. A cache-only request
        // on the same serial worker waits for those writes before fixture cleanup;
        // dropping the loader deliberately does not join native work.
        let barrier = loader.request_warming(uncached.clone(), MediaKind::Image);
        ready
            .recv_timeout(Duration::from_secs(10))
            .expect("publication barrier");
        let warmed = loader.take_warmed().expect("barrier completion");
        assert_eq!(warmed.generation, barrier);
        assert!(warmed.result.is_ok());
        drop(loader);
        let palette_root = root.join("palette");
        let (notify, ready) = std::sync::mpsc::channel();
        let palette = crate::PreviewLoader::new_shared(
            PreviewCache::new(palette_root.clone()).expect("palette cache"),
            move || {
                let _ = notify.send(());
            },
        )
        .expect("palette worker");
        palette.request(vec![(uncached, MediaKind::Image)]);
        ready
            .recv_timeout(Duration::from_secs(10))
            .expect("palette preview");
        assert!(palette.take_completed()[0].result.is_ok());
        assert!(!palette_root.join("browser-v1").exists());
        drop(palette);
        fs::remove_dir_all(root).expect("remove owned fixture");
    }

    #[test]
    fn pixel_storage_round_trips_legacy_rgba_opaque_rgb_and_partial_mask_bytes() {
        for (pixels, magic, size) in [
            (vec![1, 2, 3, 0, 4, 5, 6, 128], MAGIC, 8),
            (vec![1, 2, 3, 255, 4, 5, 6, 255], RGB_MAGIC, 6),
            ([[0; 4], [255; 4]].repeat(5).concat(), MASK_MAGIC, 2),
        ] {
            let preview = MediaPreview {
                image: PreviewImage {
                    width: (pixels.len() / 4) as u32,
                    height: 1,
                    rgba: pixels.into(),
                },
                duration: Some(Duration::from_micros(42)),
            };
            let bytes = encode(&preview).expect("record");
            assert_eq!(&bytes[..8], magic);
            assert_eq!(bytes.len(), HEADER + size);
            let decoded = decode(&bytes).expect("lossless pixels");
            assert_eq!(decoded.image, preview.image);
            assert_eq!(decoded.duration, preview.duration);
            // Historical writers also stored opaque and two-color pixels as RGBA.
            let mut old = bytes[..HEADER].to_vec();
            old[..8].copy_from_slice(MAGIC);
            old.extend_from_slice(&preview.image.rgba);
            let sum = checksum(&old);
            old[24..32].copy_from_slice(&sum.to_le_bytes());
            assert_eq!(decode(&old).expect("old writer").image, preview.image);
        }
    }

    #[test]
    fn persisted_browser_rejects_corruption_truncation_and_invalid_dimensions() {
        let preview = MediaPreview {
            image: PreviewImage {
                width: 2,
                height: 1,
                rgba: vec![0; 8].into(),
            },
            duration: None,
        };
        let bytes = encode(&preview).expect("encode");
        for end in 0..bytes.len() {
            assert!(decode(&bytes[..end]).is_none());
        }
        for index in 0..bytes.len() {
            let mut corrupt = bytes.clone();
            corrupt[index] ^= 1;
            assert!(decode(&corrupt).is_none(), "byte {index}");
        }
        let mut invalid = bytes.clone();
        invalid[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode(&invalid).is_none());
        let mut extra = bytes;
        extra.push(0);
        assert!(decode(&extra).is_none());
    }
    #[test]
    fn browser_pruning_preserves_recent_records_and_unrelated_files() {
        let root = std::env::temp_dir().join(format!(
            "towavue-browser-prune-{}-{}",
            std::process::id(),
            NEXT_TEMPORARY.fetch_add(1, Ordering::Relaxed)
        ));
        let store = BrowserCache::new(PreviewCache::new(root.clone()).expect("cache"));
        let preview = MediaPreview {
            image: PreviewImage {
                width: 1,
                height: 1,
                rgba: vec![0; 4].into(),
            },
            duration: None,
        };
        store.store("old", &preview);
        let old = store.root.join("old.rgba");
        fs::File::options()
            .write(true)
            .open(&old)
            .expect("old record")
            .set_times(
                fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
            )
            .expect("old timestamp");
        store.store("recent", &preview);
        fs::write(store.root.join("keep.txt"), b"unrelated").expect("extra file");
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .open(store.root.join(PUBLICATION_LOCK))
            .expect("lock");
        lock.try_lock().expect("owned lock");
        store.prune((HEADER + 4) as u64);
        assert!(!old.exists());
        assert!(store.root.join("recent.rgba").exists());
        assert!(store.root.join("keep.txt").exists());
        assert!(store.root.join(PUBLICATION_LOCK).exists());
        drop(lock);
        fs::remove_dir_all(root).expect("remove fixture");
    }
}
