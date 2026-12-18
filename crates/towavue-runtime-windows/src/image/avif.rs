use super::*;
use crate::avif_container::{self as container, boxes, one};
use ffmpeg::format::Pixel;
use ffmpeg_next as ffmpeg;
use std::path::PathBuf;
use towavue_core::localization::Text;

mod grid;
mod scaler;

impl From<container::Error> for ImageDecodeError {
    fn from(error: container::Error) -> Self {
        match error {
            container::Error::Cancelled => Self::Cancelled,
            container::Error::Io(error) => Self::Open(error),
            container::Error::Invalid(message) => Self::Avif(message),
        }
    }
}

fn invalid(reason: Text) -> ImageDecodeError {
    ImageDecodeError::Avif(crate::AvifFailure::Message(reason))
}

fn ffmpeg_error(error: ffmpeg::Error) -> ImageDecodeError {
    ImageDecodeError::Ffmpeg(error.into())
}

pub(super) fn decode(
    path: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
    preview: &mut ImagePreviewCallback<'_>,
    first_only: bool,
) -> Result<(Vec<DecodedImageFrame>, u32), ImageDecodeError> {
    decode_frames(path, byte_limit, current, preview, first_only, None)
        .map(|(frames, _, plays)| (frames, plays))
}

pub(super) fn decode_static(
    path: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
) -> Result<Option<DecodedImageFrame>, ImageDecodeError> {
    // Item-based AVIF contains one composited image. Timed tracks remain on
    // the animation path so speculation cannot retain an entire sequence.
    if select(path, current)?.0.timing.is_some() {
        return Ok(None);
    }
    let (mut frames, _) = decode(path, byte_limit, current, &mut |_, _, _| {}, false)?;
    Ok(frames.pop())
}

pub(crate) fn validate(
    path: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
    progress: &dyn Fn(Duration),
) -> Result<usize, ImageDecodeError> {
    decode_frames(
        path,
        byte_limit,
        current,
        &mut |_, _, _| {},
        false,
        Some(progress),
    )
    .map(|(_, count, _)| count)
}

