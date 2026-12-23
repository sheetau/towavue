//! Icon entries are alternative stills, not animation frames. Read only the
//! largest entry for previews, regardless of the selection in any open tab.
use super::{DecodedImageFrame, ImageDecodeError, check_current};
use std::io::{Read, Seek, SeekFrom};
use windows::Win32::{
    Foundation::{RPC_E_CHANGED_MODE, WINCODEC_ERR_BADIMAGE},
    Graphics::Imaging::*,
    System::Com::*,
};

const MAX_ENTRIES: usize = 256;
const MAX_INPUT: usize = 32 * 1024 * 1024;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: created only for a successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

fn invalid(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> ImageDecodeError {
    image::ImageError::Decoding(image::error::DecodingError::new(
        image::ImageFormat::Ico.into(),
        error,
    ))
    .into()
}

fn dimensions(entry: &[u8; 16]) -> (u32, u32) {
    let size = |value| if value == 0 { 256 } else { u32::from(value) };
    (size(entry[0]), size(entry[1]))
}

pub(super) fn decode(
    mut input: impl Read + Seek,
    mut budget: usize,
    current: &dyn Fn() -> bool,
    preview: bool,
) -> Result<Vec<DecodedImageFrame>, ImageDecodeError> {
    let mut header = [0; 6];
    input
        .read_exact(&mut header)
        .map_err(ImageDecodeError::Open)?;
    if header[..4] != [0, 0, 1, 0] {
        return Err(ImageDecodeError::UnknownFormat);
    }
    let count = usize::from(u16::from_le_bytes([header[4], header[5]]));
    if count == 0 {
        return Err(ImageDecodeError::Empty);
    }
    if count > MAX_ENTRIES {
        return Err(ImageDecodeError::TooLarge);
    }
    let mut entries = vec![[0u8; 16]; count];
    for entry in &mut entries {
        input.read_exact(entry).map_err(ImageDecodeError::Open)?;
    }
    entries.sort_by_key(|entry| {
        let (w, h) = dimensions(entry);
        std::cmp::Reverse((w * h, u16::from_le_bytes([entry[6], entry[7]])))
    });
    if preview {
        entries.truncate(1);
    }
    let length = input
        .seek(SeekFrom::End(0))
        .map_err(ImageDecodeError::Open)?;
    let mut remaining = MAX_INPUT;
    let mut frames = Vec::with_capacity(entries.len());
    // SAFETY: keep an existing STA intact. All interfaces stay on the calling
    // worker and drop before the matching apartment guard.
    let _apartment = match unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) } {
        RPC_E_CHANGED_MODE => None,
        result => {
            result.ok().map_err(invalid)?;
            Some(Apartment)
        }
    };
    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
            .map_err(invalid)?;
    for entry in entries {
        check_current(current)?;
        let (width, height) = dimensions(&entry);
        let pixels = (width * height * 4) as usize;
        budget = budget
            .checked_sub(pixels)
            .ok_or(ImageDecodeError::TooLarge)?;
        let size = u32::from_le_bytes(entry[8..12].try_into().expect("entry length")) as usize;
        let offset = u64::from(u32::from_le_bytes(
            entry[12..16].try_into().expect("entry offset"),
        ));
        remaining = remaining
            .checked_sub(size)
            .ok_or(ImageDecodeError::TooLarge)?;
        if size == 0 || offset < (6 + count * 16) as u64 || offset + size as u64 > length {
            return Err(invalid("invalid icon entry range"));
        }
        // Bound WIC to exactly one payload, even for files with duplicate
        // sizes. The original ICO directory order need not match WIC's order.
        let mut bytes = vec![0; 22 + size];
        bytes[..6].copy_from_slice(&[0, 0, 1, 0, 1, 0]);
        bytes[6..18].copy_from_slice(&entry[..12]);
        bytes[18..22].copy_from_slice(&22u32.to_le_bytes());
        input
            .seek(SeekFrom::Start(offset))
            .map_err(ImageDecodeError::Open)?;
        input
            .read_exact(&mut bytes[22..])
            .map_err(ImageDecodeError::Open)?;
        let mut rgba = vec![0; pixels];
        decode_entry(&factory, &mut bytes, width, height, &mut rgba).map_err(invalid)?;
        frames.push(DecodedImageFrame {
            width,
            height,
            rgba,
            delay: std::time::Duration::ZERO,
        });
    }
    check_current(current)?;
    Ok(frames)
}

