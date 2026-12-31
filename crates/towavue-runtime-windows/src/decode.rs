use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;

use ffmpeg::codec;
use ffmpeg::format::{self, Pixel, Sample};
use ffmpeg::frame;
use ffmpeg::media::Type;
use ffmpeg::software::resampling;
use ffmpeg::software::scaling::{self, flag::Flags};
use ffmpeg::{ChannelLayout, Rational, Rescale, Rounding};
use ffmpeg_next as ffmpeg;
use thiserror::Error;
use towavue_core::{AudioTrackId, MediaTime, TimeRange, VideoTrackId};
pub(crate) mod video_tracks;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::core::Interface;

use crate::{GraphicsDevice, VideoOrientation};

mod audio_checkpoints;
mod audio_inline;
mod audio_tracks;
mod hardware_preroll;
mod hardware_reuse;
mod verified_pcm;
mod verified_video_probe;
pub use audio_tracks::probe_audio_tracks;
pub(crate) mod frame_png;
#[cfg(test)]
pub(crate) use frame_png::verification::with_encoder_observer;
mod frame_step;
mod packet_samples;
mod video_preroll;
use audio_checkpoints::AudioCheckpoints;
pub use frame_png::{edited_video_frame_png, source_video_frame_png};
pub use frame_step::{FrameStepCache, adjacent_video_frame};
use packet_samples::PacketSamples;
use video_preroll::PrerollVideoFrame;
mod preview_frames;
#[cfg(test)]
pub(crate) use preview_frames::preview_video_frames;
pub(crate) use preview_frames::preview_video_frames_for_track;
#[cfg(test)]
pub(crate) use preview_frames::{PREVIEW_WORK, REUSE_PREVIEW_GOP};
mod audio_recovery;
#[cfg(test)]
pub(crate) mod audio_seek_comparison;
#[cfg(test)]
mod audio_seek_tests;
#[cfg(test)]
mod playback_audio_input_tests;
#[cfg(test)]
mod preroll_pacing_tests;
#[cfg(test)]
mod seek_contention_tests;
#[cfg(test)]
mod video_seek_cost_tests;

const OUTPUT_AUDIO_CHANNELS: usize = 2;
const BYTES_PER_F32: usize = size_of::<f32>();
const PACKET_QUEUE_CAPACITY: usize = 32;
const DECODED_QUEUE_CAPACITY: usize = 2;

/// One tightly packed RGBA frame produced by software decoding.
#[derive(Debug)]
pub struct VideoFrame {
    pub presentation_time: MediaTime,
    /// Positive source frame duration, when the decoder supplies one.
    pub duration: Option<Duration>,
    pub width: u32,
    pub height: u32,
    pub pixel_aspect: f32,
    pub orientation: VideoOrientation,
    pub rgba: Vec<u8>,
}

/// Runtime-only owner of a decoded or independently retained D3D11 surface.
pub(crate) struct HardwareVideoFrame {
    pub(crate) presentation_time: MediaTime,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixel_aspect: f32,
    pub(crate) orientation: VideoOrientation,
    pub(crate) transfer: VideoTransfer,
    backing: HardwareFrameBacking,
}