// Validation consumes each merged frame immediately. Retained display and first-only
// previews keep their original aggregate budget and callback behavior.
fn decode_frames(
    path: &Path,
    byte_limit: usize,
    current: &dyn Fn() -> bool,
    preview: &mut ImagePreviewCallback<'_>,
    first_only: bool,
    validation_progress: Option<&dyn Fn(Duration)>,
) -> Result<(Vec<DecodedImageFrame>, usize, u32), ImageDecodeError> {
    #[cfg(feature = "presentation-verification")]
    let diagnostic_started = std::time::Instant::now();
    let (color, alpha, premultiplied) = select(path, current)?;
    #[cfg(feature = "presentation-verification")]
    println!(
        "AVIF_STAGE stage=selected first_only={first_only} elapsed_ms={:.3}",
        diagnostic_started.elapsed().as_secs_f64() * 1000.0
    );
    ffmpeg::init().map_err(ffmpeg_error)?;
    let mut color_decoder = Plane::new(path, &color, Pixel::RGBA, byte_limit, current)?;
    #[cfg(feature = "presentation-verification")]
    println!(
        "AVIF_STAGE stage=color_opened first_only={first_only} elapsed_ms={:.3}",
        diagnostic_started.elapsed().as_secs_f64() * 1000.0
    );
    let mut alpha_decoder = alpha
        .map(|alpha| Plane::new(path, &alpha, Pixel::GRAY8, byte_limit, current))
        .transpose()?;
    if alpha_decoder.is_none()
        && let Plane::Grid {
            layout: Some(layout),
            ..
        } = &mut color_decoder
    {
        layout.read_tile_alpha(path, current)?;
    }
    let mut frames: Vec<DecodedImageFrame> = Vec::new();
    let mut remaining = byte_limit;
    let mut previous_time = None;
    let mut count = 0;
    while let Some(mut color_frame) = color_decoder.next(current)? {
        #[cfg(feature = "presentation-verification")]
        if count == 0 {
            println!(
                "AVIF_STAGE stage=first_color first_only={first_only} elapsed_ms={:.3}",
                diagnostic_started.elapsed().as_secs_f64() * 1000.0
            );
        }
        check_current(current)?;
        if validation_progress.is_none() {
            remaining = remaining
                .checked_sub(color_frame.pixels.len())
                .ok_or(ImageDecodeError::TooLarge)?;
        }
        if count == 65536 {
            return Err(ImageDecodeError::TooLarge);
        }
        if let Some(alpha_decoder) = &mut alpha_decoder {
            let alpha = alpha_decoder
                .next(current)?
                .ok_or_else(|| invalid(Text::AvifValidationMissingAlphaFrame))?;
            color_frame.merge_alpha(alpha, premultiplied)?;
        }
        if let Some(aperture) = color_frame.aperture {
            let crop = aperture.rectangle(color_frame.size)?;
            let stride = color_frame.size.0 as usize * 4;
            let row_bytes = crop.width as usize * 4;
            // Compact merged RGBA in place, before rotation and before any preview.
            for y in 0..crop.height as usize {
                check_current(current)?;
                let start = (crop.y as usize + y) * stride + crop.x as usize * 4;
                color_frame
                    .pixels
                    .copy_within(start..start + row_bytes, y * row_bytes);
            }
            color_frame
                .pixels
                .truncate(row_bytes * crop.height as usize);
            color_frame.size = (crop.width, crop.height);
        }
        if let Some(orientation) = color_frame.orientation
            && orientation != crate::VideoOrientation::default()
        {
            check_current(current)?;
            let image = image::RgbaImage::from_raw(
                color_frame.size.0,
                color_frame.size.1,
                color_frame.pixels,
            )
            .ok_or_else(|| invalid(Text::AvifValidationInvalidDecodedRgbaCanvas))?;
            let mut image = image::DynamicImage::ImageRgba8(image);
            image.apply_orientation(orientation.image_orientation());
            let image = image.into_rgba8();
            color_frame.size = image.dimensions();
            color_frame.pixels = image.into_raw();
            check_current(current)?;
        }
        if let Some(previous) = previous_time {
            if color_frame.time <= previous {
                return Err(invalid(Text::AvifValidationNonIncreasingFrameTime));
            }
            if let Some(frame) = frames.last_mut() {
                frame.delay = delay(color_frame.time - previous);
            }
        }
        previous_time = Some(color_frame.time);
        if let Some(progress) = validation_progress {
            count += 1;
            progress(delay(
                color_frame.time + color_frame.duration.unwrap_or(100_000_000),
            ));
            check_current(current)?;
            continue;
        }
        let frame = DecodedImageFrame {
            width: color_frame.size.0,
            height: color_frame.size.1,
            rgba: color_frame.pixels,
            delay: delay(color_frame.duration.unwrap_or(100_000_000)),
        };
        if frames.is_empty() {
            preview(frame.width, frame.height, &frame.rgba);
        }
        check_current(current)?;
        frames.push(frame);
        count += 1;
        if first_only {
            return Ok((frames, count, color.plays));
        }
    }
    if let Some(alpha) = &mut alpha_decoder
        && alpha.next(current)?.is_some()
    {
        return Err(invalid(Text::AvifValidationExtraAlphaFrames));
    }
    if count == 0 {
        return Err(invalid(Text::AvifValidationNoDecodedFrames));
    }
    Ok((frames, count, color.plays))
}

#[derive(Clone, Copy)]
struct Selection {
    id: u32,
    timing: Option<(u32, u64)>,
    plays: u32,
}

fn select(
    path: &Path,
    current: &dyn Fn() -> bool,
) -> Result<(Selection, Option<Selection>, bool), ImageDecodeError> {
    check_current(current)?;
    let mut file = File::open(path).map_err(ImageDecodeError::Open)?;
    let length = file.metadata().map_err(ImageDecodeError::Open)?.len();
    let root = boxes(&mut file, 0, length, current)?;
    let Some(movie) = one(&root, b"moov")? else {
        let still = container::still::read(&mut file, &root, current)?;
        return Ok((
            Selection {
                id: still.color,
                timing: None,
                plays: 1,
            },
            still.alpha.map(|id| Selection {
                id,
                timing: None,
                plays: 1,
            }),
            still.premultiplied,
        ));
    };
    let tracks = boxes(&mut file, movie.start, movie.end, current)?
        .into_iter()
        .filter(|item| &item.kind == b"trak")
        .map(|item| container::track(&mut file, item, current))
        .collect::<Result<Vec<_>, _>>()?;
    let colors: Vec<_> = tracks
        .iter()
        .filter(|track| track.alpha_for.is_none())
        .collect();
    if colors.len() != 1 || tracks.len() > 2 {
        return Err(invalid(Text::AvifValidationAmbiguousColorOrAuxiliaryTracks));
    }
    let color = colors[0];
    let alpha = tracks
        .iter()
        .find(|track| track.alpha_for == Some(color.id));
    if tracks.len() == 2 && alpha.is_none() {
        return Err(invalid(Text::AvifValidationUnlinkedAuxiliaryTrack));
    }
    if color
        .premultiplied_with
        .is_some_and(|id| alpha.is_none_or(|alpha| alpha.id != id))
    {
        return Err(invalid(
            Text::ExportValidationInvalidPremultipliedAlphaReference,
        ));
    }

    let selected = |track: &container::Track| Selection {
        id: track.id,
        timing: Some((track.timescale, track.duration)),
        plays: track.loops.unwrap_or(1),
    };
    Ok((
        selected(color),
        alpha.map(selected),
        color.premultiplied_with.is_some(),
    ))
}

