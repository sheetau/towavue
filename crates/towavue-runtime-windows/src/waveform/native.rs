//! Selected audio stream directly to the bounded stereo-f32 peak envelope.

use super::Envelope;
use crate::decode::discard_other_streams;
use crate::{Cancellation, PreviewError};
use ffmpeg_next::{ChannelLayout, Error, codec, format, frame, media, software::resampling};
use std::path::Path;

pub(crate) fn decode(
    source: &Path,
    width: u32,
    height: u32,
    cancellation: &Cancellation,
) -> Result<image::RgbaImage, PreviewError> {
    decode_with_input(source, width, height, cancellation, None)
}

pub(crate) fn decode_with_input(
    source: &Path,
    width: u32,
    height: u32,
    cancellation: &Cancellation,
    input: Option<format::context::Input>,
) -> Result<image::RgbaImage, PreviewError> {
    let cancellation = cancellation.clone();
    decode_cancellable(source, width, height, input, move || {
        cancellation.is_cancelled()
    })
}

fn decode_cancellable(
    source: &Path,
    width: u32,
    height: u32,
    input: Option<format::context::Input>,
    cancelled: impl Fn() -> bool + Clone + Send + 'static,
) -> Result<image::RgbaImage, PreviewError> {
    if cancelled() {
        return Err(PreviewError::Cancelled);
    }
    if width == 0 || height == 0 {
        return Err(PreviewError::Generate("invalid waveform dimensions".into()));
    }
    let values = columns(
        source,
        width,
        input,
        width == 240 && height == 160,
        cancelled,
    )?;
    Ok(super::rasterize_columns(&values, height))
}

pub(crate) fn columns(
    source: &Path,
    width: u32,
    mut input: Option<format::context::Input>,
    mut allow_projection: bool,
    cancelled: impl Fn() -> bool + Clone + Send + 'static,
) -> Result<Vec<f32>, PreviewError> {
    loop {
        let result = decode_peaks(source, input.take(), width, allow_projection, &cancelled);
        if cancelled() {
            return Err(PreviewError::Cancelled);
        }
        match result.map_err(|error| PreviewError::Generate(error.to_string()))? {
            Peaks::Adaptive(envelope) => {
                return envelope
                    .column_peaks(width)
                    .map_err(|error| PreviewError::Generate(error.to_string()));
            }
            Peaks::Projected(projection) if projection.position == projection.frames => {
                return Ok(projection.columns);
            }
            // A damaged header can disagree with decoded length. Derive the
            // boundaries from the actual stream on one ordinary retry.
            Peaks::Projected(_) => allow_projection = false,
        }
    }
}

