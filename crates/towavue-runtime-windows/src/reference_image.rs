//! Immutable Reference snapshots. Only bounded, already-decoded input can be
//! admitted inline. Compression, verification and recovery belong on workers.
use crate::{DecodedImage, premultiplied_color_image};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, Read, Seek, Write},
    os::windows::fs::OpenOptionsExt,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};
use windows::Win32::{Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE, System::Com::CoCreateGuid};

pub(crate) mod document;
mod levels;
const MIB: usize = 1024 * 1024;
const INLINE: usize = 256 * 1024;
static RESIDENT: AtomicUsize = AtomicUsize::new(0);
static SCRATCH: AtomicUsize = AtomicUsize::new(0);
static PREVIEWS: AtomicUsize = AtomicUsize::new(0);

struct Charge(&'static AtomicUsize, usize);
impl Charge {
    fn reserve(pool: &'static AtomicUsize, limit: usize, bytes: usize) -> Option<Self> {
        pool.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
            used.checked_add(bytes).filter(|total| *total <= limit)
        })
        .ok()?;
        Some(Self(pool, bytes))
    }
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.fetch_sub(self.1, Ordering::Relaxed);
    }
}

enum Storage {
    Original(Arc<DecodedImage>),
    Deflated(Box<[u8]>),
    Scratch(Mutex<File>, bool),
}

pub struct ReferenceImage {
    size: (u32, u32),
    fingerprint: u64,
    original: Weak<DecodedImage>,
    storage: Storage,
    _charge: Charge,
    preview: Option<(u8, Arc<egui::ColorImage>, Charge)>,
}

fn fingerprint(size: (u32, u32), rgba: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    size.hash(&mut h);
    h.write(rgba);
    h.finish()
}

impl ReferenceImage {
    pub fn dimensions(&self) -> (u32, u32) {
        self.size
    }
    pub fn original(&self) -> &Weak<DecodedImage> {
        &self.original
    }
    pub fn preview(&self) -> Option<(u8, Arc<egui::ColorImage>)> {
        self.preview
            .as_ref()
            .map(|(level, data, _)| (*level, data.clone()))
    }

    fn restore(&self) -> io::Result<Vec<u8>> {
        let len = self.size.0 as usize * self.size.1 as usize * 4;
        let mut data = Vec::with_capacity(len);
        let read =
            |source: &mut dyn Read, compressed: bool, output: &mut Vec<u8>| -> io::Result<()> {
                if compressed {
                    flate2::read::DeflateDecoder::new(source)
                        .take(len as u64 + 1)
                        .read_to_end(output)?;
                } else {
                    source.take(len as u64 + 1).read_to_end(output)?;
                }
                Ok(())
            };
        match &self.storage {
            Storage::Original(image) => return Ok(image.frames[0].rgba.clone()),
            Storage::Deflated(bytes) => read(&mut &bytes[..], true, &mut data)?,
            Storage::Scratch(file, compressed) => {
                let mut file = file
                    .lock()
                    .map_err(|_| io::Error::other("Reference scratch unavailable"))?;
                file.rewind()?;
                read(&mut *file, *compressed, &mut data)?;
            }
        }
        if data.len() != len || fingerprint(self.size, &data) != self.fingerprint {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(data)
    }

    fn matches(&self, image: &Arc<DecodedImage>) -> io::Result<bool> {
        let input = &image.frames[0].rgba;
        if let Some(known) = self.original.upgrade() {
            return Ok(Arc::ptr_eq(&known, image) || known.frames[0].rgba == *input);
        }
        Ok(self.restore()? == *input)
    }

    /// Materialize a display level without pinning full-size pixels in the UI.
    pub fn level(&self, level: u8) -> io::Result<egui::ColorImage> {
        let color = if let Some(source) = self.original.upgrade() {
            premultiplied_color_image(&source.frames[0])
        } else {
            crate::premultiplied_rgba_image(
                [self.size.0 as usize, self.size.1 as usize],
                &self.restore()?,
            )
        };
        Ok(levels::reduce(color, level))
    }
}

type Index = HashMap<u64, Vec<Weak<ReferenceImage>>>;

/// One index per board. Live layers and both history stacks hold the only
/// strong ownership. Independent windows share accounting but never contents.
pub struct ReferenceStore {
    index: Mutex<Index>,
    memory: usize,
    disk: usize,
}

impl Default for ReferenceStore {
    fn default() -> Self {
        Self {
            index: Mutex::default(),
            memory: 256 * MIB,
            disk: 8192 * MIB,
        }
    }
}

impl ReferenceStore {
    pub fn inline(&self, image: &Arc<DecodedImage>) -> Option<Arc<ReferenceImage>> {
        if image.retained_bytes() > INLINE || image.frames.len() != 1 {
            return None;
        }
        self.admit(image, true).ok()
    }

    pub fn store(&self, image: &Arc<DecodedImage>) -> io::Result<Arc<ReferenceImage>> {
        self.admit(image, false)
    }