fn delay(nanos: i128) -> Duration {
    Duration::from_nanos(nanos.clamp(10_000_000, i128::from(u64::MAX)) as u64)
}

struct PlaneFrame {
    size: (u32, u32),
    time: i128,
    duration: Option<i128>,
    pixels: Vec<u8>,
    orientation: Option<crate::VideoOrientation>,
    aperture: Option<container::CleanAperture>,
}

impl PlaneFrame {
    fn merge_alpha(&mut self, alpha: Self, premultiplied: bool) -> Result<(), ImageDecodeError> {
        if self.size != alpha.size || self.time != alpha.time || self.duration != alpha.duration {
            return Err(invalid(
                Text::AvifValidationAlphaGeometryOrTimingDiffersFromColor,
            ));
        }
        // Older libavif files omit alpha transforms. An explicit transform
        // must agree; rotate the merged canvas once, never just its colors.
        if alpha
            .orientation
            .is_some_and(|orientation| orientation != self.orientation.unwrap_or_default())
        {
            return Err(invalid(
                Text::AvifValidationAlphaOrientationDiffersFromColor,
            ));
        }
        if alpha
            .aperture
            .is_some_and(|aperture| aperture != self.aperture.unwrap_or_default())
        {
            return Err(invalid(
                Text::AvifValidationAlphaCleanApertureDiffersFromColor,
            ));
        }
        for (pixel, alpha) in self
            .pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(alpha.pixels)
        {
            pixel[3] = alpha;
            if premultiplied {
                for channel in &mut pixel[..3] {
                    *channel = if alpha == 0 {
                        0
                    } else {
                        ((u32::from(*channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha))
                            .min(255) as u8
                    };
                }
            }
        }
        Ok(())
    }
}

fn open_input(path: &Path) -> Result<ffmpeg::format::context::Input, ImageDecodeError> {
    #[cfg(feature = "presentation-verification")]
    let started = std::time::Instant::now();
    // AVIF holds may use the full unsigned stts range, unlike legacy MOV.
    let mut options = ffmpeg::Dictionary::new();
    options.set("max_stts_delta", &u32::MAX.to_string());
    options.set("err_detect", "explode");
    let result = open_header(path, options);
    #[cfg(feature = "presentation-verification")]
    println!(
        "AVIF_STAGE stage=demux_open_and_probe elapsed_ms={:.3}",
        started.elapsed().as_secs_f64() * 1000.0
    );
    result
}

fn open_header(
    path: &Path,
    options: ffmpeg::Dictionary<'_>,
) -> Result<ffmpeg::format::context::Input, ImageDecodeError> {
    let path = path.to_str().ok_or_else(|| {
        ImageDecodeError::Open(IoError::new(
            std::io::ErrorKind::InvalidInput,
            "AVIF path is not valid UTF-8",
        ))
    })?;
    let path = std::ffi::CString::new(path).map_err(|error| {
        ImageDecodeError::Open(IoError::new(std::io::ErrorKind::InvalidInput, error))
    })?;
    // AVIF supplies codec configuration and geometry in its container header.
    // Generic stream probing can decode the full image merely to rediscover
    // these values. Retain that fallback only for an incomplete header.
    // SAFETY: FFmpeg owns the allocated input until wrap transfers it to the
    // RAII Input. open_input frees it on failure. Unconsumed dictionary entries
    // are reclaimed exactly once; path/options outlive the synchronous call.
    let mut input = unsafe {
        let mut raw = std::ptr::null_mut();
        let mut options = options.disown();
        let result = ffmpeg::ffi::avformat_open_input(
            &mut raw,
            path.as_ptr(),
            std::ptr::null(),
            &mut options,
        );
        drop(ffmpeg::Dictionary::own(options));
        if result < 0 {
            return Err(ffmpeg_error(ffmpeg::Error::from(result)));
        }
        ffmpeg::format::context::Input::wrap(raw)
    };
    let mut av1_streams = 0;
    let complete = input.streams().all(|stream| {
        let parameters = stream.parameters();
        if parameters.id() != ffmpeg::codec::Id::AV1 {
            return true;
        }
        av1_streams += 1;
        // SAFETY: parameters is borrowed from the live input and is read only.
        let parameters = unsafe { &*parameters.as_ptr() };
        parameters.width > 0 && parameters.height > 0 && parameters.extradata_size > 0
    });
    if !complete || av1_streams == 0 {
        // SAFETY: input exclusively owns this live context; its Drop closes it
        // on both probe failure and the caller's normal completion.
        let result = unsafe {
            ffmpeg::ffi::avformat_find_stream_info(input.as_mut_ptr(), std::ptr::null_mut())
        };
        if result < 0 {
            return Err(ffmpeg_error(ffmpeg::Error::from(result)));
        }
    }
    Ok(input)
}

enum Plane {
    Stream(Box<PlaneDecoder>),
    Grid {
        path: PathBuf,
        layout: Option<grid::Grid>,
        pixel: Pixel,
        byte_limit: usize,
    },
}

impl Plane {
    fn new(
        path: &Path,
        track: &Selection,
        pixel: Pixel,
        byte_limit: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Self, ImageDecodeError> {
        let input = open_input(path)?;
        if track.timing.is_none()
            && let Some(mut layout) = grid::Grid::read(&input, track.id, byte_limit)?
        {
            layout.aperture = container::still::aperture(path, track.id, layout.size, current)?;
            return Ok(Self::Grid {
                path: path.into(),
                layout: Some(layout),
                pixel,
                byte_limit,
            });
        }
        Ok(Self::Stream(Box::new(PlaneDecoder::new(
            input, track, pixel, byte_limit,
        )?)))
    }

    fn next(&mut self, current: &dyn Fn() -> bool) -> Result<Option<PlaneFrame>, ImageDecodeError> {
        match self {
            Self::Stream(decoder) => decoder.next(current),
            Self::Grid {
                path,
                layout,
                pixel,
                byte_limit,
            } => layout
                .take()
                .map(|grid| grid.decode(path, *pixel, *byte_limit, current))
                .transpose(),
        }
    }
}

// Independent demux cursors permit interleaved or contiguous alpha data without
// retaining an entire color/alpha sequence while waiting for its matching track.
struct PlaneDecoder {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::codec::decoder::Video,
    index: usize,
    time_base: ffmpeg::Rational,
    timed: bool,
    pixel: Pixel,
    scaler: Option<scaler::Scaler>,
    eof: bool,
    byte_limit: usize,
    orientation: Option<crate::VideoOrientation>,
    aperture: Option<container::CleanAperture>,
}

impl PlaneDecoder {
    fn new(
        input: ffmpeg::format::context::Input,
        track: &Selection,
        pixel: Pixel,
        byte_limit: usize,
    ) -> Result<Self, ImageDecodeError> {
        let mut matching = input.streams().filter(|stream| {
            stream.id() as u32 == track.id
                && track.timing.is_none_or(|(timescale, duration)| {
                    stream.time_base() == ffmpeg::Rational(1, timescale as i32)
                        && stream.duration() > 0
                        && stream.duration() as u64 == duration
                })
        });
        let stream = matching
            .next()
            .ok_or_else(|| invalid(Text::AvifValidationMissingImageItemOrTimedTrack))?;
        if matching.next().is_some() || stream.parameters().id() != ffmpeg::codec::Id::AV1 {
            return Err(invalid(Text::AvifValidationAmbiguousOrNonAv1ImageItemTrack));
        }
        let index = stream.index();
        let matrix = stream
            .side_data()
            .find(|data| data.kind() == ffmpeg::codec::packet::side_data::Type::DisplayMatrix);
        let orientation = matrix
            .as_ref()
            .map(|data| crate::VideoOrientation::from_bytes(Some(data.data())))
            .transpose()
            .map_err(ImageDecodeError::Ffmpeg)?;
        let time_base = stream.time_base();
        let aperture = stream
            .side_data()
            .find(|data| data.kind() == ffmpeg::codec::packet::side_data::Type::FRAME_CROPPING)
            .map(|data| container::CleanAperture::from_bytes(data.data()))
            .transpose()?;
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err(invalid(Text::AvifValidationInvalidImageTimeBase));
        }
        let context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .map_err(ffmpeg_error)?;
        let mut options = ffmpeg::Dictionary::new();
        options.set("max_pixels", &(IMAGE_BYTE_LIMIT / 4).to_string());
        // AVCodecContext defaults to one worker. Select decoder-managed
        // parallelism explicitly; low delay still prevents frame lookahead
        // from holding a first-only preview.
        options.set("threads", "0");
        options.set("flags", "+low_delay");
        options.set("err_detect", "explode");
        let codec = ffmpeg::codec::decoder::find(ffmpeg::codec::Id::AV1)
            .ok_or_else(|| invalid(Text::AvifValidationAv1DecoderUnavailable))?;
        #[cfg(feature = "presentation-verification")]
        let decoder_started = std::time::Instant::now();
        let decoder = context
            .decoder()
            .open_as_with(codec, options)
            .and_then(|opened| opened.video())
            .map_err(ffmpeg_error)?;
        #[cfg(feature = "presentation-verification")]
        println!(
            "AVIF_STAGE stage=decoder_open codec={} elapsed_ms={:.3}",
            codec.name(),
            decoder_started.elapsed().as_secs_f64() * 1000.0
        );
        check_size((decoder.width(), decoder.height()), byte_limit)?;
        Ok(Self {
            input,
            decoder,
            index,
            time_base,
            timed: track.timing.is_some(),
            pixel,
            scaler: None,
            eof: false,
            byte_limit,
            orientation,
            aperture,
        })
    }