fn decode_peaks(
    source: &Path,
    input: Option<format::context::Input>,
    width: u32,
    allow_projection: bool,
    cancelled: &(impl Fn() -> bool + Clone + Send + 'static),
) -> Result<Peaks, Error> {
    let check = || {
        if cancelled() {
            Err(Error::Exit)
        } else {
            Ok(())
        }
    };
    ffmpeg_next::init()?;
    let mut input = match input {
        Some(input) => input,
        None => format::input_with_interrupt(source, cancelled.clone())?,
    };
    check()?;
    let stream = input
        .streams()
        .best(media::Type::Audio)
        .ok_or(Error::StreamNotFound)?;
    let index = stream.index();
    let mut context = codec::context::Context::from_parameters(stream.parameters())?.decoder();
    context.set_packet_time_base(stream.time_base());
    let mut decoder = context.audio()?;
    let frames = u64::try_from(stream.duration()).unwrap_or(0);
    let reliable_length = match input.format().name() {
        "flac" => stream.parameters().id() == codec::Id::FLAC,
        "wav" => stream.parameters().id().name().starts_with("pcm_"),
        _ => false,
    };
    let mut envelope = if allow_projection
        && reliable_length
        && frames >= u64::from(width)
        && stream.time_base() == ffmpeg_next::Rational(1, decoder.rate() as i32)
    {
        Peaks::Projected(ProjectedPeaks::new(width, frames))
    } else {
        Peaks::Adaptive(Envelope::new(width))
    };
    discard_other_streams(&mut input, index);
    let sample = format::Sample::F32(format::sample::Type::Packed);
    let mut resampler: Option<resampling::Context> = None;
    let mut mix_levels = None;
    {
        let mut receive = |decoder: &mut codec::decoder::Audio| -> Result<(), Error> {
            loop {
                check()?;
                let mut decoded = frame::Audio::empty();
                match decoder.receive_frame(&mut decoded) {
                    Ok(()) => {
                        if decoded.channel_layout().is_empty() {
                            decoded.set_channel_layout(ChannelLayout::default(i32::from(
                                decoded.channels(),
                            )));
                        }
                        let definition = resampling::context::Definition {
                            format: decoded.format(),
                            channel_layout: decoded.channel_layout(),
                            rate: decoded.rate(),
                        };
                        let levels = downmix_levels(&decoded)?;
                        if resampler
                            .as_ref()
                            .is_none_or(|current| *current.input() != definition)
                            || levels != mix_levels
                        {
                            // Like the CLI's reinitialized audio filter, discard the old
                            // converter delay but keep the first frame's output rate.
                            let rate = resampler
                                .as_ref()
                                .map_or(decoded.rate(), |current| current.output().rate);
                            let mut options = ffmpeg_next::Dictionary::new();
                            if let Some(levels) = levels {
                                for (key, level) in
                                    ["clev", "slev", "lfe_mix_level"].into_iter().zip(levels)
                                {
                                    options.set(key, &level.to_string());
                                }
                            }
                            resampler = Some(resampling::Context::get_with(
                                definition.format,
                                definition.channel_layout,
                                definition.rate,
                                sample,
                                ChannelLayout::STEREO,
                                rate,
                                options,
                            )?);
                            mix_levels = levels;
                        }
                        let current = resampler.as_mut().expect("frame converter");
                        // Reserve the rate-converted input plus delayed output, so an
                        // upsampling segment cannot accumulate PCM inside swresample.
                        let count = (decoded.samples() as u64 * u64::from(current.output().rate))
                            .div_ceil(u64::from(current.input().rate))
                            + current.delay().map_or(0, |delay| delay.output as u64);
                        let mut converted =
                            frame::Audio::new(sample, count as usize, ChannelLayout::STEREO);
                        current.run(&decoded, &mut converted)?;
                        if converted.samples() != 0 {
                            envelope.push_stereo(&converted.data(0)[..converted.samples() * 8]);
                        }
                    }
                    Err(Error::Eof)
                    | Err(Error::Other {
                        errno: ffmpeg_next::error::EAGAIN,
                    }) => return Ok(()),
                    Err(error) => return Err(error),
                }
            }
        };
        loop {
            check()?;
            let mut packet = ffmpeg_next::Packet::empty();
            match packet.read(&mut input) {
                Ok(()) if packet.stream() == index => {
                    decoder.send_packet(&packet)?;
                    receive(&mut decoder)?;
                }
                Ok(()) => {}
                Err(Error::Eof) => break,
                Err(error) => return Err(error),
            }
        }
        decoder.send_eof()?;
        receive(&mut decoder)?;
    }
    while let Some(current) = resampler.as_mut() {
        let Some(delay) = current.delay() else {
            break;
        };
        check()?;
        let mut converted = frame::Audio::new(sample, delay.output as usize, ChannelLayout::STEREO);
        converted.set_rate(current.output().rate);
        let remaining = current.flush(&mut converted)?;
        if converted.samples() == 0 {
            break;
        }
        envelope.push_stereo(&converted.data(0)[..converted.samples() * 8]);
        if remaining.is_none() {
            break;
        }
    }
    Ok(envelope)
}

enum Peaks {
    Adaptive(Envelope),
    Projected(ProjectedPeaks),
}

impl Peaks {
    fn push_stereo(&mut self, pcm: &[u8]) {
        match self {
            Self::Adaptive(envelope) => envelope.push_stereo(pcm),
            Self::Projected(projection) => projection.push(pcm),
        }
    }
}

struct ProjectedPeaks {
    columns: Vec<f32>,
    frames: u64,
    position: u64,
    first_column: usize,
    bin: u64,
}

impl ProjectedPeaks {
    fn new(width: u32, frames: u64) -> Self {
        // Match the final power-of-two bin width of the streaming envelope,
        // including its compaction at exactly the limit.
        let limit = u64::from(width) * super::BINS_PER_COLUMN as u64;
        let bin = ((frames / limit) + 1).next_power_of_two();
        Self {
            columns: vec![0.; width as usize],
            frames,
            position: 0,
            first_column: 0,
            bin,
        }
    }

    fn push(&mut self, pcm: &[u8]) {
        let next = self.position + (pcm.len() / 8) as u64;
        let width = self.columns.len();
        let per_column = self.frames / width as u64;
        for column in self.first_column..width {
            // An adaptive bin spanning a column boundary contributes the same
            // peak to both neighbors. Reduce exactly those PCM ranges directly.
            let start = (column as u64 * per_column) / self.bin * self.bin;
            if start >= next {
                break;
            }
            let end = if column + 1 == width {
                self.frames
            } else {
                ((column as u64 + 1) * per_column).div_ceil(self.bin) * self.bin
            };
            let from = start.saturating_sub(self.position) as usize * 8;
            let to = end.min(next).saturating_sub(self.position) as usize * 8;
            self.columns[column] = self.columns[column].max(super::pcm_peak(&pcm[from..to]));
            if end <= next {
                self.first_column = column + 1;
            }
        }
        self.position = next;
    }
}

fn downmix_levels(decoded: &frame::Audio) -> Result<Option<[f64; 3]>, Error> {
    let Some(data) = decoded.side_data(frame::side_data::Type::DownMixInfo) else {
        return Ok(None);
    };
    // These are native-ABI doubles in decoder-owned AVDownmixInfo, not file-endian
    // bytes. Read fields by their bound ABI offsets without casting borrowed data.
    // Use regular stereo downmix levels, without selecting an Lt/Rt matrix.
    let offsets = [
        std::mem::offset_of!(ffmpeg_next::ffi::AVDownmixInfo, center_mix_level),
        std::mem::offset_of!(ffmpeg_next::ffi::AVDownmixInfo, surround_mix_level),
        std::mem::offset_of!(ffmpeg_next::ffi::AVDownmixInfo, lfe_mix_level),
    ];
    let mut levels = [0.0; 3];
    for (level, offset) in levels.iter_mut().zip(offsets) {
        let bytes = data
            .data()
            .get(offset..offset + 8)
            .ok_or(Error::InvalidData)?;
        *level = f64::from_ne_bytes(bytes.try_into().expect("double field"));
    }
    Ok(Some(levels))
}

#[cfg(test)]
#[path = "native_tests.rs"]
mod tests;
