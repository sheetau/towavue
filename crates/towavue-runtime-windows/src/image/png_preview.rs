use image::metadata::Orientation;

use super::*;
use crate::{CachedImagePreview, PreviewImage};

/// Thumbnail-only row sampling; never add a full PNG decode before foreground loading.
pub(crate) fn png_thumbnail(
    path: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
) -> Result<Option<CachedImagePreview>, ImageDecodeError> {
    let result = (|| {
        check_current(current)?;
        let reader = image::ImageReader::new(open(path, current)?)
            .with_guessed_format()
            .map_err(ImageDecodeError::Open)?;
        if reader.format() != Some(ImageFormat::Png) {
            return Ok(None);
        }
        let mut decoder =
            png::Decoder::new_with_limits(reader.into_inner(), png::Limits { bytes: byte_limit });
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info()?;
        #[cfg(target_arch = "x86_64")]
        super::png_static::configure_row_filter(&mut reader);
        let info = reader.info();
        if info.interlaced || info.animation_control.is_some() {
            return Ok(None);
        }
        let (width, height) = (info.width, info.height);
        if (u64::from(width) * u64::from(height))
            .checked_mul(4)
            .is_none_or(|bytes| bytes > byte_limit as u64)
        {
            return Err(ImageDecodeError::TooLarge);
        }
        let orientation = info
            .exif_metadata
            .as_deref()
            .and_then(Orientation::from_exif_chunk)
            .unwrap_or(Orientation::NoTransforms);
        let swapped = matches!(
            orientation,
            Orientation::Rotate90
                | Orientation::Rotate270
                | Orientation::Rotate90FlipH
                | Orientation::Rotate270FlipH
        );
        let source_size = if swapped {
            (height, width)
        } else {
            (width, height)
        };
        let ratio = (240.0 / f64::from(source_size.0)).min(160.0 / f64::from(source_size.1));
        let target_width = (f64::from(source_size.0) * ratio).round().max(1.0) as u32;
        let target_height = (f64::from(source_size.1) * ratio).round().max(1.0) as u32;
        let (color, depth) = reader.output_color_type();
        let channels = color.samples();
        let sample_bytes = match depth {
            png::BitDepth::Eight => 1,
            png::BitDepth::Sixteen => 2,
            _ => return Ok(None),
        };
        let reducing = target_width < source_size.0 || target_height < source_size.1;
        let mut filter = reducing.then(|| {
            let (tw, th) = if swapped {
                (target_height, target_width)
            } else {
                (target_width, target_height)
            };
            let reverse_x = matches!(
                orientation,
                Orientation::FlipHorizontal
                    | Orientation::Rotate180
                    | Orientation::Rotate270
                    | Orientation::Rotate270FlipH
            );
            let reverse_y = matches!(
                orientation,
                Orientation::FlipVertical
                    | Orientation::Rotate180
                    | Orientation::Rotate90
                    | Orientation::Rotate270FlipH
            );
            super::thumbnail::Rows::oriented(width, height, tw, th, reverse_x, reverse_y)
        });
        let mut small_source = Vec::new();
        if !reducing {
            small_source.reserve_exact(width as usize * height as usize * 4);
        }
        for y in 0..height {
            check_current(current)?;
            let row = reader.next_row()?.ok_or(ImageDecodeError::Empty)?;
            let pixel = |sx: usize| {
                let offset = sx * channels * sample_bytes;
                let channel = |index| {
                    let offset = offset + index * sample_bytes;
                    if sample_bytes == 1 {
                        row.data()[offset]
                    } else {
                        let value =
                            u16::from_be_bytes([row.data()[offset], row.data()[offset + 1]]);
                        ((u32::from(value) + 128) / 257) as u8
                    }
                };
                match color {
                    png::ColorType::Grayscale => [channel(0), channel(0), channel(0), 255],
                    png::ColorType::GrayscaleAlpha => {
                        [channel(0), channel(0), channel(0), channel(1)]
                    }
                    png::ColorType::Rgb => [channel(0), channel(1), channel(2), 255],
                    png::ColorType::Rgba => [channel(0), channel(1), channel(2), channel(3)],
                    png::ColorType::Indexed => unreachable!("palette expanded above"),
                }
            };
            if let Some(filter) = &mut filter {
                match (color, sample_bytes) {
                    (png::ColorType::Rgb, 1) => filter.push(y, |x| {
                        let rgb = &row.data()[3 * x..3 * x + 3];
                        [rgb[0], rgb[1], rgb[2], 255]
                    }),
                    (png::ColorType::Rgba, 1) => filter.push(y, |x| {
                        row.data()[4 * x..4 * x + 4].try_into().expect("RGBA pixel")
                    }),
                    _ => filter.push(y, pixel),
                }
            } else {
                for x in 0..width {
                    small_source.extend_from_slice(&pixel(x as usize));
                }
            }
        }
        // Consume the trailing image data/CRC as well; sampled pixels alone aren't validity proof.
        if reader.next_row()?.is_some() {
            return Err(ImageDecodeError::TooLarge);
        }
        reader.finish()?;
        let raw = if let Some(filter) = filter {
            let reduced = filter.finish();
            image::RgbaImage::from_raw(
                reduced.width,
                reduced.height,
                std::sync::Arc::unwrap_or_clone(reduced.rgba),
            )
        } else {
            image::RgbaImage::from_raw(width, height, small_source)
        }
        .expect("complete thumbnail");
        let mut oriented = DynamicImage::ImageRgba8(raw);
        oriented.apply_orientation(orientation);
        if !reducing && (target_width, target_height) != source_size {
            oriented = oriented.resize_exact(
                target_width,
                target_height,
                image::imageops::FilterType::Nearest,
            );
        }
        Ok(Some(CachedImagePreview {
            source_size,
            image: PreviewImage {
                width: target_width,
                height: target_height,
                rgba: oriented.into_rgba8().into_raw().into(),
            },
        }))
    })();
    check_current(current)?;
    result
}

#[cfg(test)]
mod tests;