    fn next(&mut self, current: &dyn Fn() -> bool) -> Result<Option<PlaneFrame>, ImageDecodeError> {
        loop {
            check_current(current)?;
            let mut frame = ffmpeg::frame::Video::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    let size = (frame.width(), frame.height());
                    check_size(size, self.byte_limit)?;
                    let converted = scaler::convert(&mut self.scaler, &frame, self.pixel)?;
                    let row_bytes = size.0 as usize * if self.pixel == Pixel::RGBA { 4 } else { 1 };
                    let mut pixels = Vec::with_capacity(row_bytes * size.1 as usize);
                    for row in converted
                        .data(0)
                        .chunks_exact(converted.stride(0))
                        .take(size.1 as usize)
                    {
                        pixels.extend_from_slice(&row[..row_bytes]);
                    }
                    let nanos = |time: i64| {
                        i128::from(time) * i128::from(self.time_base.numerator()) * 1_000_000_000
                            / i128::from(self.time_base.denominator())
                    };
                    // Item streams receive synthetic demux timestamps; they are
                    // not timed tracks and must match an untimed grid plane.
                    let (time, duration) = if self.timed {
                        let time = frame
                            .timestamp()
                            .ok_or_else(|| invalid(Text::AvifValidationMissingPresentationTime))?;
                        (
                            nanos(time),
                            (frame.packet().duration > 0).then(|| nanos(frame.packet().duration)),
                        )
                    } else {
                        (0, None)
                    };
                    return Ok(Some(PlaneFrame {
                        aperture: self.aperture,
                        orientation: frame
                            .side_data(ffmpeg::util::frame::side_data::Type::DisplayMatrix)
                            .map(|data| crate::VideoOrientation::from_bytes(Some(data.data())))
                            .transpose()
                            .map_err(ImageDecodeError::Ffmpeg)?
                            .or(self.orientation),
                        size,
                        time,
                        duration,
                        pixels,
                    }));
                }
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(ffmpeg::Error::Other { errno })
                    if errno == ffmpeg::error::EAGAIN && !self.eof => {}
                Err(error) => return Err(ffmpeg_error(error)),
            }
            loop {
                check_current(current)?;
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(&mut self.input) {
                    Ok(()) if packet.stream() == self.index => {
                        if packet.is_corrupt() {
                            return Err(invalid(Text::AvifValidationCorruptSample));
                        }
                        self.decoder.send_packet(&packet).map_err(ffmpeg_error)?;
                        break;
                    }
                    Ok(()) => {}
                    Err(ffmpeg::Error::Eof) => {
                        self.eof = true;
                        self.decoder.send_eof().map_err(ffmpeg_error)?;
                        break;
                    }
                    Err(error) => return Err(ffmpeg_error(error)),
                }
            }
        }
    }
}

fn check_size(size: (u32, u32), byte_limit: usize) -> Result<(), ImageDecodeError> {
    if size.0 == 0
        || size.1 == 0
        || u64::from(size.0) * u64::from(size.1) > (byte_limit.min(IMAGE_BYTE_LIMIT) / 4) as u64
    {
        Err(ImageDecodeError::TooLarge)
    } else {
        Ok(())
    }
}