    fn admit(&self, image: &Arc<DecodedImage>, inline: bool) -> io::Result<Arc<ReferenceImage>> {
        let size = image.dimensions();
        let len = image.retained_bytes();
        if image.frames.len() != 1
            || len == 0
            || len > crate::image::IMAGE_BYTE_LIMIT
            || u64::from(size.0) * u64::from(size.1) != len as u64 / 4
            || !len.is_multiple_of(4)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let input = &image.frames[0].rgba;
        let key = fingerprint(size, input);
        let candidates = {
            let index = self.index.lock().expect("Reference index");
            index.get(&key).cloned().unwrap_or_default()
        };
        for other in candidates
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|entry| entry.size == size)
        {
            if inline && !matches!(other.storage, Storage::Original(_)) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            if other.matches(image)? {
                return Ok(other);
            }
        }
        let (storage, charge) =
            if let Some(charge) = Charge::reserve(&RESIDENT, self.memory.min(128 * MIB), len) {
                (Storage::Original(image.clone()), charge)
            } else if inline {
                return Err(io::ErrorKind::WouldBlock.into());
            } else {
                self.pack(input)?
            };
        let mut entry = ReferenceImage {
            size,
            original: Arc::downgrade(image),
            fingerprint: key,
            storage,
            _charge: charge,
            preview: None,
        };
        // A read-back failure must reject the import before releasing the
        // only known pixels. No future access depends on the source path.
        if !matches!(entry.storage, Storage::Original(_)) && entry.restore()? != *input {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if !inline && (len > INLINE || !matches!(entry.storage, Storage::Original(_))) {
            let mut dims = [size.0 as usize, size.1 as usize];
            let mut level = 0;
            loop {
                let cost = dims[0] * dims[1] * 4;
                if cost <= 128 * 128 * 4
                    && let Some(budget) = Charge::reserve(&PREVIEWS, 64 * MIB, cost)
                {
                    entry.preview = Some((level, Arc::new(entry.level(level)?), budget));
                    break;
                }
                if dims == [1, 1] {
                    return Err(io::ErrorKind::OutOfMemory.into());
                }
                dims = dims.map(|n| (n / 2).max(1));
                level += 1;
            }
        }
        let entry = Arc::new(entry);
        let mut index = self.index.lock().expect("Reference index");
        if index.len() > 64 && index.len().is_multiple_of(64) && !index.contains_key(&key) {
            index.retain(|_, values| {
                values.retain(|v| v.strong_count() != 0);
                !values.is_empty()
            });
        }
        let values = index.entry(key).or_default();
        values.retain(|v| v.strong_count() != 0);
        values.push(Arc::downgrade(&entry));
        Ok(entry)
    }

    fn pack(&self, input: &[u8]) -> io::Result<(Storage, Charge)> {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(input)?;
        let packed = encoder.finish()?;
        let compressed = packed.len() < input.len();
        if compressed && let Some(charge) = Charge::reserve(&RESIDENT, self.memory, packed.len()) {
            return Ok((Storage::Deflated(packed.into_boxed_slice()), charge));
        }
        let bytes = if compressed { &packed[..] } else { input };
        let charge =
            Charge::reserve(&SCRATCH, self.disk, bytes.len()).ok_or(io::ErrorKind::StorageFull)?;
        // Use a private, non-shared handle. Windows removes the scratch file
        // on the final close, including process termination. Never reopen it.
        let directory = std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(io::ErrorKind::NotFound)?
            .join("towavue")
            .join("Reference");
        std::fs::create_dir_all(&directory)?;
        // SAFETY: the GUID is returned by value without native ownership.
        let id = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE.0)
            .open(directory.join(format!("{id:?}.tmp")))?;
        file.write_all(bytes)?;
        file.flush()?;
        Ok((Storage::Scratch(Mutex::new(file), compressed), charge))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn sample(seed: u8) -> Arc<DecodedImage> {
        let mut rgba = Vec::with_capacity(1024 * 1024 * 4);
        for i in 0..1024 * 1024 {
            rgba.extend_from_slice(&[(i % 256) as u8, (i / 1024) as u8, seed, 255]);
        }
        Arc::new(DecodedImage {
            format: "test",
            animation_plays: 1,
            frames: vec![crate::DecodedImageFrame {
                width: 1024,
                height: 1024,
                rgba,
                delay: Duration::ZERO,
            }],
        })
    }

    #[test]
    fn spill_roundtrip_shares_identical_content_and_releases_the_last_handle() {
        let pool = ReferenceStore {
            memory: 0,
            ..Default::default()
        };
        let original = sample(7);
        let start = Instant::now();
        let layer = pool.store(&original).expect("admit");
        let store = start.elapsed();
        let expected = original.frames[0].rgba.clone();
        drop(original);
        assert!(layer.original().upgrade().is_none());
        let start = Instant::now();
        assert_eq!(layer.restore().expect("read"), expected);
        let read = start.elapsed();
        assert!(Arc::ptr_eq(
            &pool.store(&sample(7)).expect("identical"),
            &layer
        ));
        assert!(!Arc::ptr_eq(
            &pool.store(&sample(8)).expect("different"),
            &layer
        ));
        let (level, preview) = layer.preview().expect("preview");
        assert_eq!(preview.size, [128, 128]);
        assert_eq!(&layer.level(level).expect("mip"), preview.as_ref());
        let Storage::Scratch(file, _) = &layer.storage else {
            panic!("forced scratch")
        };
        eprintln!(
            "REFERENCE_STORAGE unique_bytes={} disk_bytes={} preview_bytes={} store={store:?} restore={read:?}",
            expected.len(),
            file.lock()
                .expect("handle")
                .metadata()
                .expect("bytes")
                .len(),
            preview.pixels.len() * 4
        );
        let weak = Arc::downgrade(&layer);
        drop(layer);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn exhaustion_does_not_discard_or_hide_an_existing_snapshot() {
        let mut pool = ReferenceStore {
            memory: 0,
            disk: 8192 * MIB,
            ..Default::default()
        };
        let original = sample(1);
        let saved = pool.store(&original).expect("stored");
        pool.disk = 0;
        assert!(pool.store(&sample(2)).is_err());
        assert!(Arc::ptr_eq(&pool.store(&sample(1)).expect("reuse"), &saved));
        assert_eq!(saved.restore().expect("unchanged"), original.frames[0].rgba);
    }
}