fn decode_entry(
    factory: &IWICImagingFactory,
    bytes: &mut [u8],
    width: u32,
    height: u32,
    rgba: &mut [u8],
) -> windows::core::Result<()> {
    // SAFETY: WIC borrows the input until stream destruction. The stream,
    // decoder, frame and converter all drop before the slice is released.
    // Dimensions are checked before copying tightly packed straight RGBA.
    unsafe {
        let stream = factory.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let decoder: IWICBitmapDecoder =
            CoCreateInstance(&CLSID_WICIcoDecoder, None, CLSCTX_INPROC_SERVER)?;
        decoder.Initialize(&stream, WICDecodeMetadataCacheOnDemand)?;
        let frame = decoder.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if (w, h) != (width, height) {
            return Err(WINCODEC_ERR_BADIMAGE.into());
        }
        let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame)?;
        source.CopyPixels(std::ptr::null(), width * 4, rgba)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    const ICON: &[u8] = include_bytes!("../../../towavue-app/assets/towavue.ico");

    #[test]
    fn alternatives_are_not_animation_and_preview_reads_only_the_largest() {
        let decode_all = |limit, preview| decode(Cursor::new(ICON), limit, &|| true, preview);
        let frames = decode_all(1024 * 1024, false).expect("mixed PNG and DIB icon");
        assert_eq!(
            frames.iter().map(|f| f.width).collect::<Vec<_>>(),
            [256, 128, 64, 48, 32, 24, 20, 16]
        );
        for frame in &frames {
            assert!(frame.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
            assert!(frame.rgba.as_chunks::<4>().0.iter().any(|p| p[3] == 255));
        }
        let limit = 256 * 256 * 4;
        assert_eq!(decode_all(limit, true).expect("one frame"), frames[..1]);
        assert!(matches!(
            decode_all(limit, false),
            Err(ImageDecodeError::TooLarge)
        ));
        let image = super::super::DecodedImage {
            format: "ICO",
            frames,
            animation_plays: 1,
        };
        assert!(!image.is_animated());
        assert!(image.is_icon());
        assert!(image.retained_bytes() > limit);
        assert!(matches!(
            decode(Cursor::new(ICON), limit, &|| false, true),
            Err(ImageDecodeError::Cancelled)
        ));
        assert!(decode(Cursor::new(&ICON[..200]), limit, &|| true, true).is_err());
    }

    #[test]
    fn png_entries_of_equal_size_keep_their_individual_pixels() {
        let mut bytes = vec![0, 0, 1, 0, 2, 0];
        let mut payload = Vec::new();
        for color in [[255, 0, 0, 255], [0, 0, 255, 128]] {
            let mut buf = Vec::new();
            let mut encoder = png::Encoder::new(&mut buf, 2, 2);
            encoder.set_color(png::ColorType::Rgba);
            encoder
                .write_header()
                .expect("png")
                .write_image_data(&color.repeat(4))
                .expect("pixels");
            bytes.extend_from_slice(&[2, 2, 0, 0, 1, 0, 32, 0]);
            bytes.extend_from_slice(&(buf.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(38 + payload.len() as u32).to_le_bytes());
            payload.extend(buf);
        }
        bytes.extend(payload);
        let frames = decode(Cursor::new(bytes), 32, &|| true, false).expect("PNG icon");
        assert_eq!(frames[0].rgba, [255, 0, 0, 255].repeat(4));
        assert_eq!(frames[1].rgba, [0, 0, 255, 128].repeat(4));
    }
}