enum HardwareFrameBacking {
    Decoded(frame::Video),
    Retained(ID3D11Texture2D, u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum VideoTransfer {
    Sdr,
    Pq,
    Hlg,
}

impl HardwareVideoFrame {
    fn pixels_omitted(&self) -> bool {
        matches!(&self.backing, HardwareFrameBacking::Decoded(frame) if hardware_preroll::omitted(frame))
    }

    pub(crate) fn texture_and_slice(&self) -> Option<(*mut std::ffi::c_void, u32)> {
        if self.pixels_omitted() {
            return None;
        }
        let frame = match &self.backing {
            HardwareFrameBacking::Decoded(frame) => frame,
            HardwareFrameBacking::Retained(texture, _) => return Some((texture.as_raw(), 0)),
        };
        // AV_PIX_FMT_D3D11 defines data[0] as ID3D11Texture2D* and data[1]
        // as an integer array-slice index. The AVFrame keeps the texture alive.
        unsafe {
            let frame = frame.as_ptr();
            let texture: *mut std::ffi::c_void = (*frame).data[0].cast();
            (!texture.is_null()).then_some((texture, (*frame).data[1] as usize as u32))
        }
    }

    pub(crate) fn retain_surface(
        &mut self,
        device: &GraphicsDevice,
    ) -> Result<u64, crate::RenderError> {
        if let HardwareFrameBacking::Retained(_, bytes) = self.backing {
            return Ok(bytes);
        }
        // Replace ownership only after allocation and submission succeed. Dropping the
        // AVFrame then releases its pool reference; D3D11 retains in-flight copy resources.
        let (texture, bytes) = device.copy_video_surface(self)?;
        self.backing = HardwareFrameBacking::Retained(texture, bytes);
        Ok(bytes)
    }
}

pub(crate) enum RuntimeDecodeOutput {
    Video(HardwareVideoFrame),
}

pub(crate) enum ParallelRuntimeDecodeOutput {
    Item(RuntimeDecodeOutput),
    VideoFinished,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum DecodeStream {
    Video,
    Audio,
}

/// The fixed packed sample layout supplied to WASAPI for one stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// One packed interleaved f32 audio block.
#[derive(Debug)]
pub struct AudioChunk {
    pub presentation_time: MediaTime,
    pub format: AudioFormat,
    pub frames: usize,
    pub bytes: Vec<u8>,
}

/// A decoded item delivered to the presentation and audio queues.
#[derive(Debug)]
pub enum DecodeOutput {
    Video(VideoFrame),
    Audio(AudioChunk),
}

pub(crate) enum ParallelSoftwareDecodeOutput {
    Item(DecodeOutput),
    AudioSkipped(MediaTime, MediaTime),
    VideoFinished,
    AudioFinished,
}

/// Counters returned after natural EOF or the requested playback range ends.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DecodeSummary {
    pub video_frames: u64,
    pub audio_frames: u64,
}

/// A failure in the M1 software decode path.
#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("could not extract video frame: {0}")]
    FrameImage(#[source] crate::FrameImageFailure),
    #[error("frame stepping requires video presentation timestamps")]
    MissingVideoTimestamp,
    #[error("video display matrix is not a supported quarter-turn or reflection")]
    UnsupportedOrientation,
    #[error("FFmpeg failed: {0}")]
    Ffmpeg(#[from] ffmpeg::Error),
    #[error("the input has no decodable audio or video stream")]
    NoMediaStream,
    #[error("the selected audio track is not present in this source")]
    AudioTrackUnavailable,
    #[error("the selected video track is not present in this source")]
    VideoTrackUnavailable,
    #[error("decoded frame dimensions exceed the addressable buffer size")]
    FrameTooLarge,
    #[error("the output consumer stopped accepting decoded data")]
    ConsumerClosed,
    #[error("D3D11VA is unavailable: {0}")]
    HardwareUnavailable(String),
    #[error("the selected video frame requires ordinary decoding")]
    PrerollUnavailable,
    #[error("a decode worker could not start: {0}")]
    WorkerStart(#[from] std::io::Error),
    #[error("a decode worker panicked")]
    WorkerPanicked,
}

enum ParallelDecodeOutput {
    SoftwareVideo(VideoFrame),
    SoftwarePreroll(PrerollVideoFrame),
    HardwareVideo(HardwareVideoFrame),
    Audio(AudioChunk),
    AudioSkipped(MediaTime, MediaTime),
    VideoFinished,
    AudioFinished,
    Failed(DecodeError),
}

enum ParallelVideoPipeline {
    Software(VideoPipeline),
    Hardware(HardwareVideoPipeline),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AudioSeekPolicy {
    Exact,
    Playback,
}

struct StreamConfig {
    quantized_audio_timestamps: bool,
    index: usize,
    time_base: Rational,
    parameters: codec::Parameters,
    display_matrix: Option<Vec<u8>>,
}

impl StreamConfig {
    fn has_sample_timestamps(&self) -> bool {
        // SAFETY: Parameters retains this allocation; this read neither mutates
        // native state nor lets its pointer escape the owning configuration.
        let rate = unsafe { (*self.parameters.as_ptr()).sample_rate };
        !self.quantized_audio_timestamps
            && rate > 0
            && i64::from(self.time_base.numerator()) * i64::from(rate)
                <= i64::from(self.time_base.denominator())
    }

    fn sample_preroll(&self, target: MediaTime) -> Option<(MediaTime, PrerollSamples)> {
        // Parameters owns (or retains its stream owner for) this valid allocation.
        // This immutable borrow neither mutates native state nor lets a pointer escape.
        let parameters = unsafe { &*self.parameters.as_ptr() };
        if target <= MediaTime::ZERO
            || parameters.sample_rate <= 0
            || parameters.ch_layout.nb_channels <= 0
            || self.has_sample_timestamps()
        {
            return Option::None;
        }
        use codec::Id::*;
        if let Some(source) = self.independent_samples() {
            return Some((target, source));
        }
        if matches!(self.parameters.id(), VORBIS | OPUS) {
            let warmup = target.saturating_sub(Duration::from_millis(250));
            return (warmup > MediaTime::ZERO).then_some((
                warmup,
                if self.parameters.id() == OPUS {
                    PrerollSamples::Opus
                } else {
                    PrerollSamples::Vorbis
                },
            ));
        }
        if self.parameters.id() == AAC
            && parameters.profile == ffmpeg::ffi::AV_PROFILE_AAC_LOW
            && matches!(parameters.frame_size, 960 | 1024)
        {
            let warmup = target.saturating_sub(Duration::from_millis(250));
            return (warmup > MediaTime::ZERO).then_some((
                warmup,
                PrerollSamples::AacLc(parameters.frame_size as usize),
            ));
        }
        Option::None
    }

    fn seek_preroll(
        &self,
        target: MediaTime,
        policy: AudioSeekPolicy,
    ) -> Option<(MediaTime, PrerollSamples)> {
        let exact = self.sample_preroll(target);
        // Listening can accept sub-millisecond container rounding. Keep
        // coarse/unknown time bases, other codecs and exact consumers on the
        // precise sample axis. The ordinary compressed seek still
        // warms the decoder for 250 ms; it must not seed exact checkpoints.
        if policy == AudioSeekPolicy::Playback
            && matches!(exact, Some((_, PrerollSamples::AacLc(_))))
            && self.time_base.numerator() > 0
            && i64::from(self.time_base.numerator()) * 1000
                <= i64::from(self.time_base.denominator())
        {
            None
        } else {
            exact
        }
    }

    fn independent_samples(&self) -> Option<PrerollSamples> {
        // SAFETY: the configuration owns these immutable codec parameters.
        let parameters = unsafe { &*self.parameters.as_ptr() };
        if parameters.sample_rate <= 0 || parameters.ch_layout.nb_channels <= 0 {
            return Option::None;
        }
        use codec::Id::*;
        if self.parameters.id() == FLAC {
            return Some(PrerollSamples::Flac);
        }
        let sample_bytes = match self.parameters.id() {
            PCM_U8 | PCM_S8 => 1,
            PCM_S16LE | PCM_S16BE | PCM_U16LE | PCM_U16BE => 2,
            PCM_S24LE | PCM_S24BE | PCM_U24LE | PCM_U24BE => 3,
            PCM_S32LE | PCM_S32BE | PCM_U32LE | PCM_U32BE | PCM_F32LE | PCM_F32BE => 4,
            PCM_S64LE | PCM_S64BE | PCM_F64LE | PCM_F64BE => 8,
            _ => return Option::None,
        };
        Some(PrerollSamples::Pcm(
            sample_bytes * parameters.ch_layout.nb_channels as usize,
        ))
    }
}

enum ParallelVideoConfig {
    Software(StreamConfig),
    Hardware(StreamConfig, GraphicsDevice),
}

struct VideoPipeline {
    stream_index: usize,
    time_base: Rational,
    decoder: codec::decoder::Video,
    scaler: scaling::Context,
    orientation: VideoOrientation,
}

struct HardwareVideoPipeline {
    preroll: Option<hardware_preroll::Policy>,
    #[cfg(test)]
    creation_id: u64,
    time_base: Rational,
    decoder: codec::decoder::Video,
    transfer: VideoTransfer,
    orientation: VideoOrientation,
}

impl HardwareVideoPipeline {
    fn receive(
        &mut self,
        emit: &mut impl FnMut(RuntimeDecodeOutput) -> bool,
        summary: &mut DecodeSummary,
    ) -> Result<(), DecodeError> {
        loop {
            let mut decoded = frame::Video::empty();
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    if decoded.format() != Pixel::D3D11 {
                        return Err(DecodeError::HardwareUnavailable(format!(
                            "decoder selected {:?} instead of D3D11",
                            decoded.format()
                        )));
                    }
                    if let Some(policy) = &mut self.preroll {
                        policy.receive(
                            &decoded,
                            timestamp_to_media_time(decoded.timestamp(), self.time_base),
                        )?;
                    } else if hardware_preroll::omitted(&decoded) {
                        return Err(DecodeError::PrerollUnavailable);
                    }
                    let output = HardwareVideoFrame {
                        presentation_time: timestamp_to_media_time(
                            decoded.timestamp(),
                            self.time_base,
                        ),
                        width: decoded.width(),
                        height: decoded.height(),
                        pixel_aspect: pixel_aspect(decoded.aspect_ratio()),
                        orientation: frame_orientation(&decoded, self.orientation)?,
                        transfer: video_transfer(&decoded).unwrap_or(self.transfer),
                        backing: HardwareFrameBacking::Decoded(decoded),
                    };
                    if !emit(RuntimeDecodeOutput::Video(output)) {
                        return Err(DecodeError::ConsumerClosed);
                    }
                    summary.video_frames += 1;
                }
                Err(error) if decoder_is_drained(error) => return Ok(()),
                Err(error) if summary.video_frames == 0 => {
                    return Err(DecodeError::HardwareUnavailable(error.to_string()));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

fn video_transfer(frame: &frame::Video) -> Option<VideoTransfer> {
    classify_transfer(frame.color_transfer_characteristic())
}

fn frame_orientation(
    frame: &frame::Video,
    fallback: VideoOrientation,
) -> Result<VideoOrientation, DecodeError> {
    frame
        .side_data(ffmpeg::util::frame::side_data::Type::DisplayMatrix)
        .map_or(Ok(fallback), |data| {
            VideoOrientation::from_bytes(Some(data.data()))
        })
}

fn classify_transfer(
    characteristic: ffmpeg::color::TransferCharacteristic,
) -> Option<VideoTransfer> {
    match characteristic {
        ffmpeg::color::TransferCharacteristic::SMPTE2084 => Some(VideoTransfer::Pq),
        ffmpeg::color::TransferCharacteristic::ARIB_STD_B67 => Some(VideoTransfer::Hlg),
        ffmpeg::color::TransferCharacteristic::Unspecified => None,
        _ => Some(VideoTransfer::Sdr),
    }
}

impl VideoPipeline {
    fn receive(
        &mut self,
        emit: &mut impl FnMut(DecodeOutput) -> bool,
        summary: &mut DecodeSummary,
    ) -> Result<(), DecodeError> {
        loop {
            let mut decoded = frame::Video::empty();
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    let mut rgba = frame::Video::empty();
                    self.scaler.run(&decoded, &mut rgba)?;
                    let output =
                        copy_video_frame(&decoded, &rgba, self.time_base, self.orientation)?;
                    if !emit(DecodeOutput::Video(output)) {
                        return Err(DecodeError::ConsumerClosed);
                    }
                    summary.video_frames += 1;
                }
                Err(error) if decoder_is_drained(error) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    }
}

#[derive(Clone, Copy)]
enum PrerollSamples {
    Pcm(usize),
    Flac,
    Vorbis,
    Opus,
    AacLc(usize),
}

struct AudioPipeline {
    quantized_timestamps: bool,
    stream_index: usize,
    time_base: Rational,
    decoder: codec::decoder::Audio,
    resampler: resampling::Context,
    output_format: AudioFormat,
    next_presentation_time: MediaTime,
    next_sample: i64,
    sample_preroll: Option<(MediaTime, PrerollSamples)>,
    packet_samples: Option<PacketSamples>,
}

impl AudioPipeline {
    fn skip_sample_preroll(&mut self, packet: &ffmpeg::Packet) -> Result<bool, DecodeError> {
        let Some((target, source)) = self.sample_preroll else {
            return Ok(false);
        };
        // Decode AAC/Opus initial padding and first actual output before counting.
        // This establishes both the real sample anchor and decoder priming state.
        if matches!(source, PrerollSamples::AacLc(_) | PrerollSamples::Opus)
            && self.next_sample == ffmpeg::ffi::AV_NOPTS_VALUE
        {
            return Ok(false);
        }
        // Skip-sample or parameter-change side data can alter decoded sample
        // counts. Let the decoder handle this packet and the remaining prefix;
        // the Vorbis parser accepts only its exact full first-packet priming skip.
        if !matches!(source, PrerollSamples::Vorbis) && packet.side_data().next().is_some() {
            self.sample_preroll = None;
            return Ok(false);
        }
        let samples = match source {
            PrerollSamples::Pcm(frame_bytes) => {
                if !packet.size().is_multiple_of(frame_bytes) {
                    return Err(ffmpeg::Error::InvalidData.into());
                }
                packet.size() / frame_bytes
            }
            PrerollSamples::AacLc(samples) => {
                // AAC-LC's declared access-unit length is usable only while
                // the demuxed packet duration agrees with its rounded interval.
                // Leave metadata/other leading elements to the decoder.
                let sample_base = Rational(1, self.decoder.rate() as i32);
                let low =
                    (samples as i64).rescale_with(sample_base, self.time_base, Rounding::Down);
                let high = (samples as i64).rescale_with(sample_base, self.time_base, Rounding::Up);
                let rounding = if self.quantized_timestamps {
                    1_i64.rescale_with(Rational(1, 1000), self.time_base, Rounding::Up)
                } else {
                    0
                };
                if self.decoder.frame_size() as usize != samples
                    || self.decoder.profile() != codec::Profile::AAC(codec::profile::AAC::Low)
                    || packet.size() == 0
                    || !packet
                        .data()
                        .and_then(|data| data.first())
                        .is_some_and(|byte| matches!(byte >> 5, 0 | 1 | 3))
                    || packet.duration() <= 0
                    || !(low.saturating_sub(rounding)..=high.saturating_add(rounding))
                        .contains(&packet.duration())
                {
                    self.sample_preroll = None;
                    return Ok(false);
                }
                samples
            }
            PrerollSamples::Flac | PrerollSamples::Vorbis | PrerollSamples::Opus => {
                let Some(samples) = self
                    .packet_samples
                    .as_mut()
                    .and_then(|parser| parser.samples(&mut self.decoder, packet))
                else {
                    self.sample_preroll = None;
                    return Ok(false);
                };
                samples
            }
        };
        if samples == 0 && matches!(source, PrerollSamples::Vorbis) {
            return Ok(true);
        }
        // PCM sizes and codec frame information give counts despite rounded PTS.
        // Count the prefix without decoding it; reuse the sequential timestamp/gap
        // rules instead of assuming equally sized packets or a PTS-aligned phase.
        let previous = self.next_sample;
        self.sample_presentation_time(packet.pts(), samples);
        let target_sample = target.as_nanoseconds().rescale_with(
            (1, 1_000_000_000),
            (1, self.decoder.rate() as i32),
            Rounding::Up,
        );
        if self.next_sample <= target_sample {
            return Ok(true);
        }
        // A newly started Vorbis decoder discards this warm-up packet. Keep its
        // counted endpoint so the following decoded packet retains sample phase.
        if !matches!(source, PrerollSamples::Vorbis) {
            self.next_sample = previous;
        }
        self.sample_preroll = None;
        Ok(false)
    }

    fn sample_presentation_time(&mut self, timestamp: Option<i64>, samples: usize) -> MediaTime {
        let sample_base = Rational(1, self.output_format.sample_rate as i32);
        if self.quantized_timestamps
            && self.next_sample != ffmpeg::ffi::AV_NOPTS_VALUE
            && let Some(timestamp) = timestamp
        {
            let measured = timestamp.rescale(self.time_base, sample_base);
            let tolerance = i64::from(self.output_format.sample_rate.div_ceil(1000));
            if measured.abs_diff(self.next_sample) <= tolerance as u64 {
                // The index proves a rounded timestamp grid, not missing PCM.
                // Keep contiguous decoded samples; larger actual gaps still use
                // the ordinary timestamp path below. Preserve the initial phase.
                let sample = self.next_sample;
                self.next_sample = sample.saturating_add(samples as i64);
                return timestamp_to_media_time(Some(sample), sample_base);
            }
        }
        let sample = if let Some(timestamp) = timestamp {
            if self.next_sample != ffmpeg::ffi::AV_NOPTS_VALUE
                && timestamp
                    > self
                        .next_sample
                        .rescale_with(sample_base, self.time_base, Rounding::Up)
            {
                self.next_sample = ffmpeg::ffi::AV_NOPTS_VALUE;
            }
            // The worker exclusively owns next_sample for this pipeline. FFmpeg borrows
            // its valid mutable pointer only for this call and retains nothing. Decoded
            // timestamps exclude AV_NOPTS_VALUE; sample counts are non-negative i32 values.
            unsafe {
                ffmpeg::ffi::av_rescale_delta(
                    self.time_base.into(),
                    timestamp,
                    sample_base.into(),
                    samples as i32,
                    &mut self.next_sample,
                    sample_base.into(),
                )
            }
        } else {
            let sample = if self.next_sample == ffmpeg::ffi::AV_NOPTS_VALUE {
                0
            } else {
                self.next_sample
            };
            self.next_sample = sample.saturating_add(samples as i64);
            sample
        };
        timestamp_to_media_time(Some(sample), sample_base)
    }

    fn receive(
        &mut self,
        emit: &mut impl FnMut(DecodeOutput) -> bool,
        summary: &mut DecodeSummary,
    ) -> Result<(), DecodeError> {
        loop {
            let mut decoded = frame::Audio::empty();
            match self.decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    let presentation_time =
                        self.sample_presentation_time(decoded.timestamp(), decoded.samples());
                    let mut converted = frame::Audio::empty();
                    // Match the default layout used at resampler setup when PCM supplies
                    // only a channel count. Preserve explicitly declared speaker layouts.
                    if decoded.channel_layout().is_empty() {
                        decoded.set_channel_layout(ChannelLayout::default(i32::from(
                            decoded.channels(),
                        )));
                    }
                    self.resampler.run(&decoded, &mut converted)?;
                    self.next_presentation_time =
                        presentation_time.saturating_add(Duration::from_secs_f64(
                            converted.samples() as f64 / self.output_format.sample_rate as f64,
                        ));
                    emit_audio_frame(
                        &converted,
                        presentation_time,
                        self.output_format,
                        emit,
                        summary,
                    )?;
                }
                Err(error) if decoder_is_drained(error) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    }

    fn flush_resampler(
        &mut self,
        emit: &mut impl FnMut(DecodeOutput) -> bool,
        summary: &mut DecodeSummary,
    ) -> Result<(), DecodeError> {
        while let Some(delay) = self.resampler.delay() {
            let mut converted = frame::Audio::new(
                Sample::F32(ffmpeg::format::sample::Type::Packed),
                delay.output as usize,
                ChannelLayout::STEREO,
            );
            converted.set_rate(self.output_format.sample_rate);
            let remaining = self.resampler.flush(&mut converted)?;
            emit_audio_frame(
                &converted,
                self.next_presentation_time,
                self.output_format,
                emit,
                summary,
            )?;
            self.next_presentation_time =
                self.next_presentation_time
                    .saturating_add(Duration::from_secs_f64(
                        converted.samples() as f64 / self.output_format.sample_rate as f64,
                    ));
            if remaining.is_none() {
                break;
            }
        }
        Ok(())
    }
}

pub fn decode_file(
    path: &Path,
    emit: impl FnMut(DecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    decode_file_from(path, MediaTime::ZERO, emit)
}

pub(crate) fn decode_file_from(
    path: &Path,
    minimum_time: MediaTime,
    mut emit: impl FnMut(DecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    ffmpeg::init()?;
    let mut input = format::input(path)?;
    let origin = input_origin(&input);
    let mut video = create_video_pipeline(&input)?;
    let mut audio = create_audio_pipeline(&input)?;
    if video.is_none() && audio.is_none() {
        return Err(DecodeError::NoMediaStream);
    }
    seek_input(&mut input, minimum_time, video.is_some(), &|| false)?;
    let mut filtered_emit = |output| {
        let presentation_time = match &output {
            DecodeOutput::Video(frame) => frame.presentation_time,
            DecodeOutput::Audio(chunk) => chunk.presentation_time,
        };
        minimum_time > MediaTime::ZERO && presentation_time < minimum_time || emit(output)
    };

    let mut summary = DecodeSummary::default();
    for (stream, mut packet) in input.packets() {
        normalize_packet_time(&mut packet, stream.time_base(), origin);
        if let Some(pipeline) = video.as_mut()
            && stream.index() == pipeline.stream_index
        {
            pipeline.decoder.send_packet(&packet)?;
            pipeline.receive(&mut filtered_emit, &mut summary)?;
        } else if let Some(pipeline) = audio.as_mut()
            && stream.index() == pipeline.stream_index
        {
            pipeline.decoder.send_packet(&packet)?;
            pipeline.receive(&mut filtered_emit, &mut summary)?;
        }
    }

    if let Some(pipeline) = video.as_mut() {
        pipeline.decoder.send_eof()?;
        pipeline.receive(&mut filtered_emit, &mut summary)?;
    }
    if let Some(pipeline) = audio.as_mut() {
        pipeline.decoder.send_eof()?;
        pipeline.receive(&mut filtered_emit, &mut summary)?;
        pipeline.flush_resampler(&mut filtered_emit, &mut summary)?;
    }

    Ok(summary)
}

#[cfg(test)]
pub(crate) fn decode_file_parallel(
    path: &Path,
    minimum_time: MediaTime,
    maximum_time: Option<MediaTime>,
    stream: Option<DecodeStream>,
    emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    decode_file_parallel_cancellable(path, minimum_time, maximum_time, stream, &|| false, emit)
}

#[cfg(test)]
pub(crate) fn decode_file_parallel_cancellable(
    path: &Path,
    minimum_time: MediaTime,
    maximum_time: Option<MediaTime>,
    stream: Option<DecodeStream>,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    let mut input = ParallelInput::open(path, cancelled)?;
    input.single_use_audio = stream == Some(DecodeStream::Audio);
    input.decode_software(minimum_time, maximum_time, stream, cancelled, emit)
}

pub(crate) fn decode_audio_track_cancellable(
    path: &Path,
    track: Option<AudioTrackId>,
    minimum_time: MediaTime,
    maximum_time: Option<MediaTime>,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    let mut input = ParallelInput::open_audio_track(path, track, cancelled)?;
    input.single_use_audio = true;
    input.decode_software(
        minimum_time,
        maximum_time,
        Some(DecodeStream::Audio),
        cancelled,
        emit,
    )
}

/// Unit-rate listening only. Waveform/export consumers keep the exact
/// entry points; tempo-changing playback also keeps exact decoding.
pub(crate) fn decode_playback_audio_track_cancellable(
    path: &Path,
    track: Option<AudioTrackId>,
    minimum_time: MediaTime,
    maximum_time: Option<MediaTime>,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    let mut input = ParallelInput::open_audio_track(path, track, cancelled)?;
    input.single_use_audio = true;
    input.decode_playback_audio(minimum_time, maximum_time, cancelled, emit)
}

/// Decode ordered retained intervals on one continuous sample axis. The audio worker
/// may count independently decodable packets in gaps; other codecs decode normally.
/// Intervals are ordered, non-overlapping hints, not output clipping: callers still
/// clip boundary chunks and discard gaps before applying their timeline edits.
pub(crate) fn decode_audio_intervals_cancellable(
    path: &Path,
    minimum_time: MediaTime,
    maximum_time: MediaTime,
    intervals: &[TimeRange],
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: impl FnMut(AudioChunk) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    decode_audio_intervals_with_policy(
        path,
        minimum_time,
        maximum_time,
        intervals,
        AudioSeekPolicy::Exact,
        cancelled,
        emit,
    )
}

pub(crate) fn decode_audio_intervals_with_policy(
    path: &Path,
    minimum_time: MediaTime,
    maximum_time: MediaTime,
    intervals: &[TimeRange],
    policy: AudioSeekPolicy,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: impl FnMut(AudioChunk) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    decode_audio_track_intervals_with_policy(
        path,
        None,
        minimum_time,
        maximum_time,
        intervals,
        policy,
        cancelled,
        emit,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_audio_track_intervals_with_policy(
    path: &Path,
    track: Option<AudioTrackId>,
    minimum_time: MediaTime,
    maximum_time: MediaTime,
    intervals: &[TimeRange],
    policy: AudioSeekPolicy,
    cancelled: &(dyn Fn() -> bool + Sync),
    mut emit: impl FnMut(AudioChunk) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    ParallelInput::open_audio_track(path, track, cancelled)?.decode(
        None,
        minimum_time,
        Some(maximum_time),
        Some(DecodeStream::Audio),
        intervals,
        policy,
        cancelled,
        |output| match output {
            ParallelDecodeOutput::Audio(chunk) => emit(chunk),
            ParallelDecodeOutput::AudioFinished => true,
            _ => unreachable!("audio-only decode output is handled internally"),
        },
    )
}

/// Restrict an exclusively owned, single-purpose input after stream selection.
/// Do not use on a reusable audio/video input without restoring its stream policies.
pub(crate) fn discard_other_streams(input: &mut format::context::Input, selected: usize) {
    for mut stream in input.streams_mut() {
        if stream.index() != selected {
            // The worker exclusively owns this input and its live streams. Set
            // discard before reading packets so demuxers can skip their payloads;
            // leave the chosen stream's policy and probe buffers intact.
            unsafe {
                (*stream.as_mut_ptr()).discard = ffmpeg::ffi::AVDiscard::AVDISCARD_ALL;
            }
        }
    }
}

/// An exclusively owned demux input, moved back to its session after workers join.
/// Packet queues and software decoders are per run. Interrupted H.264/HEVC/VP9/
/// AV1 hardware playback may return one decoder after every worker has joined;
/// source, stream and device guards restrict it to the next compatible run.
pub(crate) struct ParallelInput {
    input: format::context::Input,
    // Immutable for this input's lifetime, so scalar audio checkpoints can never
    // be reused for a different track with the same path and packet timestamps.
    audio_track: Option<AudioTrackId>,
    video_track: Option<VideoTrackId>,
    pub(crate) frame_source: Option<std::sync::Arc<crate::export::frame::FrameSource>>,
    started: bool,
    // Fresh path wrappers drop the input after their run. PlaybackAudioInput also
    // enables this within a run, restoring stream policies after workers join.
    single_use_audio: bool,
    recover_corrupt_audio: bool,
    audio_checkpoints: AudioCheckpoints,
    retained_hardware: Option<hardware_reuse::Retained>,
}

/// A single track's demux input handed back only after its decode workers join.
/// Decoders, resamplers and PCM queues remain per-run. Natural completion closes
/// the demux input; only verified PCM identity/parameters may survive to reopen.
/// No stream borrow, file handle or sample payload survives in that proof.
pub(crate) struct PlaybackAudioInput {
    input: Option<ParallelInput>,
    verified: Option<verified_pcm::VerifiedPcm>,
    verified_video: Option<verified_video_probe::Proof>,
    path: std::path::PathBuf,
    track: Option<AudioTrackId>,
}

impl PlaybackAudioInput {
    pub(crate) fn open(
        path: &Path,
        track: Option<AudioTrackId>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, DecodeError> {
        let mut owner = Self {
            input: None,
            verified: None,
            verified_video: None,
            path: path.to_owned(),
            track,
        };
        owner.reopen(cancelled)?;
        Ok(owner)
    }

    pub(crate) fn matches_track(&self, track: Option<AudioTrackId>) -> bool {
        self.track == track
    }

    fn reopen(&mut self, cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), DecodeError> {
        let (input, verified) = if verified_video_probe::candidate(&self.path) {
            let (input, proof) =
                verified_video_probe::open(&self.path, self.verified_video.take(), cancelled)?;
            self.verified_video = proof;
            (input, None)
        } else {
            verified_pcm::open(&self.path, self.verified.take(), cancelled)?
        };
        audio_tracks::selected_config(&input, self.track)?;
        let mut input = ParallelInput::from_input(&self.path, input);
        input.audio_track = self.track;
        self.input = Some(input);
        self.verified = verified;
        Ok(())
    }

    pub(crate) fn release_completed(mut self) -> Option<Self> {
        self.input = None;
        if self.verified.is_none() && self.verified_video.is_none() {
            return None;
        }
        Some(self)
    }

    pub(crate) fn decode(
        &mut self,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        policy: AudioSeekPolicy,
        cancelled: &(dyn Fn() -> bool + Sync),
        emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        // Matroska's indexed seek clamps requests to its first index timestamp.
        // Negative-time packets before that point are available on initial read,
        // but cannot be recovered by the retained input's rewind. Audio may need
        // that prefix for sample-accurate seeks even at positive target times.
        // Previous scoped workers are joined before this exclusive method runs.
        // Close the old owner and recreate decoder/checkpoint state through the
        // ordinary guarded open path; never synthesize or discard leading PCM.
        if self.input.as_ref().is_some_and(|input| {
            input.started
                && input_origin(&input.input) < 0
                && input.input.format().name() == "matroska,webm"
        }) {
            self.input = None;
        }
        if self.input.is_none() {
            self.reopen(cancelled)?;
        }
        let input = self.input.as_mut().expect("opened playback input");
        // Preserve the fresh input's seek-anchor policy on every run. Discarding
        // video before the next seek can change the demuxer's chosen anchor.
        // SAFETY: this input exclusively owns its streams, and no workers exist
        // until decode starts. Its scoped workers are joined before restoration.
        let discard: Vec<_> = input
            .input
            .streams()
            .map(|stream| unsafe { (*stream.as_ptr()).discard })
            .collect();
        input.single_use_audio = true;
        input.recover_corrupt_audio = true;
        let result = input.decode_software_with_policy(
            minimum_time,
            maximum_time,
            Some(DecodeStream::Audio),
            policy,
            cancelled,
            emit,
        );
        input.single_use_audio = false;
        input.recover_corrupt_audio = false;
        for (mut stream, policy) in input.input.streams_mut().zip(discard) {
            // SAFETY: all per-run workers have joined; the owning input and its
            // stable stream indices remain live. The owner discards us on panic.
            unsafe { (*stream.as_mut_ptr()).discard = policy };
        }
        result
    }
}

impl ParallelInput {
    fn open_audio_track(
        path: &Path,
        track: Option<AudioTrackId>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, DecodeError> {
        let mut input = Self::open(path, cancelled)?;
        audio_tracks::selected_config(&input.input, track)?;
        input.audio_track = track;
        Ok(input)
    }

    /// Only playback video needs frame-export identity. Other decode consumers
    /// retain their existing open path and do not acquire an extra file lease.
    pub(crate) fn open_tracked_video(
        path: &Path,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, DecodeError> {
        check_cancelled(cancelled)?;
        let lease = crate::export::frame::SourceLease::open(path).ok();
        let mut input = Self::open(path, cancelled)?;
        if let Some(lease) = lease.filter(|lease| lease.verify_path().is_ok()) {
            input.frame_source = Some(std::sync::Arc::clone(&lease.source));
        }
        Ok(input)
    }

    pub(crate) fn open_tracked_video_track(
        path: &Path,
        track: Option<VideoTrackId>,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, DecodeError> {
        let mut input = Self::open_tracked_video(path, cancelled)?;
        video_tracks::selected_stream(&input.input, track)?;
        input.video_track = track;
        Ok(input)
    }

    pub(crate) fn matches_video_track(&self, track: Option<VideoTrackId>) -> bool {
        self.video_track == track
    }

    pub(crate) fn open(
        path: &Path,
        cancelled: &(dyn Fn() -> bool + Sync),
    ) -> Result<Self, DecodeError> {
        check_cancelled(cancelled)?;
        ffmpeg::init()?;
        #[cfg(feature = "presentation-verification")]
        let probe = crate::burst_verification::InputProbeTrace::start(path);
        let input = format::input(path)?;
        #[cfg(feature = "presentation-verification")]
        drop(probe);
        check_cancelled(cancelled)?;
        Ok(Self::from_input(path, input))
    }

    fn from_input(path: &Path, input: format::context::Input) -> Self {
        Self {
            input,
            audio_track: None,
            video_track: None,
            frame_source: None,
            started: false,
            single_use_audio: false,
            recover_corrupt_audio: false,
            audio_checkpoints: AudioCheckpoints::new(path),
            retained_hardware: None,
        }
    }

    pub(crate) fn decode_software(
        &mut self,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        stream: Option<DecodeStream>,
        cancelled: &(dyn Fn() -> bool + Sync),
        emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        self.decode_software_with_policy(
            minimum_time,
            maximum_time,
            stream,
            AudioSeekPolicy::Exact,
            cancelled,
            emit,
        )
    }

    fn decode_playback_audio(
        &mut self,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        cancelled: &(dyn Fn() -> bool + Sync),
        emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        self.decode_software_with_policy(
            minimum_time,
            maximum_time,
            Some(DecodeStream::Audio),
            AudioSeekPolicy::Playback,
            cancelled,
            emit,
        )
    }

    fn decode_software_with_policy(
        &mut self,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        stream: Option<DecodeStream>,
        audio_seek: AudioSeekPolicy,
        cancelled: &(dyn Fn() -> bool + Sync),
        mut emit: impl FnMut(ParallelSoftwareDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        self.decode(
            None,
            minimum_time,
            maximum_time,
            stream,
            &[],
            audio_seek,
            cancelled,
            |output| match output {
                ParallelDecodeOutput::SoftwareVideo(frame) => emit(
                    ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)),
                ),
                ParallelDecodeOutput::Audio(chunk) => emit(ParallelSoftwareDecodeOutput::Item(
                    DecodeOutput::Audio(chunk),
                )),
                ParallelDecodeOutput::AudioSkipped(start, end) => {
                    emit(ParallelSoftwareDecodeOutput::AudioSkipped(start, end))
                }
                ParallelDecodeOutput::AudioFinished => {
                    emit(ParallelSoftwareDecodeOutput::AudioFinished)
                }
                ParallelDecodeOutput::VideoFinished => {
                    emit(ParallelSoftwareDecodeOutput::VideoFinished)
                }
                ParallelDecodeOutput::HardwareVideo(_)
                | ParallelDecodeOutput::SoftwarePreroll(_)
                | ParallelDecodeOutput::Failed(_) => {
                    unreachable!("parallel decode output is handled internally")
                }
            },
        )
    }

    pub(crate) fn decode_hardware(
        &mut self,
        device: &GraphicsDevice,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        cancelled: &(dyn Fn() -> bool + Sync),
        mut emit: impl FnMut(ParallelRuntimeDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        self.decode(
            Some(device),
            minimum_time,
            maximum_time,
            Some(DecodeStream::Video),
            &[],
            AudioSeekPolicy::Exact,
            cancelled,
            |output| match output {
                ParallelDecodeOutput::HardwareVideo(frame) => emit(
                    ParallelRuntimeDecodeOutput::Item(RuntimeDecodeOutput::Video(frame)),
                ),
                ParallelDecodeOutput::VideoFinished => {
                    emit(ParallelRuntimeDecodeOutput::VideoFinished)
                }
                ParallelDecodeOutput::SoftwareVideo(_)
                | ParallelDecodeOutput::SoftwarePreroll(_)
                | ParallelDecodeOutput::Audio(_)
                | ParallelDecodeOutput::AudioSkipped(..)
                | ParallelDecodeOutput::AudioFinished
                | ParallelDecodeOutput::Failed(_) => {
                    unreachable!("parallel decode output is handled internally")
                }
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn decode(
        &mut self,
        hardware_device: Option<&GraphicsDevice>,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        stream: Option<DecodeStream>,
        audio_intervals: &[TimeRange],
        audio_seek: AudioSeekPolicy,
        cancelled: &(dyn Fn() -> bool + Sync),
        mut emit: impl FnMut(ParallelDecodeOutput) -> bool,
    ) -> Result<DecodeSummary, DecodeError> {
        self.decode_attempt(
            hardware_device,
            minimum_time,
            maximum_time,
            stream,
            audio_intervals,
            audio_seek,
            cancelled,
            &mut emit,
            hardware_preroll::requested(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn decode_attempt(
        &mut self,
        hardware_device: Option<&GraphicsDevice>,
        minimum_time: MediaTime,
        maximum_time: Option<MediaTime>,
        stream: Option<DecodeStream>,
        audio_intervals: &[TimeRange],
        audio_seek: AudioSeekPolicy,
        cancelled: &(dyn Fn() -> bool + Sync),
        mut emit: impl FnMut(ParallelDecodeOutput) -> bool,
        preroll_allowed: bool,
    ) -> Result<DecodeSummary, DecodeError> {
        // Taking first ensures every early error drops the previous run's owner.
        let mut retained = self.retained_hardware.take();
        let mut allow_reuse = hardware_reuse::requested()
            && hardware_device.is_some()
            && stream == Some(DecodeStream::Video)
            && maximum_time.is_none()
            && self
                .frame_source
                .as_ref()
                .is_some_and(|source| source.matches_current());
        if !allow_reuse {
            retained = None;
        }
        check_cancelled(cancelled)?;
        if stream != Some(DecodeStream::Video) {
            self.audio_checkpoints.begin_run();
        }
        let input = &mut self.input;
        let video_config = if stream != Some(DecodeStream::Audio) {
            video_tracks::selected_stream(input, self.video_track)?.map(stream_config)
        } else {
            None
        };
        allow_reuse &= video_config
            .as_ref()
            .is_some_and(|config| hardware_reuse::supports(config.parameters.id()));
        if !allow_reuse {
            retained = None;
        }
        // Playback's hardware entry point is video-only. Never retry an owner
        // that could have forwarded audio or a selected frame.
        let attempting_preroll = preroll_allowed
            && hardware_device.is_some()
            && stream == Some(DecodeStream::Video)
            && minimum_time > MediaTime::ZERO
            // A terminal preview selects the last picture *before* the boundary.
            // At known EOF the same picture may be needed. Reconstruct it on
            // the first pass instead of predictably repeating the entire GOP.
            && maximum_time != Some(minimum_time)
            && (input.duration() <= 0 || minimum_time.as_nanoseconds() / 1_000 < input.duration())
            && video_config
                .as_ref()
                .is_some_and(|config| hardware_preroll::supports(config.parameters.id()));
        let video = match (hardware_device, video_config) {
            (Some(device), Some(config)) => {
                Some(ParallelVideoConfig::Hardware(config, device.clone()))
            }
            (Some(_), None) => {
                return Err(DecodeError::HardwareUnavailable(
                    "input has no video stream".to_owned(),
                ));
            }
            (None, config) => config.map(ParallelVideoConfig::Software),
        };
        let audio = if stream != Some(DecodeStream::Video) {
            audio_tracks::selected_config(input, self.audio_track)?
        } else {
            None
        };
        if video.is_none() && audio.is_none() {
            if let Some(stream) = stream
                && best_stream_config(
                    input,
                    match stream {
                        DecodeStream::Video => Type::Audio,
                        DecodeStream::Audio => Type::Video,
                    },
                )
                .is_some()
            {
                return if emit(match stream {
                    DecodeStream::Video => ParallelDecodeOutput::VideoFinished,
                    DecodeStream::Audio => ParallelDecodeOutput::AudioFinished,
                }) {
                    Ok(DecodeSummary::default())
                } else {
                    Err(DecodeError::ConsumerClosed)
                };
            }
            return Err(DecodeError::NoMediaStream);
        }
        let sample_preroll = audio
            .as_ref()
            .filter(|_| video.is_none())
            .and_then(|audio| audio.seek_preroll(minimum_time, audio_seek));
        let compressed_preroll = video.is_none()
            && audio.as_ref().is_some_and(|audio| {
                matches!(
                    audio.parameters.id(),
                    codec::Id::AAC | codec::Id::MP3 | codec::Id::OPUS | codec::Id::VORBIS
                )
            });
        let seek_target = if sample_preroll.is_some() {
            MediaTime::ZERO
        } else if compressed_preroll {
            // Warm overlap/reservoir state before clipping at the requested target.
            // This does not reconstruct sample phase from rounded container PTS.
            minimum_time.saturating_sub(Duration::from_millis(250))
        } else if stream == Some(DecodeStream::Video) && maximum_time == Some(minimum_time) {
            minimum_time.saturating_sub(Duration::from_nanos(1))
        } else {
            minimum_time
        };
        let resume = if self.started && sample_preroll.is_some() {
            self.audio_checkpoints.resume(
                input,
                audio.as_ref().expect("audio sample preroll"),
                minimum_time,
                cancelled,
            )?
        } else {
            None
        };
        if resume.is_none() && self.started && seek_target <= MediaTime::ZERO {
            if input.format().name() == "mpegts" {
                seek_byte_position(input, 0)?;
            } else {
                // Include encoder priming packets before presentation time zero.
                let origin = input_origin(input);
                let start = origin.saturating_sub(if compressed_preroll { 250_000 } else { 0 });
                if video.is_none()
                    && input
                        .format()
                        .name()
                        .split(',')
                        .any(|name| matches!(name, "mov" | "mp4" | "matroska" | "webm"))
                    && let Some(audio) = audio.as_ref().filter(|audio| {
                        matches!(
                            audio.parameters.id(),
                            codec::Id::AAC | codec::Id::OPUS | codec::Id::VORBIS
                        )
                    })
                {
                    // A default video/other-audio anchor can skip this track's
                    // negative-time priming packet on rewind. Restore the
                    // selected audio's own index before creating its new decoder.
                    // Keep other demuxers' bounded seek path: raw MP3, for
                    // example, rejects the negative av_seek_frame timestamp.
                    seek_stream_packet(
                        input,
                        audio.index,
                        start.rescale(ffmpeg::rescale::TIME_BASE, audio.time_base),
                    )?;
                } else {
                    input.seek(start, ..origin)?;
                }
            }
        }
        self.started = true;
        if resume.is_none() {
            seek_input_with_tracks(
                input,
                seek_target,
                video.is_some(),
                self.audio_track,
                self.video_track,
                cancelled,
            )?;
        }
        check_cancelled(cancelled)?;
        if (self.single_use_audio || !audio_intervals.is_empty())
            && let Some(audio) = &audio
        {
            // These runs are exclusively audio; retained playback restores the
            // original policies after all workers join.
            // Preserve the existing seek anchor before discarding:
            // demuxers can choose a different anchor when video is disabled.
            discard_other_streams(input, audio.index);
        }
        retained = retained.filter(|previous| match video.as_ref() {
            Some(ParallelVideoConfig::Hardware(config, device)) => {
                previous.key == hardware_reuse::Signature::new(config)
                    && previous.device.same_device(device)
                    && device.device_removed_reason().is_none()
            }
            _ => false,
        });
        let attempting_retained = retained.is_some();
        let mut emitted_hardware = false;
        let mut guarded_emit = |output| {
            emitted_hardware |= matches!(&output, ParallelDecodeOutput::HardwareVideo(_));
            emit(output)
        };
        let result = run_parallel_workers(
            (input, &mut self.audio_checkpoints, resume, audio_intervals),
            video,
            audio,
            sample_preroll,
            self.recover_corrupt_audio,
            minimum_time,
            maximum_time,
            cancelled,
            &mut guarded_emit,
            (allow_reuse, attempting_preroll, &mut retained),
        );
        let retry_preroll = attempting_preroll
            && matches!(
                result,
                Err(DecodeError::PrerollUnavailable
                    | DecodeError::HardwareUnavailable(_)
                    | DecodeError::Ffmpeg(_))
            );
        if (retry_preroll
            || (attempting_retained && matches!(result, Err(DecodeError::HardwareUnavailable(_)))))
            && !emitted_hardware
            && !cancelled()
            && hardware_device.is_some_and(|device| device.device_removed_reason().is_none())
        {
            // A retained pool may reject an in-band configuration change, or an
            // optional preroll attempt may require ordinary reconstruction.
            // The owner has forwarded no selected frame to its consumer. Do not
            // infer that from the error variant: pixel-format rejection can also
            // occur after earlier hardware frames. All workers have joined;
            // discard the failed owner, seek again, and retry once
            // with a fresh hardware decoder before ordinary software fallback.
            // The empty slot and disabled preroll prevent another retry.
            drop(retained);
            #[cfg(feature = "presentation-verification")]
            if crate::burst_enabled() {
                crate::record_burst(
                    crate::BurstEvent::HardwareDecodeStep,
                    0,
                    None,
                    [9, 0, minimum_time.as_nanoseconds() as u64],
                );
            }
            #[cfg(test)]
            if retry_preroll {
                hardware_preroll::RETRIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            return self.decode_attempt(
                hardware_device,
                minimum_time,
                maximum_time,
                stream,
                audio_intervals,
                audio_seek,
                cancelled,
                emit,
                false,
            );
        }
        if matches!(result, Err(DecodeError::ConsumerClosed)) && cancelled() {
            self.retained_hardware = retained;
        }
        result
    }
}

#[allow(clippy::too_many_arguments)]
fn run_parallel_workers(
    input: (
        &mut format::context::Input,
        &mut AudioCheckpoints,
        Option<(i64, ffmpeg::Packet)>,
        &[TimeRange],
    ),
    video: Option<ParallelVideoConfig>,
    audio: Option<StreamConfig>,
    sample_preroll: Option<(MediaTime, PrerollSamples)>,
    recover_corrupt_audio: bool,
    minimum_time: MediaTime,
    maximum_time: Option<MediaTime>,
    cancelled: &(dyn Fn() -> bool + Sync),
    emit: &mut impl FnMut(ParallelDecodeOutput) -> bool,
    reuse: (bool, bool, &mut Option<hardware_reuse::Retained>),
) -> Result<DecodeSummary, DecodeError> {
    let (input, audio_checkpoints, resume, audio_intervals) = input;
    if video.is_none()
        && audio_inline::enabled(input)
        && let Some(audio) = audio
    {
        return audio_inline::run(
            input,
            audio,
            sample_preroll,
            audio_checkpoints,
            resume,
            audio_intervals,
            recover_corrupt_audio,
            minimum_time,
            maximum_time,
            cancelled,
            emit,
        );
    }
    let origin = input_origin(input);
    let terminal_preview = maximum_time == Some(minimum_time) && audio.is_none();
    let video_stream_index = video.as_ref().map(|video| match video {
        ParallelVideoConfig::Software(config) => config.index,
        ParallelVideoConfig::Hardware(config, _) => config.index,
    });
    let audio_stream_index = audio.as_ref().map(|config| config.index);
    let trusted_audio_axis =
        video.is_none() && (minimum_time <= MediaTime::ZERO || sample_preroll.is_some());
    let mut video_finished = video.is_none();
    let mut audio_finished = audio.is_none();
    let (video_packet_tx, video_packet_rx) = mpsc::sync_channel(PACKET_QUEUE_CAPACITY);
    let (audio_packet_tx, audio_packet_rx) = mpsc::sync_channel(PACKET_QUEUE_CAPACITY);
    let (output_tx, output_rx) = mpsc::sync_channel(DECODED_QUEUE_CAPACITY);
    #[cfg(test)]
    let preroll_before = video_seek_cost_tests::defer_preroll().then_some(minimum_time);
    #[cfg(not(test))]
    let preroll_before = Some(minimum_time);

    thread::scope(|scope| {
        let demux_handle = thread::Builder::new()
            .name("towavue-demux".to_owned())
            .spawn_scoped(scope, move || {
                let mut pending_video = VecDeque::new();
                let mut pending_audio = VecDeque::new();
                for (stream, mut packet) in input.packets() {
                    if cancelled() {
                        return;
                    }
                    normalize_packet_time(&mut packet, stream.time_base(), origin);
                    if !flush_available_packets(&video_packet_tx, &mut pending_video)
                        || !flush_available_packets(&audio_packet_tx, &mut pending_audio)
                    {
                        break;
                    }
                    let routed = if Some(stream.index()) == video_stream_index {
                        queue_demux_packet(&video_packet_tx, &mut pending_video, packet)
                    } else if Some(stream.index()) == audio_stream_index {
                        queue_demux_packet(&audio_packet_tx, &mut pending_audio, packet)
                    } else {
                        true
                    };
                    if !routed {
                        break;
                    }
                }
                while !pending_video.is_empty() || !pending_audio.is_empty() {
                    if cancelled() {
                        return;
                    }
                    if !send_one_pending_packet(&video_packet_tx, &mut pending_video)
                        || !send_one_pending_packet(&audio_packet_tx, &mut pending_audio)
                    {
                        break;
                    }
                }
            })?;

        let (allow_reuse, allow_preroll, reuse_slot) = reuse;
        let mut retained = reuse_slot.take();
        let video_handle = video.map(|video| {
            let video_output_tx = output_tx.clone();
            thread::Builder::new()
                .name("towavue-video-decode".to_owned())
                .spawn_scoped(scope, move || {
                    if let Err(error) = run_parallel_video_worker(
                        video,
                        video_packet_rx,
                        &video_output_tx,
                        preroll_before,
                        cancelled,
                        (allow_reuse, allow_preroll, &mut retained),
                    ) {
                        let _ = video_output_tx.send(ParallelDecodeOutput::Failed(error));
                    } else {
                        let _ = video_output_tx.send(ParallelDecodeOutput::VideoFinished);
                    }
                    retained
                })
        });

        let audio_handle = audio.map(|audio| {
            let audio_output_tx = output_tx.clone();
            thread::Builder::new()
                .name("towavue-audio-decode".to_owned())
                .spawn_scoped(scope, move || {
                    if let Err(error) = run_parallel_audio_worker(
                        audio,
                        audio_packet_rx,
                        &audio_output_tx,
                        sample_preroll,
                        audio_checkpoints,
                        resume,
                        trusted_audio_axis,
                        audio_intervals,
                        recover_corrupt_audio,
                    ) {
                        let _ = audio_output_tx.send(ParallelDecodeOutput::Failed(error));
                    }
                })
        });
        drop(output_tx);

        let mut summary = DecodeSummary::default();
        let mut result = Ok(());
        let mut last_preroll_video = None;
        let mut emitted_video = false;
        for mut output in output_rx {
            if cancelled() {
                result = Err(DecodeError::ConsumerClosed);
                break;
            }
            if let ParallelDecodeOutput::Failed(error) = output {
                result = Err(error);
                break;
            }
            let is_video = matches!(
                output,
                ParallelDecodeOutput::SoftwareVideo(_)
                    | ParallelDecodeOutput::SoftwarePreroll(_)
                    | ParallelDecodeOutput::HardwareVideo(_)
                    | ParallelDecodeOutput::VideoFinished
            );
            if (is_video && video_finished) || (!is_video && audio_finished) {
                continue;
            }
            match &output {
                ParallelDecodeOutput::SoftwareVideo(_)
                | ParallelDecodeOutput::SoftwarePreroll(_)
                | ParallelDecodeOutput::HardwareVideo(_) => summary.video_frames += 1,
                ParallelDecodeOutput::Audio(chunk) => summary.audio_frames += chunk.frames as u64,
                _ => {}
            }
            let time = match &output {
                ParallelDecodeOutput::SoftwareVideo(frame) => Some(frame.presentation_time),
                ParallelDecodeOutput::SoftwarePreroll(frame) => Some(frame.presentation_time),
                ParallelDecodeOutput::HardwareVideo(frame) => Some(frame.presentation_time),
                ParallelDecodeOutput::Audio(chunk) => Some(chunk.presentation_time),
                ParallelDecodeOutput::AudioSkipped(start, _) => Some(*start),
                _ => None,
            };
            #[cfg(test)]
            if matches!(output, ParallelDecodeOutput::SoftwarePreroll(_)) {
                video_seek_cost_tests::PREROLL_OBSERVED
                    .set(video_seek_cost_tests::PREROLL_OBSERVED.get() + 1);
            }
            let at_end = time.is_some_and(|time| maximum_time.is_some_and(|end| time >= end));
            let mut finished = time.is_none() || at_end;
            let mut accepted = true;
            if let ParallelDecodeOutput::AudioSkipped(start, end) = &mut output {
                finished |= maximum_time.is_some_and(|limit| *end >= limit);
                *start = (*start).max(minimum_time);
                *end = maximum_time.map_or(*end, |limit| (*end).min(limit));
                if *start < *end {
                    accepted = emit(output);
                }
            } else if let ParallelDecodeOutput::Audio(chunk) = &mut output {
                finished |= maximum_time.is_some_and(|end| {
                    chunk
                        .presentation_time
                        .saturating_add(Duration::from_secs_f64(
                            chunk.frames as f64 / chunk.format.sample_rate as f64,
                        ))
                        >= end
                });
                clip_audio_chunk(chunk, minimum_time, maximum_time);
                if chunk.frames > 0 {
                    accepted = emit(output);
                }
            } else if !finished && time.is_some_and(|time| time >= minimum_time) {
                if matches!(&output, ParallelDecodeOutput::HardwareVideo(frame) if frame.pixels_omitted())
                {
                    result = Err(DecodeError::PrerollUnavailable);
                    break;
                }
                emitted_video = true;
                last_preroll_video = None;
                accepted = emit(output);
            } else if is_video
                && !finished
                && (maximum_time.is_none() || terminal_preview)
                && !emitted_video
            {
                // Keep one owned software/native frame until a usable frame or EOF.
                // A degenerate video interval previews its last frame before the end.
                // Nonempty bounded trims still exclude all preroll.
                last_preroll_video = Some(output);
            }
            if finished && accepted {
                if is_video && let Some(frame) = last_preroll_video.take() {
                    let frame = match frame {
                        ParallelDecodeOutput::SoftwarePreroll(frame) => match frame.materialize() {
                            Ok(frame) => ParallelDecodeOutput::SoftwareVideo(frame),
                            Err(error) => {
                                result = Err(error);
                                break;
                            }
                        },
                        other => other,
                    };
                    if matches!(&frame, ParallelDecodeOutput::HardwareVideo(frame) if frame.pixels_omitted())
                    {
                        result = Err(DecodeError::PrerollUnavailable);
                        break;
                    }
                    accepted = emit(frame);
                }
                if is_video {
                    video_finished = true;
                } else {
                    audio_finished = true;
                }
                accepted = accepted
                    && emit(if is_video {
                        ParallelDecodeOutput::VideoFinished
                    } else {
                        ParallelDecodeOutput::AudioFinished
                    });
            }
            if !accepted {
                result = Err(DecodeError::ConsumerClosed);
                break;
            }
            if video_finished && audio_finished {
                break;
            }
        }

        let demux_joined = demux_handle.join().is_ok();
        let mut recovered = None;
        let video_joined = match video_handle {
            Some(Ok(handle)) => match handle.join() {
                Ok(owner) => {
                    recovered = owner;
                    true
                }
                Err(_) => false,
            },
            Some(Err(error)) => return Err(error.into()),
            None => true,
        };
        let audio_joined = match audio_handle {
            Some(Ok(handle)) => handle.join().is_ok(),
            Some(Err(error)) => return Err(error.into()),
            None => true,
        };
        if !demux_joined || !video_joined || !audio_joined {
            return Err(DecodeError::WorkerPanicked);
        }
        // Reclaim only after every worker has joined. No packet queue, stream
        // borrow or concurrently used decoder crosses the run boundary.
        if matches!(result, Ok(()) | Err(DecodeError::ConsumerClosed)) && cancelled() {
            *reuse_slot = recovered;
        }
        check_cancelled(cancelled)?;
        result.map(|()| summary)
    })
}

pub(crate) fn clip_audio_chunk(chunk: &mut AudioChunk, start: MediaTime, end: Option<MediaTime>) {
    let (frames, presentation_time) = clip_audio_bounds(chunk, start, end);
    let stride = usize::from(chunk.format.channels) * size_of::<f32>();
    chunk.bytes.truncate(frames.end * stride);
    chunk.bytes.drain(..frames.start * stride);
    chunk.frames = frames.len();
    chunk.presentation_time = presentation_time;
}

/// Kept frame range and its timestamp, without copying or mutating decoded PCM.
pub(crate) fn clip_audio_bounds(
    chunk: &AudioChunk,
    start: MediaTime,
    end: Option<MediaTime>,
) -> (std::ops::Range<usize>, MediaTime) {
    let rate = i128::from(chunk.format.sample_rate);
    // Recover the sample index before ceil-ing boundaries: FFmpeg PTS-to-nanosecond
    // truncation must not add an extra sample at an exactly aligned trim end.
    let chunk_sample = (i128::from(chunk.presentation_time.as_nanoseconds()) * rate + 500_000_000)
        .div_euclid(1_000_000_000);
    let sample_offset = |time: MediaTime| {
        let sample =
            (i128::from(time.as_nanoseconds()) * rate + 999_999_999).div_euclid(1_000_000_000);
        (sample - chunk_sample).clamp(0, chunk.frames as i128) as usize
    };
    let first = sample_offset(start);
    let last = end.map_or(chunk.frames, sample_offset).max(first);
    let presentation_time = if first > 0 {
        let nanos = ((chunk_sample + first as i128) * 1_000_000_000 + rate - 1).div_euclid(rate);
        MediaTime::from_nanoseconds(nanos.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
    } else {
        chunk.presentation_time
    };
    (first..last, presentation_time)
}

fn queue_demux_packet(
    sender: &SyncSender<ffmpeg::Packet>,
    pending: &mut VecDeque<ffmpeg::Packet>,
    packet: ffmpeg::Packet,
) -> bool {
    if pending.is_empty() {
        match sender.try_send(packet) {
            Ok(()) => return true,
            Err(TrySendError::Full(packet)) => pending.push_back(packet),
            Err(TrySendError::Disconnected(_)) => return false,
        }
    } else {
        pending.push_back(packet);
    }
    if pending.len() >= PACKET_QUEUE_CAPACITY {
        send_one_pending_packet(sender, pending)
    } else {
        true
    }
}

fn flush_available_packets(
    sender: &SyncSender<ffmpeg::Packet>,
    pending: &mut VecDeque<ffmpeg::Packet>,
) -> bool {
    while let Some(packet) = pending.pop_front() {
        match sender.try_send(packet) {
            Ok(()) => {}
            Err(TrySendError::Full(packet)) => {
                pending.push_front(packet);
                return true;
            }
            Err(TrySendError::Disconnected(_)) => return false,
        }
    }
    true
}

fn send_one_pending_packet(
    sender: &SyncSender<ffmpeg::Packet>,
    pending: &mut VecDeque<ffmpeg::Packet>,
) -> bool {
    pending
        .pop_front()
        .is_none_or(|packet| sender.send(packet).is_ok())
}

fn run_parallel_video_worker(
    config: ParallelVideoConfig,
    packets: mpsc::Receiver<ffmpeg::Packet>,
    output: &SyncSender<ParallelDecodeOutput>,
    preroll_before: Option<MediaTime>,
    cancelled: &dyn Fn() -> bool,
    reuse: (bool, bool, &mut Option<hardware_reuse::Retained>),
) -> Result<(), DecodeError> {
    let (allow_reuse, allow_preroll, reuse_slot) = reuse;
    let reuse_key = match &config {
        ParallelVideoConfig::Hardware(config, device) if allow_reuse => {
            Some((hardware_reuse::Signature::new(config), device.clone()))
        }
        _ => None,
    };
    let previous = reuse_slot.take().filter(|previous| {
        reuse_key.as_ref().is_some_and(|(key, device)| {
            previous.key == *key
                && previous.device.same_device(device)
                && device.device_removed_reason().is_none()
        })
    });
    #[cfg(feature = "presentation-verification")]
    let trace_id = if matches!(&config, ParallelVideoConfig::Hardware(..)) && crate::burst_enabled()
    {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    } else {
        0
    };
    #[cfg(feature = "presentation-verification")]
    let trace = |stage, packet| {
        if trace_id != 0 {
            crate::record_burst(
                crate::BurstEvent::HardwareDecodeStep,
                trace_id,
                None,
                [
                    stage,
                    packet,
                    preroll_before.map_or(u64::MAX, |time| time.as_nanoseconds() as u64),
                ],
            );
        }
    };
    #[cfg(feature = "presentation-verification")]
    trace(0, 0);
    let batch_size = crate::renderer::preroll_pacing::batch_size();
    let mut pacing = match &config {
        ParallelVideoConfig::Hardware(_, device) if batch_size > 0 && preroll_before.is_some() => {
            crate::renderer::preroll_pacing::PrerollPacing::new(device, batch_size)
        }
        _ => None,
    };
    let mut paced_packets = 0_u64;
    let previous = previous.and_then(|mut previous| {
        hardware_reuse::reset_for_reuse(&mut previous.pipeline).then_some(previous)
    });
    #[cfg(feature = "presentation-verification")]
    let reused = previous.is_some();
    let mut pipeline = match config {
        ParallelVideoConfig::Software(config) => {
            ParallelVideoPipeline::Software(create_video_pipeline_from(config, true)?)
        }
        ParallelVideoConfig::Hardware(config, device) => {
            let mut hardware = if let Some(previous) = previous {
                previous.pipeline
            } else {
                create_hardware_video_pipeline_from(config, &device)?
            };
            // A fresh policy per run prevents old cancellation/flush references
            // from contributing to this run's outstanding count.
            hardware.preroll = if allow_preroll {
                preroll_before
                    .and_then(|target| hardware_preroll::Policy::new(hardware.time_base, target))
            } else {
                None
            };
            ParallelVideoPipeline::Hardware(hardware)
        }
    };
    #[cfg(feature = "presentation-verification")]
    trace(1, u64::from(reused));
    #[cfg(feature = "presentation-verification")]
    let mut packet_index = 0;
    let mut draining = false;
    #[cfg(test)]
    let mut damaged_reference = false;
    let result = (|| {
        let mut summary = DecodeSummary::default();
        for packet in packets {
            match &mut pipeline {
                ParallelVideoPipeline::Software(pipeline) => {
                    pipeline.decoder.send_packet(&packet)?;
                    pipeline.receive_parallel(output, &mut summary, preroll_before)?;
                }
                ParallelVideoPipeline::Hardware(pipeline) => {
                    #[cfg(feature = "presentation-verification")]
                    trace(2, packet_index);
                    let mut packet = packet;
                    #[cfg(test)]
                    hardware_preroll::damage_reference(&mut packet, &mut damaged_reference);
                    #[cfg(test)]
                    if hardware_preroll::DAMAGE_PTS.load(std::sync::atomic::Ordering::Relaxed) {
                        packet.set_pts(Some(0));
                    }
                    if let Some(policy) = &pipeline.preroll {
                        policy.attach(&mut packet)?;
                    }
                    let sent = pipeline.decoder.send_packet(&packet);
                    #[cfg(feature = "presentation-verification")]
                    trace(3, packet_index);
                    if let Err(error) = sent {
                        if summary.video_frames == 0 {
                            return Err(DecodeError::HardwareUnavailable(error.to_string()));
                        }
                        return Err(error.into());
                    }
                    let received = pipeline.receive(
                        &mut |output_frame| match output_frame {
                            RuntimeDecodeOutput::Video(frame) => {
                                // Steady playback no longer needs preroll pacing. Keep the
                                // selected frame and all downstream timestamp/EOF rules intact.
                                if pacing.is_some()
                                    && preroll_before
                                        .is_none_or(|target| frame.presentation_time >= target)
                                {
                                    pacing = None;
                                }
                                output
                                    .send(ParallelDecodeOutput::HardwareVideo(frame))
                                    .is_ok()
                            }
                        },
                        &mut summary,
                    );
                    #[cfg(feature = "presentation-verification")]
                    {
                        trace(4, packet_index);
                        packet_index += 1;
                    }
                    received?;
                    if let Some(completion) = &mut pacing {
                        paced_packets += 1;
                        if paced_packets.is_multiple_of(completion.packet_interval()) {
                            #[cfg(feature = "presentation-verification")]
                            trace(5, packet_index - 1);
                            let result = completion.wait(cancelled);
                            #[cfg(feature = "presentation-verification")]
                            trace(6, packet_index - 1);
                            match result {
                                crate::renderer::preroll_pacing::Completion::Ready => {}
                                crate::renderer::preroll_pacing::Completion::Cancelled => {
                                    return Err(DecodeError::ConsumerClosed);
                                }
                                crate::renderer::preroll_pacing::Completion::Unavailable => {
                                    // Pacing is optional. Never reuse an unfinished/failed marker;
                                    // continue exact decoding with ordinary error/recovery handling.
                                    pacing = None;
                                    #[cfg(feature = "presentation-verification")]
                                    trace(7, packet_index - 1);
                                }
                            }
                        }
                    }
                }
            }
        }
        draining = true;
        match &mut pipeline {
            ParallelVideoPipeline::Software(pipeline) => {
                pipeline.decoder.send_eof()?;
                pipeline.receive_parallel(output, &mut summary, preroll_before)
            }
            ParallelVideoPipeline::Hardware(pipeline) => {
                if let Err(error) = pipeline.decoder.send_eof() {
                    if summary.video_frames == 0 {
                        return Err(DecodeError::HardwareUnavailable(error.to_string()));
                    }
                    return Err(error.into());
                }
                pipeline.receive(
                    &mut |output_frame| match output_frame {
                        RuntimeDecodeOutput::Video(frame) => output
                            .send(ParallelDecodeOutput::HardwareVideo(frame))
                            .is_ok(),
                    },
                    &mut summary,
                )
            }
        }
    })();
    if !draining
        && cancelled()
        && matches!(result, Err(DecodeError::ConsumerClosed))
        && let Some((key, device)) = reuse_key
        && device.device_removed_reason().is_none()
        && let ParallelVideoPipeline::Hardware(pipeline) = pipeline
    {
        *reuse_slot = Some(hardware_reuse::Retained {
            pipeline,
            key,
            device,
        });
        #[cfg(feature = "presentation-verification")]
        trace(8, 0);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run_parallel_audio_worker(
    config: StreamConfig,
    packets: mpsc::Receiver<ffmpeg::Packet>,
    output: &SyncSender<ParallelDecodeOutput>,
    sample_preroll: Option<(MediaTime, PrerollSamples)>,
    checkpoints: &mut AudioCheckpoints,
    resume: Option<(i64, ffmpeg::Packet)>,
    trusted_axis: bool,
    intervals: &[TimeRange],
    recover_corrupt_audio: bool,
) -> Result<(), DecodeError> {
    run_audio_packets(
        config,
        packets,
        &mut |item| output.send(item).is_ok(),
        sample_preroll,
        checkpoints,
        resume,
        trusted_axis,
        intervals,
        recover_corrupt_audio,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_audio_packets(
    config: StreamConfig,
    packets: impl IntoIterator<Item = ffmpeg::Packet>,
    output: &mut impl FnMut(ParallelDecodeOutput) -> bool,
    sample_preroll: Option<(MediaTime, PrerollSamples)>,
    checkpoints: &mut AudioCheckpoints,
    resume: Option<(i64, ffmpeg::Packet)>,
    trusted_axis: bool,
    mut intervals: &[TimeRange],
    recover_corrupt_audio: bool,
) -> Result<(), DecodeError> {
    // A video-GOP/direct seek may start with an approximate audio sample axis.
    // Learn only after a sequential start or the exact prefix/checkpoint path,
    // and only for independently decodable PCM/FLAC packets at coarse time bases.
    let sample_timestamps = config.has_sample_timestamps();
    let independent = config.independent_samples();
    let mut learn = trusted_axis && !sample_timestamps && independent.is_some();
    let mut count_deleted =
        !intervals.is_empty() && (trusted_axis || sample_timestamps) && independent.is_some();
    let mut recovery = audio_recovery::Recovery::new(recover_corrupt_audio, &config);
    let mut pipeline = create_audio_pipeline_from(config)?;
    pipeline.sample_preroll = sample_preroll;
    if matches!(
        sample_preroll,
        Some((
            _,
            PrerollSamples::Flac | PrerollSamples::Vorbis | PrerollSamples::Opus
        ))
    ) || (!intervals.is_empty() && matches!(independent, Some(PrerollSamples::Flac)))
    {
        pipeline.packet_samples = PacketSamples::new(pipeline.decoder.id());
    }
    let mut summary = DecodeSummary::default();
    let first_packet = resume.map(|(next_sample, packet)| {
        pipeline.next_sample = next_sample;
        packet
    });
    for packet in first_packet.into_iter().chain(packets) {
        let next_sample = pipeline.next_sample;
        // Count complete deleted packets on the same sample axis; do not seek or
        // reset the decoder at edits. This is restricted to independently decodable
        // PCM/FLAC with a trusted axis and one output chunk per decoded packet.
        // Side data permanently disables this optimization and checkpoint learning.
        learn &= packet.side_data().next().is_none();
        count_deleted &= packet.side_data().next().is_none();
        if count_deleted
            && next_sample != ffmpeg::ffi::AV_NOPTS_VALUE
            // An exact PTS must establish counting after a direct seek; subsequent
            // packets can continue counting on that established sample axis.
            && (trusted_axis || packet.pts().is_some())
        {
            let sample_at = |time: MediaTime| {
                time.as_nanoseconds().rescale_with(
                    (1, 1_000_000_000),
                    (1, pipeline.output_format.sample_rate as i32),
                    Rounding::Up,
                )
            };
            while intervals
                .first()
                .is_some_and(|range| next_sample >= sample_at(range.end()))
            {
                intervals = &intervals[1..];
            }
            if let Some(range) = intervals.first()
                && next_sample < sample_at(range.start())
            {
                pipeline.sample_preroll = Some((range.start(), independent.expect("PCM/FLAC")));
            }
        }
        let counted = pipeline.skip_sample_preroll(&packet)?;
        if !counted {
            let sent = pipeline.decoder.send_packet(&packet);
            #[cfg(feature = "presentation-verification")]
            if let Err(error) = &sent {
                trace_audio_packet_error("send", &packet, summary.audio_frames, error);
            }
            if let Err(error) = sent {
                recovery.replace(error.into(), &packet, &mut pipeline, output)?;
                continue;
            }
            let mut emit_audio = |decoded| match decoded {
                DecodeOutput::Audio(chunk) => output(ParallelDecodeOutput::Audio(chunk)),
                DecodeOutput::Video(_) => unreachable!("audio worker emitted video"),
            };
            let frames_before = summary.audio_frames;
            if learn || count_deleted {
                let mut chunks = 0;
                pipeline.receive(
                    &mut |decoded| {
                        chunks += 1;
                        emit_audio(decoded)
                    },
                    &mut summary,
                )?;
                // A delayed/multi-frame decoder would need more than the scalar
                // pre-packet axis. Keep the existing decode path in that case.
                learn &= chunks == 1;
                count_deleted &= chunks == 1;
            } else {
                let received = pipeline.receive(&mut emit_audio, &mut summary);
                #[cfg(feature = "presentation-verification")]
                if let Err(DecodeError::Ffmpeg(error)) = &received {
                    trace_audio_packet_error("receive", &packet, summary.audio_frames, error);
                }
                if let Err(error) = received {
                    recovery.replace(error, &packet, &mut pipeline, output)?;
                    continue;
                }
            }
            if summary.audio_frames > frames_before {
                recovery.decoded();
            }
        }
        checkpoints.observe(
            &packet,
            next_sample,
            pipeline.output_format.sample_rate,
            learn,
        );
    }
    let mut emit_audio = |decoded| match decoded {
        DecodeOutput::Audio(chunk) => output(ParallelDecodeOutput::Audio(chunk)),
        DecodeOutput::Video(_) => unreachable!("audio worker emitted video"),
    };
    recovery.finish()?;
    pipeline.decoder.send_eof()?;
    pipeline.receive(&mut emit_audio, &mut summary)?;
    pipeline.flush_resampler(&mut emit_audio, &mut summary)?;
    if output(ParallelDecodeOutput::AudioFinished) {
        Ok(())
    } else {
        Err(DecodeError::ConsumerClosed)
    }
}

#[cfg(feature = "presentation-verification")]
fn trace_audio_packet_error(
    stage: &str,
    packet: &ffmpeg::Packet,
    frames: u64,
    error: &impl std::fmt::Display,
) {
    if std::env::var_os("TOWAVUE_SEEK_FAILURE_TRACE").is_some() {
        crate::diagnostic!(
            "AUDIO_PACKET_FAILURE stage={stage} position={} size={} pts={:?} dts={:?} crc={:?} decoded_frames={frames} error={error}",
            packet.position(),
            packet.size(),
            packet.pts(),
            packet.dts(),
            packet.data().map(crc32fast::hash)
        );
    }
}

fn seek_input(
    input: &mut format::context::Input,
    target: MediaTime,
    video: bool,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(), DecodeError> {
    seek_input_with_audio_track(input, target, video, None, cancelled)
}

fn seek_input_with_audio_track(
    input: &mut format::context::Input,
    target: MediaTime,
    video: bool,
    audio_track: Option<AudioTrackId>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(), DecodeError> {
    seek_input_with_tracks(input, target, video, audio_track, None, cancelled)
}

fn seek_input_with_tracks(
    input: &mut format::context::Input,
    target: MediaTime,
    video: bool,
    audio_track: Option<AudioTrackId>,
    video_track: Option<VideoTrackId>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(), DecodeError> {
    check_cancelled(cancelled)?;
    if target <= MediaTime::ZERO {
        return Ok(());
    }
    if video
        && let Some(point) = transport_seek_point_for_track(input, target, video_track, cancelled)?
    {
        return seek_byte_position(input, point.position);
    }
    if video
        && input.format().name() != "mpegts"
        && let Some(stream) = video_tracks::selected_stream(input, video_track)?
    {
        let (index, time_base) = (stream.index(), stream.time_base());
        return seek_video_stream(
            input,
            index,
            time_base,
            input_origin(input),
            target,
            cancelled,
        );
    }
    let timestamp_microseconds =
        (target.as_nanoseconds() / 1_000).saturating_add(input_origin(input));
    let timestamp_microseconds = ogg_audio_seek_anchor(input, timestamp_microseconds, audio_track);
    input.seek(timestamp_microseconds, ..timestamp_microseconds)?;
    Ok(())
}

fn ogg_audio_seek_anchor(
    input: &format::context::Input,
    target: i64,
    track: Option<AudioTrackId>,
) -> i64 {
    let selected = match track {
        Some(id) => input.stream(id.index()),
        None => input.streams().best(Type::Audio),
    };
    let Some(stream) = selected.filter(|stream| {
        input.format().name() == "ogg"
            && matches!(
                stream.parameters().id(),
                codec::Id::VORBIS | codec::Id::OPUS
            )
    }) else {
        return target;
    };
    let tick = target.rescale(ffmpeg::rescale::TIME_BASE, stream.time_base());
    // Generic indexes assign several packet timestamps to one Ogg page position.
    // Starting on an EOS page cannot reconstruct its first Vorbis/Opus timestamp;
    // a cached interior timestamp can then shift the whole page beyond EOF.
    // Start from the preceding indexed page so the demuxer observes its granule.
    // The input is exclusively borrowed, no worker can mutate its index, and these
    // public FFmpeg accessors only read the stream despite get_entry's mutable
    // pointer signature. Their borrowed entries stay inside this block.
    unsafe {
        let mut page = None;
        for index in (0..ffmpeg::ffi::avformat_index_get_entries_count(stream.as_ptr())).rev() {
            let entry = ffmpeg::ffi::avformat_index_get_entry(stream.as_ptr().cast_mut(), index);
            if entry.is_null() {
                continue;
            }
            let entry = &*entry;
            if entry.timestamp > tick {
                continue;
            }
            match page {
                None => page = Some(entry.pos),
                Some(position) if position != entry.pos => {
                    return entry.timestamp.rescale_with(
                        stream.time_base(),
                        ffmpeg::rescale::TIME_BASE,
                        Rounding::Down,
                    );
                }
                _ => {}
            }
        }
        // The initial page already has its origin anchor. An index containing
        // only that page must not turn a distant seek into a full-prefix decode.
        target
    }
}

fn seek_video_stream(
    input: &mut format::context::Input,
    index: usize,
    time_base: Rational,
    origin: i64,
    target: MediaTime,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(), DecodeError> {
    check_cancelled(cancelled)?;
    if target <= MediaTime::ZERO {
        return Ok(());
    }
    if input.format().name() == "mpegts" {
        return seek_input(input, target, true, cancelled);
    }
    let timestamp = target
        .as_nanoseconds()
        .rescale_with(Rational(1, 1_000_000_000), time_base, Rounding::Down)
        .saturating_add(origin.rescale(ffmpeg::rescale::TIME_BASE, time_base));
    let origin_tick = origin.rescale(ffmpeg::rescale::TIME_BASE, time_base);
    let mut seek = timestamp;
    loop {
        check_cancelled(cancelled)?;
        seek_stream_packet(input, index, seek)?;
        let mut earlier = None;
        for (stream, packet) in input.packets() {
            check_cancelled(cancelled)?;
            if stream.index() != index || !packet.is_key() {
                continue;
            }
            // Container indexes can use DTS. A future I picture's DTS may be
            // before the requested B picture, which still needs the prior GOP.
            if packet.pts().is_some_and(|pts| pts > timestamp) && seek > origin_tick {
                earlier = Some(
                    packet
                        .dts()
                        .unwrap_or(seek)
                        .min(seek)
                        .saturating_sub(1)
                        .max(origin_tick),
                );
            }
            break;
        }
        if let Some(earlier) = earlier {
            seek = earlier;
        } else {
            check_cancelled(cancelled)?;
            // Packet inspection consumes input; restore the validated start.
            return seek_stream_packet(input, index, seek);
        }
    }
}

fn seek_stream_packet(
    input: &mut format::context::Input,
    index: usize,
    timestamp: i64,
) -> Result<(), DecodeError> {
    // Exclusive input ownership on this thread, no borrowed packets. Decoder
    // workers start after Seek; query decoders have received no data. FFmpeg
    // flushes demux/parser state here. No native pointer escapes this call.
    let result = unsafe {
        ffmpeg::ffi::av_seek_frame(
            input.as_mut_ptr(),
            index as i32,
            timestamp,
            ffmpeg::ffi::AVSEEK_FLAG_BACKWARD,
        )
    };
    if result < 0 {
        return Err(ffmpeg::Error::from(result).into());
    }
    Ok(())
}

fn seek_byte_position(
    input: &mut format::context::Input,
    position: i64,
) -> Result<(), DecodeError> {
    // Exclusive input ownership on this thread; FFmpeg flushes parser/demux
    // state before repositioning. No packet/stream borrow or pointer escapes.
    let result = unsafe {
        ffmpeg::ffi::av_seek_frame(
            input.as_mut_ptr(),
            -1,
            position,
            ffmpeg::ffi::AVSEEK_FLAG_BYTE,
        )
    };
    if result < 0 {
        Err(ffmpeg::Error::from(result).into())
    } else {
        Ok(())
    }
}

struct TransportSeekPoint {
    position: i64,
    start_microseconds: i64,
}

#[cfg(test)]
fn transport_seek_point(
    input: &mut format::context::Input,
    target: MediaTime,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<TransportSeekPoint>, DecodeError> {
    transport_seek_point_for_track(input, target, None, cancelled)
}

fn transport_seek_point_for_track(
    input: &mut format::context::Input,
    target: MediaTime,
    track: Option<VideoTrackId>,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<TransportSeekPoint>, DecodeError> {
    if input.format().name() != "mpegts" || target <= MediaTime::ZERO {
        return Ok(None);
    }
    let Some(stream) = video_tracks::selected_stream(input, track)? else {
        return Ok(None);
    };
    let index = stream.index();
    let time_base = stream.time_base();
    let origin = input_origin(input);
    let target_us = target.as_nanoseconds() / 1_000;
    let target_tick = target_us.saturating_add(origin).rescale_with(
        ffmpeg::rescale::TIME_BASE,
        time_base,
        Rounding::Down,
    );
    let mut preroll = 0_i64;
    loop {
        check_cancelled(cancelled)?;
        let start = target_us.saturating_sub(preroll);
        if start == 0 {
            return Ok(Some(TransportSeekPoint {
                position: 0,
                start_microseconds: 0,
            }));
        }
        let absolute_start = start.saturating_add(origin);
        input.seek(absolute_start, ..absolute_start)?;
        check_cancelled(cancelled)?;
        let mut position = None;
        for (stream, packet) in input.packets() {
            check_cancelled(cancelled)?;
            if stream.index() != index {
                continue;
            }
            let Some(time) = packet.pts().or_else(|| packet.dts()) else {
                continue;
            };
            if time > target_tick {
                break;
            }
            if packet.is_key() && packet.position() >= 0 {
                position = Some(packet.position() as i64);
            }
        }
        if let Some(position) = position {
            return Ok(Some(TransportSeekPoint {
                position,
                start_microseconds: start,
            }));
        }
        preroll = if preroll == 0 {
            1_000_000
        } else {
            preroll.saturating_mul(2)
        }
        .min(target_us);
    }
}

#[cfg(test)]
pub(crate) fn preview_input(
    path: &Path,
    media_type: Type,
    target: Duration,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(Duration, usize), DecodeError> {
    preview_input_for_track(path, None, media_type, target, cancelled)
}

pub(crate) fn preview_input_for_track(
    path: &Path,
    track: Option<VideoTrackId>,
    media_type: Type,
    target: Duration,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<(Duration, usize), DecodeError> {
    check_cancelled(cancelled)?;
    ffmpeg::init()?;
    let mut input = format::input(path)?;
    check_cancelled(cancelled)?;
    let stream = if media_type == Type::Video && track.is_some() {
        video_tracks::selected_config(&input, track)?.index
    } else {
        input
            .streams()
            .best(media_type)
            .ok_or(DecodeError::NoMediaStream)?
            .index()
    };
    if media_type != Type::Video || target.is_zero() {
        return Ok((target, stream));
    }
    let target_time = MediaTime::from_nanoseconds(target.as_nanos().min(i64::MAX as u128) as i64);
    let start = transport_seek_point_for_track(&mut input, target_time, track, cancelled)?
        .map(|point| Duration::from_micros(point.start_microseconds as u64))
        .unwrap_or(target);
    Ok((start, stream))
}

#[cfg(test)]
pub(crate) fn preview_last_video_time(
    path: &Path,
    target: Duration,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<Duration>, DecodeError> {
    preview_last_video_time_for_track(path, None, target, cancelled)
}

pub(crate) fn preview_last_video_time_for_track(
    path: &Path,
    track: Option<VideoTrackId>,
    target: Duration,
    cancelled: &(dyn Fn() -> bool + Sync),
) -> Result<Option<Duration>, DecodeError> {
    check_cancelled(cancelled)?;
    ffmpeg::init()?;
    let mut input = format::input(path)?;
    let config = video_tracks::selected_config(&input, track)?;
    let mut decoder = codec::context::Context::from_parameters(config.parameters)?
        .decoder()
        .video()?;
    let origin = input_origin(&input);
    let target = MediaTime::from_nanoseconds(target.as_nanos().min(i64::MAX as u128) as i64);
    seek_input_with_tracks(&mut input, target, true, None, track, cancelled)?;
    let mut last = None;
    let mut receive = |decoder: &mut codec::decoder::Video| -> Result<(), DecodeError> {
        loop {
            check_cancelled(cancelled)?;
            let mut decoded = frame::Video::empty();
            match decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    if let Some(timestamp) = decoded.timestamp() {
                        let time = timestamp_to_media_time(Some(timestamp), config.time_base);
                        last = Some(Duration::from_nanos(time.as_nanoseconds().max(0) as u64));
                    }
                }
                Err(error) if decoder_is_drained(error) => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
    };
    for (stream, mut packet) in input.packets() {
        check_cancelled(cancelled)?;
        if stream.index() == config.index {
            normalize_packet_time(&mut packet, stream.time_base(), origin);
            decoder.send_packet(&packet)?;
            receive(&mut decoder)?;
        }
    }
    check_cancelled(cancelled)?;
    decoder.send_eof()?;
    receive(&mut decoder)?;
    Ok(last)
}

fn check_cancelled(cancelled: &(dyn Fn() -> bool + Sync)) -> Result<(), DecodeError> {
    if cancelled() {
        Err(DecodeError::ConsumerClosed)
    } else {
        Ok(())
    }
}

pub(crate) fn input_origin(input: &format::context::Input) -> i64 {
    // The owning input is immutably borrowed on its current thread. Read only the
    // initialized scalar; no pointer escapes or concurrent demux access occurs.
    let start = unsafe { (*input.as_ptr()).start_time };
    if start == ffmpeg::ffi::AV_NOPTS_VALUE {
        0
    } else {
        start
    }
}

fn normalize_packet_time(packet: &mut ffmpeg::Packet, time_base: Rational, origin: i64) {
    let offset = origin.rescale(ffmpeg::rescale::TIME_BASE, time_base);
    packet.set_pts(packet.pts().map(|time| time.saturating_sub(offset)));
    packet.set_dts(packet.dts().map(|time| time.saturating_sub(offset)));
}

#[cfg(test)]
pub(crate) fn probe_audio_format(path: &Path) -> Result<Option<AudioFormat>, DecodeError> {
    probe_audio_track_format(path, None)
}

pub(crate) fn probe_audio_track_format(
    path: &Path,
    track: Option<AudioTrackId>,
) -> Result<Option<AudioFormat>, DecodeError> {
    ffmpeg::init()?;
    let input = format::input(path)?;
    Ok(audio_tracks::selected_config(&input, track)?
        .map(create_audio_pipeline_from)
        .transpose()?
        .map(|pipeline| pipeline.output_format))
}

pub(crate) struct PlaybackFormats {
    pub audio_format: Option<AudioFormat>,
    pub source_video_frame_rate: Option<f64>,
    pub source_video_grid_rate: Option<f64>,
    pub source_video_grid_origin: MediaTime,
    pub audio_tracks: towavue_core::AudioTrackCatalog,
    pub video_tracks: towavue_core::VideoTrackCatalog,
    pub subtitle_tracks: Vec<towavue_core::SubtitleTrack>,
}

/// Reuse the initial playback probe for descriptive video metadata; no second
/// file open or render-thread probing is required to display source FPS.
#[cfg(test)]
pub(crate) fn probe_playback_formats(
    path: &Path,
    track: Option<AudioTrackId>,
) -> Result<PlaybackFormats, DecodeError> {
    probe_playback_formats_with_video(path, track, None)
}

pub(crate) fn probe_playback_formats_with_video(
    path: &Path,
    track: Option<AudioTrackId>,
    video_track: Option<VideoTrackId>,
) -> Result<PlaybackFormats, DecodeError> {
    probe_playback_formats_cancellable(path, track, video_track, None, None)
}

pub(crate) fn probe_playback_formats_cancellable(
    path: &Path,
    track: Option<AudioTrackId>,
    video_track: Option<VideoTrackId>,
    cancellation: Option<crate::Cancellation>,
    output: Option<(
        towavue_core::AudioTrackSelection,
        &towavue_core::AudioTrackOutput,
    )>,
) -> Result<PlaybackFormats, DecodeError> {
    ffmpeg::init()?;
    let input = match cancellation {
        Some(cancel) => format::input_with_interrupt(path, move || cancel.is_cancelled())?,
        None => format::input(path)?,
    };
    let selected_video = video_tracks::selected_stream(&input, video_track)?;
    let fps = selected_video.as_ref().and_then(|stream| {
        positive_frame_rate(stream.avg_frame_rate()).or_else(|| positive_frame_rate(stream.rate()))
    });
    // FFmpeg's base rate represents timestamp spacing. The average frame
    // count per second is descriptive metadata, not a grid for VFR timestamps.
    let grid_rate = selected_video.as_ref().and_then(|stream| {
        positive_frame_rate(stream.rate()).or_else(|| positive_frame_rate(stream.avg_frame_rate()))
    });
    let grid_origin = selected_video.as_ref().map_or(MediaTime::ZERO, |stream| {
        let start = stream.start_time();
        if start == ffmpeg::ffi::AV_NOPTS_VALUE {
            MediaTime::ZERO
        } else {
            // Match packet normalization exactly, including the time-base rounding.
            let offset =
                input_origin(&input).rescale(ffmpeg::rescale::TIME_BASE, stream.time_base());
            timestamp_to_media_time(Some(start.saturating_sub(offset)), stream.time_base())
        }
    });
    let audio_tracks = audio_tracks::catalog(&input);
    let format_for = |track| -> Result<_, DecodeError> {
        Ok(audio_tracks::selected_config(&input, track)?
            .map(create_audio_pipeline_from)
            .transpose()?
            .map(|pipeline| pipeline.output_format))
    };
    let mut audio_format = format_for(track)?;
    // Resolve edited track inclusion against the same open demuxer. Preserve
    // validation of the selected track even when its output is disabled.
    if let Some((selection, output)) = output
        && *output != Default::default()
    {
        let preferred = track.or(audio_tracks.preferred);
        let enabled = if selection == towavue_core::AudioTrackSelection::All {
            audio_tracks
                .tracks
                .iter()
                .find(|item| output.is_enabled(item.id))
                .map(|item| item.id)
        } else {
            preferred.filter(|id| output.is_enabled(*id))
        };
        audio_format = match enabled {
            None => None,
            Some(id) if Some(id) == preferred => audio_format,
            Some(id) => format_for(Some(id))?,
        };
    }
    Ok(PlaybackFormats {
        audio_format,
        source_video_frame_rate: fps,
        source_video_grid_rate: grid_rate,
        source_video_grid_origin: grid_origin,
        audio_tracks,
        video_tracks: video_tracks::catalog(&input),
        subtitle_tracks: crate::subtitles::catalog(&input),
    })
}

fn positive_frame_rate(rate: Rational) -> Option<f64> {
    (rate.numerator() > 0 && rate.denominator() > 0)
        .then(|| f64::from(rate.numerator()) / f64::from(rate.denominator()))
}

fn create_video_pipeline(
    input: &format::context::Input,
) -> Result<Option<VideoPipeline>, DecodeError> {
    best_stream_config(input, Type::Video)
        .map(|config| create_video_pipeline_from(config, false))
        .transpose()
}

fn create_video_pipeline_from(
    config: StreamConfig,
    parallel: bool,
) -> Result<VideoPipeline, DecodeError> {
    let orientation = VideoOrientation::from_bytes(config.display_matrix.as_deref())?;
    let mut context = codec::context::Context::from_parameters(config.parameters)?;
    // A single 4K ProRes frame can exceed the audio clock's lateness budget.
    // Parallelize slices within the frame without queuing extra frames on seek.
    if parallel && context.id() == codec::Id::PRORES {
        context.set_threading(codec::threading::Config {
            kind: codec::threading::Type::Slice,
            count: thread::available_parallelism().map_or(1, |n| n.get().min(4)),
        });
    }
    let decoder = context.decoder().video()?;
    let scaler = scaling::Context::get(
        decoder.format(),
        decoder.width(),
        decoder.height(),
        Pixel::RGBA,
        decoder.width(),
        decoder.height(),
        Flags::BILINEAR,
    )?;
    Ok(VideoPipeline {
        stream_index: config.index,
        time_base: config.time_base,
        decoder,
        scaler,
        orientation,
    })
}

fn create_hardware_video_pipeline_from(
    config: StreamConfig,
    device: &GraphicsDevice,
) -> Result<HardwareVideoPipeline, DecodeError> {
    let orientation = VideoOrientation::from_bytes(config.display_matrix.as_deref())?;
    let mut context = codec::context::Context::from_parameters(config.parameters)?;
    let decoder = d3d11va_decoder(context.id()).ok_or_else(|| {
        DecodeError::HardwareUnavailable(format!(
            "codec {:?} does not expose a D3D11VA configuration",
            context.id()
        ))
    })?;
    configure_d3d11va(&mut context, device)?;
    let decoder = context.decoder().open_as(decoder)?.video()?;
    let transfer =
        classify_transfer(decoder.color_transfer_characteristic()).unwrap_or(VideoTransfer::Sdr);
    Ok(HardwareVideoPipeline {
        preroll: None,
        #[cfg(test)]
        creation_id: hardware_reuse::next_creation_id(),
        time_base: config.time_base,
        decoder,
        transfer,
        orientation,
    })
}

fn d3d11va_decoder(id: codec::Id) -> Option<ffmpeg::Codec> {
    if let Some(decoder) = codec::decoder::find(id)
        && codec_supports_d3d11va(decoder)
    {
        return Some(decoder);
    }
    // FFmpeg's preferred software decoder may have no hardware configurations
    // (for example libdav1d for AV1). Search the same codec's implementations;
    // software fallback still uses the unmodified preferred decoder.
    // SAFETY: the iterator returns immutable, process-lifetime codec metadata.
    // Its local opaque cursor is used only on this thread. Codec borrows that
    // static metadata; it neither frees it nor owns a decoder instance.
    unsafe {
        let mut cursor = std::ptr::null_mut();
        loop {
            let raw = ffmpeg::ffi::av_codec_iterate(&mut cursor);
            if raw.is_null() {
                return None;
            }
            let decoder = ffmpeg::Codec::wrap(raw);
            if decoder.is_decoder() && decoder.id() == id && codec_supports_d3d11va(decoder) {
                return Some(decoder);
            }
        }
    }
}

fn codec_supports_d3d11va(decoder: ffmpeg::Codec) -> bool {
    // AVCodecHWConfig entries are immutable codec metadata terminated by null.
    unsafe {
        let mut index = 0;
        loop {
            let configuration = ffmpeg::ffi::avcodec_get_hw_config(decoder.as_ptr(), index);
            if configuration.is_null() {
                return false;
            }
            let supports_device_context = (*configuration).methods
                & ffmpeg::ffi::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32
                != 0;
            if supports_device_context
                && (*configuration).device_type
                    == ffmpeg::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA
                && (*configuration).pix_fmt == ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_D3D11
            {
                return true;
            }
            index += 1;
        }
    }
}

#[cfg(test)]
mod hardware_decoder_selection_tests {
    use super::*;

    #[test]
    fn av1_hardware_selection_is_independent_of_the_software_default() {
        ffmpeg::init().expect("FFmpeg");
        let software = codec::decoder::find(codec::Id::AV1).expect("bundled AV1 decoder");
        let hardware = d3d11va_decoder(codec::Id::AV1).expect("bundled AV1 D3D11VA decoder");
        assert_eq!(hardware.id(), codec::Id::AV1);
        assert!(hardware.is_decoder() && codec_supports_d3d11va(hardware));
        assert!(codec::decoder::find(codec::Id::AV1) == Some(software));
        assert!(d3d11va_decoder(codec::Id::PCM_S16LE).is_none());
    }

    #[test]
    #[ignore = "Explicit AV1 reference and physical D3D11VA device; GPU readback only for pixel verification"]
    fn reference_av1_hardware_seeks_match_software_pixels() {
        let path = std::path::PathBuf::from(
            std::env::var_os("TOWAVUE_SEEK_REFERENCE_SOURCE").expect("explicit AV1 reference"),
        );
        let stamp = || {
            let metadata = std::fs::metadata(&path).expect("reference metadata");
            (metadata.len(), metadata.modified().expect("mtime"))
        };
        let before = stamp();
        ffmpeg::init().expect("FFmpeg");
        let probe = format::input(&path).expect("reference probe");
        assert_eq!(
            probe
                .streams()
                .best(Type::Video)
                .expect("video")
                .parameters()
                .id(),
            codec::Id::AV1
        );
        let duration = probe.duration();
        assert!(duration > 0);
        drop(probe);
        let device = GraphicsDevice::hardware_for_test().expect("hardware device");
        for fraction in [0, 7, 2, 8, 3, 1] {
            let target = MediaTime::from_nanoseconds(duration * 1000 * fraction / 10);
            let mut hardware = None;
            let mut input = ParallelInput::open(&path, &|| false).expect("hardware input");
            let result = input.decode_hardware(&device, target, None, &|| false, |item| {
                if let ParallelRuntimeDecodeOutput::Item(RuntimeDecodeOutput::Video(frame)) = item {
                    let HardwareFrameBacking::Decoded(native) = &frame.backing else {
                        panic!("fresh decoder surface");
                    };
                    let mut transferred = frame::Video::empty();
                    // SAFETY: both AVFrames are live exclusive/immutable borrows.
                    // The decoded frame retains its device/surface throughout the
                    // synchronous transfer; the test owns the output allocation.
                    let result = unsafe {
                        ffmpeg::ffi::av_hwframe_transfer_data(
                            transferred.as_mut_ptr(),
                            native.as_ptr(),
                            0,
                        )
                    };
                    assert!(result >= 0, "hardware frame readback: {result}");
                    let mut scaler = scaling::Context::get(
                        transferred.format(),
                        frame.width,
                        frame.height,
                        Pixel::RGBA,
                        frame.width,
                        frame.height,
                        Flags::BILINEAR,
                    )
                    .expect("reference conversion");
                    let mut rgba = frame::Video::empty();
                    scaler.run(&transferred, &mut rgba).expect("reference RGBA");
                    let pixels: Vec<u8> = rgba
                        .data(0)
                        .chunks_exact(rgba.stride(0))
                        .take(frame.height as usize)
                        .flat_map(|row| row[..frame.width as usize * 4].iter().copied())
                        .collect();
                    hardware = Some((frame.presentation_time, frame.width, frame.height, pixels));
                    false
                } else {
                    true
                }
            });
            assert!(
                matches!(result, Err(DecodeError::ConsumerClosed)),
                "hardware decode: {result:?}"
            );
            drop(input);
            let (time, width, height, pixels) = hardware.expect("actual hardware frame");
            let mut software = None;
            let result =
                decode_file_parallel(&path, target, None, Some(DecodeStream::Video), |item| {
                    if let ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) = item {
                        software = Some(frame);
                        false
                    } else {
                        true
                    }
                });
            assert!(matches!(result, Err(DecodeError::ConsumerClosed)));
            let software = software.expect("software frame");
            assert_eq!(
                (time, width, height),
                (software.presentation_time, software.width, software.height)
            );
            assert_eq!(pixels.len(), software.rgba.len());
            let maximum = pixels
                .iter()
                .zip(&software.rgba)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(maximum <= 2, "RGBA rounding bound exceeded: {maximum}");
            println!(
                "AV1_HARDWARE_PIXELS fraction={fraction}/10 max_channel_error={maximum} size={width}x{height}"
            );
        }
        assert_eq!(stamp(), before, "reference changed");
    }
}

fn configure_d3d11va(
    context: &mut codec::context::Context,
    device: &GraphicsDevice,
) -> Result<(), DecodeError> {
    // FFmpeg takes ownership of both the AVBufferRef assigned to AVCodecContext
    // and the cloned COM reference stored in AVD3D11VADeviceContext.
    unsafe {
        let mut device_ref = ffmpeg::ffi::av_hwdevice_ctx_alloc(
            ffmpeg::ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
        );
        if device_ref.is_null() {
            return Err(DecodeError::HardwareUnavailable(
                "FFmpeg could not allocate a D3D11VA device context".to_owned(),
            ));
        }
        let hardware_context = (*device_ref).data.cast::<ffmpeg::ffi::AVHWDeviceContext>();
        let d3d11_context = (*hardware_context)
            .hwctx
            .cast::<ffmpeg::ffi::AVD3D11VADeviceContext>();
        (*d3d11_context).device = device.clone_raw().cast();
        let result = ffmpeg::ffi::av_hwdevice_ctx_init(device_ref);
        if result < 0 {
            ffmpeg::ffi::av_buffer_unref(&mut device_ref);
            return Err(DecodeError::HardwareUnavailable(
                ffmpeg::Error::from(result).to_string(),
            ));
        }

        let codec_context = context.as_mut_ptr();
        (*codec_context).hw_device_ctx = device_ref;
        (*codec_context).get_format = Some(select_d3d11_pixel_format);
        (*codec_context).extra_hw_frames = 4;
        // Each packet carries an owned native policy reference, including across
        // FFmpeg frame threads. No post-open private-option mutation is needed.
        if hardware_preroll::supports(context.id()) {
            (*codec_context).flags |= ffmpeg::ffi::AV_CODEC_FLAG_COPY_OPAQUE as i32;
        }
    }
    Ok(())
}

unsafe extern "C" fn select_d3d11_pixel_format(
    _context: *mut ffmpeg::ffi::AVCodecContext,
    formats: *const ffmpeg::ffi::AVPixelFormat,
) -> ffmpeg::ffi::AVPixelFormat {
    // FFmpeg owns a valid AV_PIX_FMT_NONE-terminated array for the duration
    // of this callback; no pointer or element is retained after returning.
    let mut current = formats;
    while unsafe { *current } != ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_NONE {
        if unsafe { *current } == ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_D3D11 {
            return ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_D3D11;
        }
        current = unsafe { current.add(1) };
    }
    ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_NONE
}

fn create_audio_pipeline(
    input: &format::context::Input,
) -> Result<Option<AudioPipeline>, DecodeError> {
    best_stream_config(input, Type::Audio)
        .map(create_audio_pipeline_from)
        .transpose()
}

fn create_audio_pipeline_from(config: StreamConfig) -> Result<AudioPipeline, DecodeError> {
    let context = codec::context::Context::from_parameters(config.parameters)?;
    let mut decoder = context.decoder();
    // Trimming codec priming must also advance the decoded frame's timestamp.
    decoder.set_packet_time_base(config.time_base);
    let decoder = decoder.audio()?;
    let source_layout = if decoder.channel_layout().is_empty() {
        ChannelLayout::default(decoder.channels() as i32)
    } else {
        decoder.channel_layout()
    };
    let sample_rate = decoder.rate();
    let output_format = AudioFormat {
        sample_rate,
        channels: OUTPUT_AUDIO_CHANNELS as u16,
    };
    let resampler = resampling::Context::get(
        decoder.format(),
        source_layout,
        sample_rate,
        Sample::F32(ffmpeg::format::sample::Type::Packed),
        ChannelLayout::STEREO,
        sample_rate,
    )?;
    Ok(AudioPipeline {
        quantized_timestamps: config.quantized_audio_timestamps,
        stream_index: config.index,
        time_base: config.time_base,
        decoder,
        resampler,
        output_format,
        next_presentation_time: MediaTime::ZERO,
        next_sample: ffmpeg::ffi::AV_NOPTS_VALUE,
        sample_preroll: None,
        packet_samples: None,
    })
}

// Attached album artwork is not a timed video stream. It remains available to
// still-frame extraction, but playback must never seek a cover image's timeline.
fn playback_video_stream(input: &format::context::Input) -> Option<ffmpeg::Stream<'_>> {
    let timed = |stream: &ffmpeg::Stream<'_>| {
        stream.parameters().medium() == Type::Video
            && !stream
                .disposition()
                .contains(ffmpeg::format::stream::Disposition::ATTACHED_PIC)
    };
    input
        .streams()
        .best(Type::Video)
        .filter(timed)
        .or_else(|| input.streams().find(timed))
}

fn best_stream_config(input: &format::context::Input, media_type: Type) -> Option<StreamConfig> {
    input.streams().best(media_type).map(stream_config)
}

fn stream_config(stream: ffmpeg::Stream<'_>) -> StreamConfig {
    // Parameters returned by Stream retain their native owner, not an immutable
    // copy. Freeze the signature/config before the demux worker starts reading.
    let parameters = stream.parameters().clone();
    StreamConfig {
        quantized_audio_timestamps: crate::audio_timestamps::quantized_aac(&stream),
        index: stream.index(),
        time_base: stream.time_base(),
        parameters,
        display_matrix: stream
            .side_data()
            .find(|data| data.kind() == ffmpeg::codec::packet::side_data::Type::DisplayMatrix)
            .map(|data| data.data().to_vec()),
    }
}

fn copy_video_frame(
    decoded: &frame::Video,
    rgba: &frame::Video,
    time_base: Rational,
    orientation: VideoOrientation,
) -> Result<VideoFrame, DecodeError> {
    let width = rgba.width() as usize;
    let height = rgba.height() as usize;
    let row_bytes = width.checked_mul(4).ok_or(DecodeError::FrameTooLarge)?;
    let buffer_len = row_bytes
        .checked_mul(height)
        .ok_or(DecodeError::FrameTooLarge)?;
    let mut pixels = vec![0; buffer_len];
    let source = rgba.data(0);
    let stride = rgba.stride(0);
    for row in 0..height {
        let source_start = row * stride;
        let target_start = row * row_bytes;
        pixels[target_start..target_start + row_bytes]
            .copy_from_slice(&source[source_start..source_start + row_bytes]);
    }

    Ok(VideoFrame {
        presentation_time: timestamp_to_media_time(decoded.timestamp(), time_base),
        duration: frame_duration(decoded.packet().duration, time_base),
        width: rgba.width(),
        height: rgba.height(),
        pixel_aspect: pixel_aspect(decoded.aspect_ratio()),
        orientation: frame_orientation(decoded, orientation)?,
        rgba: pixels,
    })
}

fn pixel_aspect(ratio: Rational) -> f32 {
    if ratio.numerator() > 0 && ratio.denominator() > 0 {
        ratio.numerator() as f32 / ratio.denominator() as f32
    } else {
        1.0
    }
}

fn emit_audio_frame(
    frame: &frame::Audio,
    presentation_time: MediaTime,
    format: AudioFormat,
    emit: &mut impl FnMut(DecodeOutput) -> bool,
    summary: &mut DecodeSummary,
) -> Result<(), DecodeError> {
    if frame.samples() == 0 {
        return Ok(());
    }
    let byte_count = frame
        .samples()
        .checked_mul(OUTPUT_AUDIO_CHANNELS)
        .and_then(|samples| samples.checked_mul(BYTES_PER_F32))
        .ok_or(DecodeError::FrameTooLarge)?;
    let bytes = frame.data(0)[..byte_count].to_vec();
    let frames = frame.samples();
    if !emit(DecodeOutput::Audio(AudioChunk {
        presentation_time,
        format,
        frames,
        bytes,
    })) {
        return Err(DecodeError::ConsumerClosed);
    }
    summary.audio_frames += frames as u64;
    Ok(())
}

fn timestamp_to_media_time(timestamp: Option<i64>, time_base: Rational) -> MediaTime {
    let timestamp = i128::from(timestamp.unwrap_or(0));
    let numerator = i128::from(time_base.numerator());
    let denominator = i128::from(time_base.denominator());
    let nanoseconds = timestamp
        .saturating_mul(numerator)
        .saturating_mul(1_000_000_000)
        / denominator;
    MediaTime::from_nanoseconds(nanoseconds.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
}

fn frame_duration(duration: i64, time_base: Rational) -> Option<Duration> {
    if duration <= 0 || time_base.numerator() <= 0 || time_base.denominator() <= 0 {
        return None;
    }
    Some(Duration::from_nanos(
        timestamp_to_media_time(Some(duration), time_base).as_nanoseconds() as u64,
    ))
}

fn decoder_is_drained(error: ffmpeg::Error) -> bool {
    error == ffmpeg::Error::Eof
        || matches!(error, ffmpeg::Error::Other { errno } if errno == ffmpeg::error::EAGAIN)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ffmpeg_next::ffi::AVPixelFormat;
    use ffmpeg_next::{Rational, color};
    use towavue_core::MediaTime;

    use super::{
        DecodeOutput, ParallelSoftwareDecodeOutput, VideoTransfer, classify_transfer,
        decode_file_from, select_d3d11_pixel_format, timestamp_to_media_time,
    };

    #[test]
    fn prores_slices_match_serial_pixels_and_seek_timestamps() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("towavue-prores-{unique}.mov"));
        let executable = std::env::var_os("FFMPEG_DIR")
            .map(std::path::PathBuf::from)
            .map(|path| path.join("bin/ffmpeg.exe"))
            .unwrap_or_else(|| "ffmpeg.exe".into());
        let output = crate::hidden_test_command(executable)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30:duration=0.4",
                "-c:v",
                "prores_ks",
                "-profile:v",
                "2",
                "-pix_fmt",
                "yuv422p10le",
                "-threads",
                "1",
            ])
            .arg(&path)
            .output()
            .expect("generate ProRes fixture");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let start = MediaTime::from_nanoseconds(100_000_000);
        let mut reference = Vec::new();
        decode_file_from(&path, start, |output| {
            if let DecodeOutput::Video(frame) = output {
                reference.push((frame.presentation_time, frame.rgba));
            }
            true
        })
        .expect("serial decode");
        let mut parallel = Vec::new();
        super::decode_file_parallel(
            &path,
            start,
            None,
            Some(super::DecodeStream::Video),
            |output| {
                if let ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) = output {
                    parallel.push((frame.presentation_time, frame.rgba));
                }
                true
            },
        )
        .expect("parallel decode");
        std::fs::remove_file(path).expect("remove owned fixture");
        assert_eq!(reference.len(), 9);
        assert_eq!(reference.len(), parallel.len());
        for ((time, pixels), (actual, rgba)) in reference.iter().zip(parallel) {
            assert_eq!(*time, actual);
            assert!(*pixels == rgba, "ProRes pixels differ at {time:?}");
        }
    }

    #[test]
    fn playback_probe_reports_source_frame_rate_without_decoding_or_retiming_it() {
        for rate in [
            Rational(0, 1),
            Rational(1, 0),
            Rational(-1, 1),
            Rational(1, -1),
        ] {
            assert_eq!(super::positive_frame_rate(rate), None);
        }
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let executable = std::env::var_os("FFMPEG_DIR")
            .map(std::path::PathBuf::from)
            .map(|path| path.join("bin/ffmpeg.exe"))
            .unwrap_or_else(|| "ffmpeg.exe".into());
        for (index, rate, expected) in [(0, "25", 25.0), (1, "30000/1001", 30000.0 / 1001.0)] {
            let path =
                std::env::temp_dir().join(format!("towavue-source-fps-{unique}-{index}.nut"));
            let output = crate::hidden_test_command(&executable)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=size=32x24:rate={rate}:duration=0.2"),
                    "-c:v",
                    "ffv1",
                ])
                .arg(&path)
                .output()
                .expect("owned video fixture");
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let super::PlaybackFormats {
                audio_format: audio,
                source_video_frame_rate: fps,
                ..
            } = super::probe_playback_formats(&path, None).expect("probe");
            assert!(audio.is_none());
            assert!((fps.expect("video FPS") - expected).abs() < 0.000001);
            let mut session = crate::PlaybackSession::open_paused(
                &path,
                crate::GraphicsDevice::warp_for_test().expect("WARP"),
                0.0,
                1.0,
                towavue_core::PlaybackRange::default(),
                |_| {},
            )
            .expect("video session");
            assert_eq!(session.source_video_frame_rate(), fps);
            session
                .set_rate_at(MediaTime::ZERO, 2.0, true)
                .expect("speed");
            assert_eq!(
                session.source_video_frame_rate(),
                fps,
                "source FPS is not display throughput"
            );
            drop(session);
            std::fs::remove_file(path).expect("remove owned video fixture");
        }
    }

    #[test]
    fn timestamp_conversion_uses_stream_time_base() {
        let time = timestamp_to_media_time(Some(90_000), Rational::new(1, 90_000));

        assert_eq!(time.as_nanoseconds(), 1_000_000_000);
    }

    #[test]
    fn video_frame_duration_uses_positive_source_ticks_and_valid_time_bases() {
        assert_eq!(
            super::frame_duration(45000, Rational(1, 90000)),
            Some(std::time::Duration::from_millis(500))
        );
        assert_eq!(
            super::frame_duration(1, Rational(1001, 30000)),
            Some(std::time::Duration::from_nanos(33_366_666))
        );
        for (duration, time_base) in [
            (0, Rational(1, 1000)),
            (-1, Rational(1, 1000)),
            (1, Rational(0, 1000)),
            (1, Rational(-1, 1000)),
            (1, Rational(1, 0)),
            (1, Rational(1, -1000)),
        ] {
            assert_eq!(super::frame_duration(duration, time_base), None);
        }
    }

    #[test]
    fn packet_origin_keeps_stream_offsets_preroll_and_missing_timestamps() {
        use ffmpeg_next::{self as ffmpeg, Rescale};

        for origin in [0_i64, 11_378_667, -1_000_000] {
            for time_base in [Rational(1, 90_000), Rational(1, 48_000)] {
                let offset = origin.rescale(ffmpeg::rescale::TIME_BASE, time_base);
                let mut packet = ffmpeg::Packet::empty();
                packet.set_pts(Some(offset + 1_920));
                packet.set_dts(Some(offset - 960));
                packet.set_duration(1_024);
                super::normalize_packet_time(&mut packet, time_base, origin);
                assert_eq!(packet.pts(), Some(1_920));
                assert_eq!(packet.dts(), Some(-960));
                assert_eq!(packet.duration(), 1_024);
                packet.set_pts(None);
                packet.set_dts(None);
                super::normalize_packet_time(&mut packet, time_base, origin);
                assert_eq!((packet.pts(), packet.dts()), (None, None));
            }
        }
    }

    #[test]
    fn cancellation_interrupts_preroll_before_output_and_does_not_poison_the_next_decode() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
        let mut outputs = 0;
        let missing = path.with_extension("missing");
        let result = super::decode_file_parallel_cancellable(
            &missing,
            MediaTime::ZERO,
            None,
            None,
            &|| true,
            |_| {
                outputs += 1;
                true
            },
        );
        assert!(matches!(result, Err(super::DecodeError::ConsumerClosed)));
        assert_eq!(outputs, 0);

        let checks = AtomicUsize::new(0);
        let start = MediaTime::from_nanoseconds(1_800_000_000);
        let result = super::decode_file_parallel_cancellable(
            &path,
            start,
            None,
            Some(super::DecodeStream::Video),
            &|| checks.fetch_add(1, Ordering::Relaxed) >= 20,
            |_| {
                outputs += 1;
                true
            },
        );
        assert!(matches!(result, Err(super::DecodeError::ConsumerClosed)));
        assert_eq!(
            outputs, 0,
            "cancellation must not wait for target or emit EOF"
        );

        super::decode_file_parallel_cancellable(
            &path,
            start,
            None,
            Some(super::DecodeStream::Video),
            &|| false,
            |_| {
                outputs += 1;
                true
            },
        )
        .expect("fresh pipeline remains usable");
        assert!(outputs > 1, "fresh decode emits frames and EOF");
    }

    #[test]
    fn transport_seek_matches_full_decode_inside_short_and_long_gops() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let executable =
            std::path::PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"))
                .join("bin/ffmpeg.exe");
        for (codec, gop, b_frames) in [
            ("h264_mf", 30, 0),
            ("h264_mf", 120, 0),
            ("mpeg2video", 30, 2),
        ] {
            let path =
                std::env::temp_dir().join(format!("towavue-ts-seek-{unique}-{codec}-{gop}.ts"));
            let generated = crate::hidden_test_command(&executable)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc2=size=160x96:rate=30:duration=6",
                    "-c:v",
                    codec,
                    "-g",
                    &gop.to_string(),
                    "-bf",
                    &b_frames.to_string(),
                    "-output_ts_offset",
                    "10",
                ])
                .arg(&path)
                .output()
                .expect("generate GOP fixture");
            assert!(
                generated.status.success(),
                "{}",
                String::from_utf8_lossy(&generated.stderr)
            );
            let mut reference = Vec::new();
            super::decode_file(&path, |output| {
                if let DecodeOutput::Video(frame) = output {
                    reference.push((frame.presentation_time, frame.rgba));
                }
                true
            })
            .expect("full source decode");
            assert_eq!(reference.len(), 180);
            let mut retained =
                super::ParallelInput::open(&path, &|| false).expect("retained input");
            for start_ns in [0, 5_500_000_000, 0, 500_000_000, 0] {
                let start = MediaTime::from_nanoseconds(start_ns);
                let mut actual = Vec::new();
                retained
                    .decode_software(
                        start,
                        None,
                        Some(super::DecodeStream::Video),
                        &|| false,
                        |output| {
                            if let ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) =
                                output
                            {
                                actual.push((frame.presentation_time, frame.rgba));
                            }
                            true
                        },
                    )
                    .expect("reuse TS input after EOF");
                let expected: Vec<_> = reference
                    .iter()
                    .filter(|(time, _)| *time >= start)
                    .cloned()
                    .collect();
                assert!(
                    actual == expected,
                    "retained GOP {gop}, seek {start_ns}: {} versus {} frames",
                    actual.len(),
                    expected.len()
                );
            }
            drop(retained);
            let cache_path = path.with_extension("cache");
            let cache = crate::PreviewCache::new(cache_path.clone()).expect("preview cache");
            for start_ns in [500_000_000, 3_500_000_000, 5_500_000_000] {
                let start = MediaTime::from_nanoseconds(start_ns);
                let end = MediaTime::from_nanoseconds(start_ns + 200_000_000);
                let expected: Vec<_> = reference
                    .iter()
                    .filter(|(time, _)| *time >= start && *time < end)
                    .cloned()
                    .collect();
                let mut actual = Vec::new();
                super::decode_file_parallel(
                    &path,
                    start,
                    Some(end),
                    Some(super::DecodeStream::Video),
                    |output| {
                        if let ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) =
                            output
                        {
                            actual.push((frame.presentation_time, frame.rgba));
                        }
                        true
                    },
                )
                .expect("seek decode");
                assert!(
                    actual == expected,
                    "GOP {gop}, seek {start_ns}: {} frames instead of {}",
                    actual.len(),
                    expected.len()
                );
                let mut serial = None;
                let result = super::decode_file_from(&path, start, |output| {
                    if let DecodeOutput::Video(frame) = output {
                        serial = Some((frame.presentation_time, frame.rgba));
                        return false;
                    }
                    true
                });
                assert!(matches!(result, Err(super::DecodeError::ConsumerClosed)));
                assert!(
                    serial.as_ref() == expected.first(),
                    "serial seek at {start_ns}"
                );
                let thumbnail = cache
                    .thumbnail(&path, std::time::Duration::from_nanos(start_ns as u64), 160)
                    .expect("GOP thumbnail");
                assert_eq!((thumbnail.width, thumbnail.height), (160, 96));
                assert!(
                    thumbnail
                        .rgba
                        .iter()
                        .zip(&expected[0].1)
                        .all(|(actual, expected)| actual.abs_diff(*expected) <= 3),
                    "thumbnail chose a different frame at GOP {gop}, {start_ns}"
                );
            }
            let card = cache
                .thumbnail_view(&path, towavue_core::MediaKind::Video)
                .expect("GOP thumbnail_view");
            assert_eq!((card.image.width, card.image.height), (240, 160));
            let last = reference.last().expect("final TS frame");
            let thumbnail = cache
                .thumbnail(&path, std::time::Duration::from_secs(6), 160)
                .expect("terminal TS thumbnail");
            assert!(
                thumbnail
                    .rgba
                    .iter()
                    .zip(&last.1)
                    .all(|(actual, expected)| actual.abs_diff(*expected) <= 3),
                "terminal thumbnail at GOP {gop}"
            );
            let mut input = ffmpeg_next::format::input(&path).expect("inspect seek point");
            let point = super::transport_seek_point(
                &mut input,
                MediaTime::from_nanoseconds(5_500_000_000),
                &|| false,
            )
            .expect("find preroll")
            .expect("TS seek point");
            assert!(
                point.position > 0 && point.start_microseconds > 0,
                "late seek must not always decode from the beginning"
            );
            let checks = std::sync::atomic::AtomicUsize::new(0);
            let cancelled = super::transport_seek_point(
                &mut input,
                MediaTime::from_nanoseconds(5_500_000_000),
                &|| checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1,
            );
            assert!(
                matches!(cancelled, Err(super::DecodeError::ConsumerClosed)),
                "cancel during TS seek preparation"
            );
            drop(input);
            std::fs::remove_dir_all(cache_path).expect("remove owned preview cache");
            std::fs::remove_file(path).expect("remove owned GOP fixture");
        }
    }

    #[test]
    fn trim_audio_clips_partial_chunks_on_sample_boundaries_without_changing_samples() {
        let mut chunk = super::AudioChunk {
            presentation_time: MediaTime::from_nanoseconds(1_000_000_000),
            format: super::AudioFormat {
                sample_rate: 48_000,
                channels: 2,
            },
            frames: 16,
            bytes: (0..32)
                .flat_map(|value| (value as f32).to_le_bytes())
                .collect(),
        };
        let expected = chunk.bytes[16..48].to_vec();
        super::clip_audio_chunk(
            &mut chunk,
            MediaTime::from_nanoseconds(1_000_031_250),
            Some(MediaTime::from_nanoseconds(1_000_114_583)),
        );
        assert_eq!(chunk.frames, 4);
        assert_eq!(chunk.bytes, expected);
        assert_eq!(chunk.presentation_time.as_nanoseconds(), 1_000_041_667);
        super::clip_audio_chunk(&mut chunk, MediaTime::from_nanoseconds(2_000_000_000), None);
        assert_eq!(chunk.frames, 0);
        assert!(chunk.bytes.is_empty());
    }

    #[test]
    fn borrowed_audio_bounds_match_the_sample_grid_and_owned_clipping() {
        for sample_rate in [44100_u32, 48000, 96000, 192000] {
            for channels in [1_u16, 2, 4] {
                for origin in [-2003_i64, 0, 17019] {
                    for frames in [0_usize, 1, 17, 1001] {
                        let stride = usize::from(channels) * size_of::<f32>();
                        let chunk = super::AudioChunk {
                            presentation_time: MediaTime::from_nanoseconds(
                                origin * 1_000_000_000 / i64::from(sample_rate),
                            ),
                            format: super::AudioFormat {
                                sample_rate,
                                channels,
                            },
                            frames,
                            bytes: (0..frames * usize::from(channels))
                                .flat_map(|sample| (sample as f32).to_le_bytes())
                                .collect(),
                        };
                        for (start, end) in [
                            (-1, None),
                            (0, Some(frames as i64)),
                            (1, Some(4)),
                            (4, Some(5)),
                            (frames as i64 + 1, None),
                            (frames as i64 / 2, Some(frames as i64 / 2)),
                        ] {
                            for offset in [-1, 0, 1] {
                                let at = |frame| {
                                    MediaTime::from_nanoseconds(
                                        (origin + frame) * 1_000_000_000 / i64::from(sample_rate)
                                            + offset,
                                    )
                                };
                                let start = at(start);
                                let end = end.map(at);
                                let (kept, timestamp) =
                                    super::clip_audio_bounds(&chunk, start, end);
                                // Compare rational sample times directly, independently of
                                // the helper's rounded chunk origin and ceiling arithmetic.
                                let expected: Vec<_> = (0..frames)
                                    .filter(|index| {
                                        let sample_time =
                                            i128::from(origin + *index as i64) * 1_000_000_000;
                                        sample_time
                                            >= i128::from(start.as_nanoseconds())
                                                * i128::from(sample_rate)
                                            && end.is_none_or(|end| {
                                                sample_time
                                                    < i128::from(end.as_nanoseconds())
                                                        * i128::from(sample_rate)
                                            })
                                    })
                                    .flat_map(|index| {
                                        chunk.bytes[index * stride..(index + 1) * stride]
                                            .iter()
                                            .copied()
                                    })
                                    .collect();
                                let borrowed = &chunk.bytes[kept.start * stride..kept.end * stride];
                                assert!(
                                    borrowed == expected,
                                    "{sample_rate} Hz, {channels} channels, origin {origin}, {frames} frames"
                                );
                                let mut owned = super::AudioChunk {
                                    presentation_time: chunk.presentation_time,
                                    format: chunk.format,
                                    frames,
                                    bytes: chunk.bytes.clone(),
                                };
                                super::clip_audio_chunk(&mut owned, start, end);
                                assert_eq!(owned.bytes, borrowed);
                                assert_eq!(owned.frames, kept.len());
                                assert_eq!(owned.presentation_time, timestamp);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn coarse_audio_timestamps_follow_samples_but_preserve_gaps() {
        ffmpeg_next::init().expect("initialize FFmpeg");
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
        let input = ffmpeg_next::format::input(&path).expect("generated fixture");
        let mut pipeline = super::create_audio_pipeline(&input)
            .expect("audio pipeline")
            .expect("audio stream");
        pipeline.time_base = Rational(1, 1000);
        for rate in [44_100, 48_000] {
            pipeline.output_format.sample_rate = rate;
            pipeline.next_sample = ffmpeg_next::ffi::AV_NOPTS_VALUE;
            for index in 0..3000_i64 {
                let sample = index * 1024;
                let timestamp = (sample * 1000 + i64::from(rate) / 2) / i64::from(rate);
                let actual = pipeline.sample_presentation_time(Some(timestamp), 1024);
                assert_eq!(
                    actual.as_nanoseconds(),
                    sample * 1_000_000_000 / i64::from(rate)
                );
            }
            let predicted = pipeline.next_sample;
            assert_eq!(
                pipeline
                    .sample_presentation_time(None, 1024)
                    .as_nanoseconds(),
                predicted * 1_000_000_000 / i64::from(rate)
            );
            assert_eq!(
                pipeline
                    .sample_presentation_time(Some(100_000), 1024)
                    .as_nanoseconds(),
                100_000_000_000
            );
            assert_eq!(
                pipeline.sample_presentation_time(Some(0), 1024),
                MediaTime::ZERO
            );
        }
    }

    #[test]
    fn parallel_trim_stops_at_both_stream_boundaries_and_handles_unequal_lengths() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let executable = std::env::var_os("FFMPEG_DIR")
            .map(std::path::PathBuf::from)
            .map(|path| path.join("bin/ffmpeg.exe"))
            .unwrap_or_else(|| "ffmpeg.exe".into());
        for (video_seconds, audio_seconds) in [(4, 4), (1, 4), (4, 1)] {
            let path = std::env::temp_dir().join(format!(
                "towavue-trim-{unique}-{video_seconds}-{audio_seconds}.nut"
            ));
            let generated = crate::hidden_test_command(&executable)
                .args([
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("color=size=160x96:rate=10:duration={video_seconds}"),
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("sine=sample_rate=48000:duration={audio_seconds}"),
                    "-c:v",
                    "ffv1",
                    "-c:a",
                    "pcm_f32le",
                ])
                .arg(&path)
                .output()
                .expect("generate trim fixture");
            assert!(
                generated.status.success(),
                "{}",
                String::from_utf8_lossy(&generated.stderr)
            );
            for (start_ns, end_ns, expected_video) in [
                (205_000_000, 605_000_000, 4),
                (
                    2_000_000_000,
                    2_500_000_000,
                    if video_seconds == 1 { 0 } else { 5 },
                ),
            ] {
                let start = MediaTime::from_nanoseconds(start_ns);
                let end = MediaTime::from_nanoseconds(end_ns);
                for selected in [
                    None,
                    Some(super::DecodeStream::Video),
                    Some(super::DecodeStream::Audio),
                ] {
                    let (mut videos, mut samples, mut video_ends, mut audio_ends) = (0, 0, 0, 0);
                    super::decode_file_parallel(&path, start, Some(end), selected, |output| {
                        match output {
                            ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) => {
                                assert!(
                                    frame.presentation_time >= start
                                        && frame.presentation_time < end
                                );
                                assert_eq!(video_ends, 0);
                                videos += 1;
                            }
                            ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(chunk)) => {
                                assert!(
                                    chunk.presentation_time >= start
                                        && chunk.presentation_time < end
                                );
                                assert_eq!(audio_ends, 0);
                                samples += chunk.frames;
                            }
                            ParallelSoftwareDecodeOutput::VideoFinished => video_ends += 1,
                            ParallelSoftwareDecodeOutput::AudioSkipped(..) => {
                                panic!("strict decode must not skip data")
                            }
                            ParallelSoftwareDecodeOutput::AudioFinished => audio_ends += 1,
                        }
                        true
                    })
                    .expect("bounded trim decode");
                    let has_video = selected != Some(super::DecodeStream::Audio);
                    let has_audio = selected != Some(super::DecodeStream::Video);
                    assert_eq!(videos, if has_video { expected_video } else { 0 });
                    let expected_samples = if audio_seconds == 1 && start_ns == 2_000_000_000 {
                        0
                    } else {
                        ((end_ns - start_ns) * 48_000 / 1_000_000_000) as usize
                    };
                    assert_eq!(samples, if has_audio { expected_samples } else { 0 });
                    assert_eq!(
                        (video_ends, audio_ends),
                        (usize::from(has_video), usize::from(has_audio))
                    );
                }
            }
            assert!(
                matches!(
                    super::decode_file_parallel(
                        &path,
                        MediaTime::ZERO,
                        Some(MediaTime::from_nanoseconds(500_000_000)),
                        None,
                        |_| false
                    ),
                    Err(super::DecodeError::ConsumerClosed)
                ),
                "caller cancellation must not become successful range EOF"
            );
            std::fs::remove_file(path).expect("remove owned trim fixture");
        }
    }

    #[test]
    fn selected_stream_does_not_turn_subtitle_only_input_into_successful_media() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!("towavue-subtitle-only-{unique}.srt"));
        std::fs::write(
            &path,
            "1\n00:00:00,000 --> 00:00:01,000\nFixture subtitle\n",
        )
        .expect("subtitle fixture");
        for stream in [super::DecodeStream::Video, super::DecodeStream::Audio] {
            assert!(matches!(
                super::decode_file_parallel(
                    &path,
                    MediaTime::ZERO,
                    None,
                    Some(stream),
                    |_| panic!("no media output")
                ),
                Err(super::DecodeError::NoMediaStream)
            ));
        }
        std::fs::remove_file(path).expect("remove owned subtitle fixture");
    }

    #[test]
    fn selected_video_remains_bounded_and_completes_while_audio_consumer_is_blocked() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, mpsc};
        use std::time::Duration;
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
        let (audio_ready_tx, audio_ready_rx) = mpsc::sync_channel(1);
        let (release_tx, release_rx) = mpsc::sync_channel(1);
        let (video_tx, video_rx) = mpsc::sync_channel(2);
        let (done_tx, done_rx) = mpsc::sync_channel(1);
        let produced = Arc::new(AtomicUsize::new(0));
        let video_produced = Arc::clone(&produced);
        std::thread::scope(|scope| {
            let path = &path;
            let audio = scope.spawn(move || {
                super::decode_file_parallel(
                    path,
                    MediaTime::ZERO,
                    None,
                    Some(super::DecodeStream::Audio),
                    |output| {
                        assert!(matches!(
                            output,
                            ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(_))
                        ));
                        audio_ready_tx
                            .send(())
                            .expect("audio reached blocked output");
                        let _ = release_rx.recv();
                        false
                    },
                )
            });
            let audio_ready = audio_ready_rx.recv_timeout(Duration::from_secs(5));
            if audio_ready.is_err() {
                let _ = release_tx.send(());
            }
            assert!(audio_ready.is_ok());
            scope.spawn(move || {
                let result = super::decode_file_parallel(
                    path,
                    MediaTime::ZERO,
                    None,
                    Some(super::DecodeStream::Video),
                    |output| match output {
                        ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(frame)) => {
                            video_produced.fetch_add(1, Ordering::Relaxed);
                            video_tx.send(frame.presentation_time).is_ok()
                        }
                        ParallelSoftwareDecodeOutput::VideoFinished => true,
                        _ => panic!("selected video emitted audio"),
                    },
                );
                let _ = done_tx.send(result);
            });
            let first = video_rx.recv_timeout(Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(100));
            let bounded = produced.load(Ordering::Relaxed) <= 4;
            let mut frames = usize::from(first.is_ok());
            let mut previous = first.ok();
            let mut ordered = true;
            while let Ok(time) = video_rx.recv_timeout(Duration::from_secs(5)) {
                ordered &= previous.is_none_or(|last| last <= time);
                previous = Some(time);
                frames += 1;
            }
            drop(video_rx);
            let _ = release_tx.send(());
            let result = done_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("video completion")
                .expect("video decode");
            assert!(matches!(
                audio.join().expect("audio worker"),
                Err(super::DecodeError::ConsumerClosed)
            ));
            assert!(
                bounded,
                "only two queued frames and one producer-held frame after first receive"
            );
            assert!(ordered);
            assert_eq!(frames, 60);
            assert_eq!(result.video_frames, 60);
            assert_eq!(result.audio_frames, 0);
        });
    }

    #[test]
    fn pixel_aspect_preserves_valid_ratios_and_defaults_unspecified_values() {
        assert_eq!(super::pixel_aspect(Rational::new(2, 1)), 2.0);
        assert_eq!(super::pixel_aspect(Rational::new(0, 1)), 1.0);
        assert_eq!(super::pixel_aspect(Rational::new(1, 0)), 1.0);
        assert_eq!(super::pixel_aspect(Rational::new(-1, 2)), 1.0);
    }

    #[test]
    fn pcm_wav_without_channel_mask_decodes_mono_and_stereo() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        for channels in [1_u16, 2] {
            let data_len = 480 * u32::from(channels) * 2;
            let mut bytes = b"RIFF".to_vec();
            bytes.extend((36 + data_len).to_le_bytes());
            bytes.extend(b"WAVEfmt ");
            bytes.extend(16_u32.to_le_bytes());
            bytes.extend(1_u16.to_le_bytes());
            bytes.extend(channels.to_le_bytes());
            bytes.extend(48_000_u32.to_le_bytes());
            bytes.extend((48_000 * u32::from(channels) * 2).to_le_bytes());
            bytes.extend((channels * 2).to_le_bytes());
            bytes.extend(16_u16.to_le_bytes());
            bytes.extend(b"data");
            bytes.extend(data_len.to_le_bytes());
            for _ in 0..480 {
                bytes.extend(8192_i16.to_le_bytes());
                if channels == 2 {
                    bytes.extend((-4096_i16).to_le_bytes());
                }
            }
            let path = std::env::temp_dir().join(format!("towavue-pcm-{unique}-{channels}.wav"));
            std::fs::write(&path, bytes).expect("write PCM fixture");
            let verify = |output: DecodeOutput| {
                if let DecodeOutput::Audio(chunk) = output {
                    assert_eq!(chunk.format.sample_rate, 48_000);
                    assert_eq!(chunk.format.channels, 2);
                    for frame in chunk.bytes.as_chunks::<8>().0 {
                        let left = f32::from_le_bytes(frame[..4].try_into().expect("left sample"));
                        let right =
                            f32::from_le_bytes(frame[4..].try_into().expect("right sample"));
                        if channels == 1 {
                            assert!(left > 0.0);
                            assert_eq!(left, right);
                        } else {
                            assert_eq!(left, 0.25);
                            assert_eq!(right, -0.125);
                        }
                    }
                }
                true
            };
            let serial = super::decode_file(&path, verify);
            let parallel =
                super::decode_file_parallel(&path, MediaTime::ZERO, None, None, |output| {
                    if let ParallelSoftwareDecodeOutput::Item(item) = output {
                        verify(item);
                    }
                    true
                });
            let mut trimmed_samples = 0;
            let mut trim_ends = 0;
            super::decode_file_parallel(
                &path,
                MediaTime::from_nanoseconds(3_000_000),
                Some(MediaTime::from_nanoseconds(7_000_000)),
                None,
                |output| {
                    match output {
                        ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(chunk)) => {
                            trimmed_samples += chunk.frames
                        }
                        ParallelSoftwareDecodeOutput::AudioSkipped(..) => {
                            panic!("strict decode must not skip data")
                        }
                        ParallelSoftwareDecodeOutput::AudioFinished => trim_ends += 1,
                        _ => panic!("audio-only trim emitted video"),
                    }
                    true
                },
            )
            .expect("audio-only trim decode");
            assert_eq!(trimmed_samples, 192);
            assert_eq!(trim_ends, 1);
            std::fs::remove_file(path).expect("remove PCM fixture");
            assert_eq!(serial.expect("serial PCM decode").audio_frames, 480);
            assert_eq!(parallel.expect("parallel PCM decode").audio_frames, 480);
        }
    }

    #[test]
    fn missing_timestamp_maps_to_zero() {
        let time = timestamp_to_media_time(None, Rational::new(1, 1_000));

        assert_eq!(time.as_nanoseconds(), 0);
    }

    #[test]
    fn hardware_format_callback_selects_d3d11() {
        let formats = [
            AVPixelFormat::AV_PIX_FMT_YUV420P,
            AVPixelFormat::AV_PIX_FMT_D3D11,
            AVPixelFormat::AV_PIX_FMT_NONE,
        ];

        let selected = unsafe { select_d3d11_pixel_format(std::ptr::null_mut(), formats.as_ptr()) };

        assert_eq!(selected, AVPixelFormat::AV_PIX_FMT_D3D11);
    }

    #[test]
    fn classifies_hdr_transfer_metadata() {
        assert_eq!(
            classify_transfer(color::TransferCharacteristic::SMPTE2084),
            Some(VideoTransfer::Pq)
        );
        assert_eq!(
            classify_transfer(color::TransferCharacteristic::ARIB_STD_B67),
            Some(VideoTransfer::Hlg)
        );
        assert_eq!(
            classify_transfer(color::TransferCharacteristic::Unspecified),
            None
        );
    }

    #[test]
    fn terminal_seek_retains_the_last_frame_only_without_a_bounded_range() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/generated/m1/h264-aac.mp4");
        let mut reference = None;
        decode_file_from(&path, MediaTime::ZERO, |output| {
            if let DecodeOutput::Video(frame) = output {
                reference = Some(frame);
            }
            true
        })
        .expect("reference decode");
        let reference = reference.expect("last source frame");
        for target in [1_999_000_000, 2_000_000_000] {
            for end in [None, Some(MediaTime::from_nanoseconds(3_000_000_000))] {
                let mut frames = Vec::new();
                let mut finished = false;
                super::decode_file_parallel(
                    &path,
                    MediaTime::from_nanoseconds(target),
                    end,
                    Some(super::DecodeStream::Video),
                    |output| {
                        match output {
                            super::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(
                                frame,
                            )) => {
                                assert!(!finished);
                                frames.push(frame);
                            }
                            super::ParallelSoftwareDecodeOutput::VideoFinished => finished = true,
                            _ => {}
                        }
                        true
                    },
                )
                .expect("terminal seek");
                assert!(finished);
                assert_eq!(frames.len(), usize::from(end.is_none()));
                if let Some(frame) = frames.first() {
                    assert_eq!(frame.presentation_time, reference.presentation_time);
                    assert_eq!(frame.rgba, reference.rgba);
                }
            }
        }
        let mut calls = 0;
        let result = super::decode_file_parallel(
            &path,
            MediaTime::from_nanoseconds(2_000_000_000),
            None,
            Some(super::DecodeStream::Video),
            |output| {
                assert!(matches!(
                    output,
                    super::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(_))
                ));
                calls += 1;
                false
            },
        );
        assert!(matches!(result, Err(super::DecodeError::ConsumerClosed)));
        assert_eq!(calls, 1, "closed consumer must not receive a completion");
    }

    #[test]
    fn terminal_seek_matches_full_decode_with_unequal_streams_and_vfr() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let ffmpeg =
            std::path::PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"))
                .join("bin/ffmpeg.exe");
        for (extension, codec) in [("mkv", "ffv1"), ("mp4", "h264_mf")] {
            for (video_seconds, audio_seconds) in [(1, 4), (4, 1)] {
                let path = std::env::temp_dir().join(format!(
                    "towavue-terminal-{unique}-{video_seconds}-{audio_seconds}.{extension}"
                ));
                let generated = crate::hidden_test_command(&ffmpeg)
                    .args(["-v", "error", "-f", "lavfi", "-i"])
                    .arg(format!(
                        "testsrc2=size=160x96:rate=10:duration={video_seconds}"
                    ))
                    .args(["-f", "lavfi", "-i"])
                    .arg(format!("sine=sample_rate=48000:duration={audio_seconds}"))
                    .args([
                        "-vf",
                        "select='not(eq(mod(n,3),1))'",
                        "-fps_mode",
                        "vfr",
                        "-c:v",
                        codec,
                        "-c:a",
                        "aac",
                    ])
                    .arg(&path)
                    .output()
                    .expect("generate unequal VFR fixture");
                assert!(
                    generated.status.success(),
                    "{}",
                    String::from_utf8_lossy(&generated.stderr)
                );
                let mut reference = None;
                let mut times = Vec::new();
                decode_file_from(&path, MediaTime::ZERO, |output| {
                    if let DecodeOutput::Video(frame) = output {
                        times.push(frame.presentation_time.as_nanoseconds());
                        reference = Some(frame);
                    }
                    true
                })
                .expect("reference decode");
                assert!(
                    times.windows(3).any(|t| t[1] - t[0] != t[2] - t[1]),
                    "fixture must be VFR"
                );
                let reference = reference.expect("final source frame");
                for selected in [None, Some(super::DecodeStream::Video)] {
                    let mut frames = Vec::new();
                    super::decode_file_parallel(
                        &path,
                        MediaTime::from_nanoseconds(4_100_000_000),
                        None,
                        selected,
                        |output| {
                            if let super::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(
                                frame,
                            )) = output
                            {
                                frames.push(frame);
                            }
                            true
                        },
                    )
                    .expect("terminal VFR seek");
                    assert_eq!(
                        frames.len(),
                        1,
                        "{path:?}, video-only: {}",
                        selected.is_some()
                    );
                    assert_eq!(frames[0].presentation_time, reference.presentation_time);
                    assert_eq!(frames[0].rgba, reference.rgba);
                }
                std::fs::remove_file(path).expect("remove generated terminal fixture");
            }
        }
    }

    #[test]
    fn seek_discards_output_before_target() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("generated")
            .join("m1")
            .join("h264-aac.mp4");
        assert!(path.is_file(), "run scripts/generate-m1-fixtures.ps1");
        let target = MediaTime::from_nanoseconds(1_000_000_000);
        let mut output_count = 0;

        decode_file_from(&path, target, |output| {
            let presentation_time = match output {
                DecodeOutput::Video(frame) => frame.presentation_time,
                DecodeOutput::Audio(chunk) => chunk.presentation_time,
            };
            assert!(presentation_time >= target);
            output_count += 1;
            true
        })
        .expect("seek decode must succeed");

        assert!(output_count > 0);
    }

    #[test]
    fn parallel_workers_decode_both_streams() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("tests")
            .join("generated")
            .join("m1")
            .join("h264-aac.mp4");
        assert!(path.is_file(), "run scripts/generate-m1-fixtures.ps1");
        let mut video_frames = 0;
        let mut audio_frames = 0;
        let mut audio_finished = 0;

        let summary = super::decode_file_parallel(&path, MediaTime::ZERO, None, None, |output| {
            match output {
                ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(_)) => video_frames += 1,
                ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(chunk)) => {
                    audio_frames += chunk.frames as u64;
                }
                ParallelSoftwareDecodeOutput::AudioSkipped(..) => {
                    panic!("strict decode must not skip data")
                }
                ParallelSoftwareDecodeOutput::AudioFinished => audio_finished += 1,
                ParallelSoftwareDecodeOutput::VideoFinished => {}
            }
            true
        })
        .expect("parallel decode must succeed");

        assert_eq!(summary.video_frames, video_frames);
        assert_eq!(summary.audio_frames, audio_frames);
        assert_eq!(video_frames, 60);
        assert_eq!(audio_frames, 96_000);
        assert_eq!(audio_finished, 1);
    }
}
