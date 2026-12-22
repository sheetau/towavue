//! Versioned, self-contained Reference files. All work runs off the UI thread.
//! Each snapshot is embedded once. Neither source names nor history are stored.
use super::*;
use crate::{FileOperationSource, SaveAsTarget};
use egui::{Pos2, Rect, Vec2};
use std::{
    fs,
    io::{BufReader, BufWriter},
    path::Path,
};

const MAGIC: &[u8; 8] = b"TOWAREF\x01";
const MAX_LAYERS: usize = 65536;
const MAX_PIXELS: u64 = 512 * 1024 * 1024 / 4;
const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024 / 4;
const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;

pub struct ReferenceLayer {
    pub image: Arc<ReferenceImage>,
    pub center: Pos2,
    pub axes: [Vec2; 2],
    pub crop: Rect,
    pub opacity: f32,
    pub vertical: bool,
}

impl ReferenceLayer {
    fn check(&self) -> io::Result<()> {
        let [x, y] = self.axes;
        let (w, h) = self.image.dimensions();
        if !self.center.is_finite()
            || self.center.to_vec2().abs().max_elem() > 1e10
            || !(1e-8..=1e7).contains(&x.length())
            || !(1e-8..=1e7).contains(&y.length())
            || x.normalized().dot(y.normalized()).abs() > 0.001
            || !self.crop.is_positive()
            || !self.crop.is_finite()
            || !Rect::from_min_max(Pos2::ZERO, Pos2::new(w as f32, h as f32))
                .contains_rect(self.crop)
            || !(0.0..=1.0).contains(&self.opacity)
        {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

fn charge(size: (u32, u32), total: &mut u64) -> io::Result<usize> {
    let (w, h) = size;
    let pixels = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 || w.max(h) > 16384 || pixels > MAX_PIXELS || *total + pixels > MAX_TOTAL {
        return Err(INVALID.into());
    }
    *total += pixels;
    Ok(pixels as usize * 4)
}

fn encode(output: impl Write, layers: &[ReferenceLayer]) -> io::Result<()> {
    if layers.len() > MAX_LAYERS {
        return Err(INVALID.into());
    }
    let mut out = flate2::write::ZlibEncoder::new(output, flate2::Compression::fast());
    out.write_all(&(layers.len() as u32).to_le_bytes())?;
    let mut images = HashMap::new();
    let mut total = 0;
    for layer in layers {
        layer.check()?;
        let next = images.len() as u32;
        let index = *images.entry(Arc::as_ptr(&layer.image)).or_insert(next);
        out.write_all(&index.to_le_bytes())?;
        if next == index {
            let size = layer.image.dimensions();
            charge(size, &mut total)?;
            out.write_all(&size.0.to_le_bytes())?;
            out.write_all(&size.1.to_le_bytes())?;
            match &layer.image.storage {
                Storage::Original(image) => out.write_all(&image.frames[0].rgba)?,
                _ => out.write_all(&layer.image.restore()?)?,
            }
        }
        for pair in [
            layer.center.to_vec2(),
            layer.axes[0],
            layer.axes[1],
            layer.crop.min.to_vec2(),
            layer.crop.max.to_vec2(),
        ] {
            out.write_all(&pair.x.to_le_bytes())?;
            out.write_all(&pair.y.to_le_bytes())?;
        }
        out.write_all(&layer.opacity.to_le_bytes())?;
        out.write_all(&[u8::from(layer.vertical)])?;
    }
    out.finish()?.flush()
}

fn number(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn decode(
    input: impl Read,
    store: &ReferenceStore,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Vec<ReferenceLayer>> {
    let mut input = BufReader::new(input);
    let mut magic = [0; 8];
    input.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(INVALID.into());
    }
    let mut src = flate2::bufread::ZlibDecoder::new(&mut input);
    let count = number(&mut src)? as usize;
    if count > MAX_LAYERS {
        return Err(INVALID.into());
    }
    let mut layers = Vec::with_capacity(count);
    let mut images = Vec::new();
    let mut total = 0;
    for _ in 0..count {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let index = number(&mut src)? as usize;
        if index == images.len() {
            let width = number(&mut src)?;
            let height = number(&mut src)?;
            let bytes = charge((width, height), &mut total)?;
            let mut rgba = vec![0; bytes];
            src.read_exact(&mut rgba)?;
            let image = Arc::new(DecodedImage {
                format: "ref",
                animation_plays: 1,
                frames: vec![crate::DecodedImageFrame {
                    width,
                    height,
                    rgba,
                    delay: std::time::Duration::ZERO,
                }],
            });
            images.push(store.store(&image)?);
        }
        let image = images.get(index).ok_or(INVALID)?.clone();
        let mut pair = || -> io::Result<Vec2> {
            Ok(Vec2::new(
                f32::from_bits(number(&mut src)?),
                f32::from_bits(number(&mut src)?),
            ))
        };
        let center = pair()?.to_pos2();
        let axes = [pair()?, pair()?];
        let crop = Rect::from_min_max(pair()?.to_pos2(), pair()?.to_pos2());
        let opacity = f32::from_bits(number(&mut src)?);
        let mut flag = [0];
        src.read_exact(&mut flag)?;
        if flag[0] > 1 {
            return Err(INVALID.into());
        }
        let layer = ReferenceLayer {
            image,
            center,
            axes,
            crop,
            opacity,
            vertical: flag[0] != 0,
        };
        layer.check()?;
        layers.push(layer);
    }
    if src.read(&mut [0])? != 0 {
        return Err(INVALID.into());
    }
    let mut end = [0; 4];
    src.into_inner().read_exact(&mut end)?;
    if end != *b"END!" || input.read(&mut [0])? != 0 {
        return Err(INVALID.into());
    }
    Ok(layers)
}

fn capture(path: &Path) -> io::Result<FileOperationSource> {
    FileOperationSource::capture(path).map_err(io::Error::other)
}

pub fn read_reference(
    path: &Path,
    store: &ReferenceStore,
    cancelled: impl Fn() -> bool,
) -> io::Result<(FileOperationSource, Vec<ReferenceLayer>)> {
    let source = capture(path)?;
    let file = OpenOptions::new().read(true).share_mode(1).open(path)?;
    let layers = decode(&file, store, &cancelled)?;
    if source != capture(path)? {
        return Err(INVALID.into());
    }
    Ok((source, layers))
}

pub fn write_reference(
    target: SaveAsTarget,
    layers: &[ReferenceLayer],
) -> io::Result<FileOperationSource> {
    let path = target.path();
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ref"))
    {
        return Err(INVALID.into());
    }
    // SAFETY: only a GUID value is returned, with no native resource.
    let id = unsafe { CoCreateGuid() }.map_err(io::Error::other)?;
    let stage = path.with_file_name(format!(".towavue-{id:?}.tmp"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&stage)?;
    let result = (|| {
        file.write_all(MAGIC)?;
        encode(BufWriter::new(&mut file), layers)?;
        file.write_all(b"END!")?;
        file.sync_all()?;
        drop(file);
        match &target {
            SaveAsTarget::Existing(expected) if &capture(path)? == expected => {
                fs::rename(&stage, path)?
            }
            SaveAsTarget::New(_) => crate::source_save::restore_missing(&stage, path)?,
            _ => return Err(io::ErrorKind::AlreadyExists.into()),
        }
        capture(path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_rgba_bounds_and_destination_versions_are_enforced() -> io::Result<()> {
        let store = ReferenceStore::default();
        let path =
            std::env::temp_dir().join(format!("towavue-ref-test-{}.ref", std::process::id()));
        let image = store.store(&Arc::new(DecodedImage {
            format: "ref",
            animation_plays: 1,
            frames: vec![crate::DecodedImageFrame {
                width: 8,
                height: 4,
                delay: std::time::Duration::ZERO,
                rgba: (0..128).collect(),
            }],
        }))?;
        let layer = || ReferenceLayer {
            image: image.clone(),
            center: Pos2::new(-23., 9.),
            axes: [-Vec2::Y, -Vec2::X],
            crop: Rect::from_min_max(Pos2::new(1., 2.), Pos2::new(6., 4.)),
            opacity: 0.4,
            vertical: true,
        };
        let mut layers = [layer(), layer()];
        let original = write_reference(SaveAsTarget::New(path.clone()), &layers)?;
        let bytes = fs::read(&path)?;
        let (source, saved) = read_reference(&path, &ReferenceStore::default(), || false)?;
        assert_eq!(source, original);
        assert_eq!(saved.len(), 2);
        assert!(Arc::ptr_eq(&saved[0].image, &saved[1].image));
        assert_eq!(saved[0].image.restore()?, layers[0].image.restore()?);
        assert_eq!(saved[0].crop, layers[0].crop);
        assert_eq!(saved[0].axes, layers[0].axes);
        assert_eq!(saved[0].opacity, 0.4);
        assert!(saved[0].vertical);
        for length in 0..bytes.len() {
            assert!(decode(&bytes[..length], &store, &|| false).is_err());
        }
        let mut damaged = bytes.clone();
        damaged[0] ^= 1;
        assert!(decode(&damaged[..], &store, &|| false).is_err());
        assert!(read_reference(&path, &store, || true).is_err());
        assert!(write_reference(SaveAsTarget::New(path.clone()), &[]).is_err());
        layers[0].opacity = f32::NAN;
        assert!(write_reference(SaveAsTarget::Existing(source.clone()), &layers).is_err());
        assert_eq!(fs::read(&path)?, bytes);
        fs::write(&path, b"replacement")?;
        assert!(write_reference(SaveAsTarget::Existing(source), &[]).is_err());
        assert_eq!(fs::read(&path)?, b"replacement");
        fs::remove_file(path)?;
        Ok(())
    }
}
