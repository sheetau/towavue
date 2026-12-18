use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use ffmpeg_next as ffmpeg;
use thiserror::Error;
use towavue_core::localization::Text;
use towavue_core::{EditOperation, EditState, MediaKind};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[path = "export_video_encoding.rs"]
mod video_encoding;
pub use video_encoding::VideoExportQuality;

#[path = "export_formats.rs"]
pub(crate) mod formats;
pub use formats::ExportDialogRequest;

#[path = "export_rotation.rs"]
mod rotation;

#[path = "export_gif.rs"]
mod gif_animation;

#[path = "export_audio_options.rs"]
mod audio_options;
#[path = "export_audio_tracks.rs"]
mod audio_tracks;
#[path = "export_loudness.rs"]
mod loudness;
#[path = "export_subtitles.rs"]
mod subtitles;
pub use audio_options::{AudioChannels, AudioExportOptions, AudioNormalization, LoudnessTarget};

#[path = "export_frame.rs"]
pub(crate) mod frame;
pub use frame::{VideoFrameSnapshot, export_video_frame};

#[path = "export_avif.rs"]
mod avif;
#[path = "export_jpeg_metadata.rs"]
mod jpeg_metadata;
#[path = "export_metadata.rs"]
mod metadata;
#[path = "export_png_metadata.rs"]
mod png_metadata;
#[path = "export_webp_metadata.rs"]
mod webp_metadata;
#[path = "export_xmp.rs"]
mod xmp;
pub use metadata::{
    ImageMetadataFormat, MetadataExportOptions, MetadataField, MetadataSourceScope,
    MetadataSourceValue, read_export_metadata, read_export_metadata_for_track,
};

#[cfg(test)]
#[path = "export_audio_tests.rs"]
mod audio_tests;

#[cfg(test)]
#[path = "export_localization_tests.rs"]
mod localization_tests;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ExportOutput {
    #[default]
    Media,
    /// A derivative with time/audio edits only; the request still describes the source media.
    AudioOnly,
    /// A derivative produced by start_video_frame with a verified frame snapshot.
    VideoFrame,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ExportOptions {
    pub video_quality: VideoExportQuality,
    pub output: ExportOutput,
    pub audio: AudioExportOptions,
    pub audio_tracks: towavue_core::AudioTrackRetention,
    pub metadata: MetadataExportOptions,
}

#[derive(Clone, Debug)]
pub struct ExportRequest {
    pub source: PathBuf,
    pub target: PathBuf,
    pub kind: MediaKind,
    pub operations: Vec<EditOperation>,
    pub hardware_encode: bool,
    /// Source-scoped timed video; None selects the source default.
    pub video_track: Option<towavue_core::VideoTrackId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExportOutcome {
    pub used_hardware_encoder: bool,
}

#[derive(Debug)]
pub enum ExportEvent {
    AnalyzingAudio(Duration),
    Progress(Duration),
    Finished(Result<ExportOutcome, ExportError>),
}

/// Owns one export worker; dropping it cancels and reaps its FFmpeg process.
pub struct ExportJob {
    cancelled: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ExportJob {
    /// Export a derivative PNG without changing the source or its edit history.
    pub fn start_video_frame(
        frame: VideoFrameSnapshot,
        target: PathBuf,
        operations: Vec<EditOperation>,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        let input = crate::MediaInput::new(frame.source_path().to_owned());
        Self::start_video_frame_input(frame, input, target, operations, notify)
    }

    pub fn start_video_frame_input(
        frame: VideoFrameSnapshot,
        input: crate::MediaInput,
        target: PathBuf,
        operations: Vec<EditOperation>,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        Self::start_frame_worker(target, notify, move |target, cancelled| {
            if frame.source_path() != input.path() {
                Err(ExportError::Message(Text::ExportFrameInputChanged))
            } else if same_path(input.logical_path(), target) {
                Err(ExportError::SameAsSource)
            } else {
                frame::export_cancellable(&frame, target, &operations, cancelled)
            }
        })
    }

    /// Encode the displayed icon pixels without reopening the source to decode it.
    pub fn start_icon_frame(
        image: Arc<crate::DecodedImage>,
        index: usize,
        input: crate::MediaInput,
        target: PathBuf,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        Self::start_frame_worker(target, notify, move |target, cancelled| {
            if same_path(input.logical_path(), target) {
                return Err(ExportError::SameAsSource);
            }
            frame::export_icon(&image, index, input.path(), target, cancelled)
        })
    }

    fn start_frame_worker(
        target: PathBuf,
        notify: impl Fn(ExportEvent) + Send + 'static,
        export: impl FnOnce(&Path, &AtomicBool) -> Result<ExportOutcome, ExportError> + Send + 'static,
    ) -> Result<Self, ExportError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let thread = thread::Builder::new()
            .name("towavue-frame-export".into())
            .spawn(move || {
                let result = export(&target, &worker_cancelled);
                if result.is_ok() {
                    crate::shell::notify_published_file(&target);
                }
                notify(ExportEvent::Finished(result));
            })
            .map_err(ExportError::Start)?;
        Ok(Self {
            cancelled,
            thread: Some(thread),
        })
    }

    pub fn start(
        request: ExportRequest,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        Self::start_with_output(request, ExportOutput::Media, notify)
    }

    pub fn start_with_output(
        request: ExportRequest,
        output: ExportOutput,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        Self::start_with_options(
            request,
            ExportOptions {
                output,
                ..Default::default()
            },
            notify,
        )
    }

    pub fn start_with_options(
        request: ExportRequest,
        options: ExportOptions,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        let input = crate::MediaInput::new(request.source.clone());
        Self::start_with_input(request, options, input, notify)
    }

    /// The request keeps its logical source for UI ownership; only this worker
    /// substitutes the retained input. Derivative exports still cannot save over
    /// either source path; source publication uses the separate save transaction.
    pub fn start_with_input(
        mut request: ExportRequest,
        options: ExportOptions,
        input: crate::MediaInput,
        notify: impl Fn(ExportEvent) + Send + Sync + 'static,
    ) -> Result<Self, ExportError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let thread = thread::Builder::new()
            .name("towavue-export".into())
            .spawn(move || {
                if request.source != input.logical_path() {
                    notify(ExportEvent::Finished(Err(ExportError::Message(
                        Text::ExportInputChanged,
                    ))));
                    return;
                }
                if input.path() != input.logical_path()
                    && same_path(input.logical_path(), &request.target)
                {
                    notify(ExportEvent::Finished(Err(ExportError::SameAsSource)));
                    return;
                }
                request.source = input.path().to_owned();
                let result = export_options_cancellable(
                    &request,
                    options,
                    &worker_cancelled,
                    &|time| {
                        notify(ExportEvent::Progress(time));
                    },
                    &|time| {
                        notify(ExportEvent::AnalyzingAudio(time));
                    },
                );
                if result.is_ok() {
                    crate::shell::notify_published_file(&request.target);
                }
                notify(ExportEvent::Finished(result));
            })
            .map_err(ExportError::Start)?;
        Ok(Self {
            cancelled,
            thread: Some(thread),
        })
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("export target must differ from the source path")]
    SameAsSource,
    #[error("trim times must be non-negative and start must be earlier than end")]
    InvalidTrim,
    #[error("timeline edits require a known duration and valid nonempty source intervals")]
    InvalidTimeline,
    #[error("could not start FFmpeg export: {0}")]
    Start(#[source] std::io::Error),
    #[error("FFmpeg export failed: {0}")]
    Failed(String),
    #[error("FFmpeg export failed: {0}")]
    Structured(#[from] crate::ExportFailure),
    #[error("FFmpeg export failed: {}", .0.in_language(towavue_core::localization::Language::English))]
    Message(towavue_core::localization::Text),
    #[error("FFmpeg export failed: {context}: {error}", context = .0.in_language(towavue_core::localization::Language::English), error = .1)]
    ImageEdit(
        towavue_core::localization::Text,
        #[source] crate::ImageEditError,
    ),
    #[error("export cancelled; existing files were not changed")]
    Cancelled,
    #[error("could not prepare or publish export: {0}")]
    Output(#[source] std::io::Error),
}

pub fn export_media(request: &ExportRequest) -> Result<ExportOutcome, ExportError> {
    export_cancellable(request, &AtomicBool::new(false), &|_| {})
}

pub fn export_media_with_output(
    request: &ExportRequest,
    output: ExportOutput,
) -> Result<ExportOutcome, ExportError> {
    export_output_cancellable(request, output, &AtomicBool::new(false), &|_| {})
}

pub fn export_media_with_options(
    request: &ExportRequest,
    options: ExportOptions,
) -> Result<ExportOutcome, ExportError> {
    export_options_cancellable(request, options, &AtomicBool::new(false), &|_| {}, &|_| {})
}

fn export_output_cancellable(
    request: &ExportRequest,
    output: ExportOutput,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
) -> Result<ExportOutcome, ExportError> {
    export_options_cancellable(
        request,
        ExportOptions {
            output,
            ..Default::default()
        },
        cancelled,
        progress,
        &|_| {},
    )
}

pub(crate) fn export_options_cancellable(
    request: &ExportRequest,
    options: ExportOptions,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
    analyzing: &(impl Fn(Duration) + Sync),
) -> Result<ExportOutcome, ExportError> {
    if options.output == ExportOutput::VideoFrame {
        return Err(ExportError::Message(Text::ExportFrameSnapshotRequired));
    }
    if options.output == ExportOutput::Media {
        return export_configured(request, &options, cancelled, progress, analyzing);
    }
    check_cancelled(cancelled)?;
    if same_path(&request.source, &request.target) {
        return Err(ExportError::SameAsSource);
    }
    if request.kind == MediaKind::Image {
        return Err(ExportError::Message(Text::ExportAudioMediaRequired));
    }
    let extension = request
        .target
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !matches!(
        extension.as_str(),
        "wav" | "flac" | "mp3" | "m4a" | "aac" | "ogg" | "opus"
    ) {
        return Err(ExportError::Message(Text::ExportAudioFormatRequired));
    }
    let mut audio = request.clone();
    audio.kind = MediaKind::Audio;
    audio.hardware_encode = false;
    // Project only the worker's request; the caller retains the full video history.
    audio.operations.retain(|operation| match operation {
        EditOperation::SetAudioTrackOutput(..)
        | EditOperation::SetTrimStart(_)
        | EditOperation::SetTrimEnd(_)
        | EditOperation::SetVolume(_)
        | EditOperation::SetRate(_)
        | EditOperation::Timeline(_) => true,
        EditOperation::Crop(_)
        | EditOperation::RotateClockwise
        | EditOperation::RotateCounterclockwise
        | EditOperation::FlipHorizontal
        | EditOperation::FlipVertical
        | EditOperation::Resize(_)
        | EditOperation::AdjustColor(_)
        | EditOperation::RotateImage(_)
        | EditOperation::RotateVideo(_)
        | EditOperation::ResizeVideo(_) => false,
    });
    export_audio_cancellable(
        &audio,
        options.audio,
        VideoExportQuality::High,
        &options.metadata,
        cancelled,
        progress,
        analyzing,
    )
}

fn export_cancellable(
    request: &ExportRequest,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
) -> Result<ExportOutcome, ExportError> {
    export_audio_cancellable(
        request,
        AudioExportOptions::default(),
        VideoExportQuality::High,
        &MetadataExportOptions::default(),
        cancelled,
        progress,
        &|_| {},
    )
}

fn export_audio_cancellable(
    request: &ExportRequest,
    options: AudioExportOptions,
    video_quality: VideoExportQuality,
    metadata: &MetadataExportOptions,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
    analyzing: &(impl Fn(Duration) + Sync),
) -> Result<ExportOutcome, ExportError> {
    export_configured(
        request,
        &ExportOptions {
            audio: options,
            video_quality,
            metadata: metadata.clone(),
            ..Default::default()
        },
        cancelled,
        progress,
        analyzing,
    )
}

fn export_configured(
    request: &ExportRequest,
    configuration: &ExportOptions,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
    analyzing: &(impl Fn(Duration) + Sync),
) -> Result<ExportOutcome, ExportError> {
    if request
        .operations
        .iter()
        .any(|op| matches!(op, EditOperation::AdjustColor(_)))
        && !crate::image::supports_color_edit(&request.source)
    {
        return Err(ExportError::Message(Text::ColorSourceRequired));
    }
    let options = configuration.audio;
    let video_quality = configuration.video_quality;
    let metadata = &configuration.metadata;
    if same_path(&request.source, &request.target) {
        return Err(ExportError::SameAsSource);
    }
    if request.kind != MediaKind::Image
        && request.operations.iter().any(|operation| {
            matches!(
                operation,
                EditOperation::AdjustColor(_)
                    | EditOperation::RotateImage(_)
                    | EditOperation::Resize(_)
            )
        })
    {
        return Err(ExportError::Message(Text::ExportImageMediaRequired));
    }
    let state = EditState::from_operations(&request.operations);
    if request.kind != MediaKind::Video
        && request.operations.iter().any(|operation| {
            matches!(
                operation,
                EditOperation::RotateVideo(_) | EditOperation::ResizeVideo(_)
            )
        })
    {
        return Err(ExportError::Message(Text::ExportVideoMediaRequired));
    }
    if !state.trim_is_valid(None) {
        return Err(ExportError::InvalidTrim);
    }
    check_cancelled(cancelled)?;
    let xmp_source = request.kind == MediaKind::Image
        && (jpeg_metadata::jpeg_path(&request.source) || webp_metadata::webp_path(&request.source));
    let jpeg_target = jpeg_metadata::jpeg_path(&request.target);
    let webp_target = webp_metadata::webp_path(&request.target);
    if xmp_source && !metadata.is_empty() && !jpeg_target && !webp_target {
        return Err(ExportError::Message(Text::ExportXmpFormatRequired));
    }
    let image_metadata = request.kind == MediaKind::Image
        && (!metadata.is_empty()
            || (xmp_source && (jpeg_target || webp_target))
            || ImageMetadataFormat::from_path(&request.source).is_some_and(|format| {
                ImageMetadataFormat::from_path(&request.target) == Some(format)
            }));
    let png_source = request.kind == MediaKind::Image && png_metadata::png_path(&request.source);
    let gif_source = request.kind == MediaKind::Image && gif_animation::gif_path(&request.source);
    let webp_source = request.kind == MediaKind::Image && webp_metadata::webp_path(&request.source);
    let avif_source = request.kind == MediaKind::Image && avif::avif_path(&request.source);
    let avif_target = request.kind == MediaKind::Image && avif::avif_path(&request.target);
    if avif_source && !metadata.is_empty() {
        return Err(ExportError::Message(Text::ExportAvifMetadataUnsupported));
    }
    if gif_source && !metadata.is_empty() {
        return Err(ExportError::Message(Text::ExportGifMetadataUnsupported));
    }
    let source_stamp = (request.kind == MediaKind::Video
        || options.normalization.is_enabled()
        || (request.kind != MediaKind::Image && state.rate != 1.0)
        || image_metadata
        || png_source
        || gif_source
        || webp_source
        || avif_source
        || avif_target)
        .then(|| audio_options::SourceStamp::read(&request.source))
        .transpose()?;
    let avif_animation = avif_source
        .then(|| avif::Animation::read(&request.source, cancelled))
        .transpose()?
        .flatten();
    if avif_animation.is_some()
        && !avif::avif_path(&request.target)
        && !png_metadata::png_path(&request.target)
        && !webp_metadata::webp_path(&request.target)
        && !gif_animation::gif_path(&request.target)
    {
        return Err(ExportError::Message(Text::ExportAnimatedAvifFormatRequired));
    }
    let gif_animation = gif_source
        .then(|| gif_animation::Animation::read(&request.source, cancelled))
        .transpose()?;
    let gif_avif_delays = if avif_target {
        gif_animation
            .as_ref()
            .map(gif_animation::Animation::avif_delays)
            .transpose()?
            .flatten()
    } else {
        None
    };
    let gif_to_png = gif_animation
        .as_ref()
        .is_some_and(gif_animation::Animation::is_animated)
        && png_metadata::png_path(&request.target);
    let gif_to_webp = gif_animation
        .as_ref()
        .is_some_and(gif_animation::Animation::is_animated)
        && webp_metadata::webp_path(&request.target);
    if gif_to_webp {
        gif_animation.as_ref().expect("animated GIF").webp_plays()?;
    }
    if gif_animation
        .as_ref()
        .is_some_and(gif_animation::Animation::is_animated)
        && !gif_animation::gif_path(&request.target)
        && !gif_to_png
        && !gif_to_webp
        && gif_avif_delays.is_none()
    {
        return Err(ExportError::Message(Text::ExportAnimatedGifFormatRequired));
    }
    let gif_animation = gif_animation.filter(|_| {
        gif_animation::gif_path(&request.target)
            || gif_to_png
            || gif_to_webp
            || gif_avif_delays.is_some()
    });
    let jpeg_metadata = (image_metadata && xmp_source && jpeg_target)
        .then(|| jpeg_metadata::JpegMetadata::prepare(request, metadata, cancelled))
        .transpose()?;
    let webp_metadata = (image_metadata && xmp_source && webp_target)
        .then(|| webp_metadata::WebpMetadata::prepare(request, metadata, cancelled))
        .transpose()?;
    let png_to_webp =
        png_source && webp_metadata::webp_path(&request.target) && metadata.is_empty();
    let png_to_gif = png_source && gif_animation::gif_path(&request.target) && metadata.is_empty();
    let png_to_avif = png_source && avif_target && metadata.is_empty();
    let png_metadata = if png_to_webp || png_to_gif || png_to_avif {
        png_metadata::PngMetadata::prepare_conversion(&request.source, &request.target, cancelled)?
    } else {
        (image_metadata && jpeg_metadata.is_none() && webp_metadata.is_none())
            .then(|| png_metadata::PngMetadata::prepare(request, metadata, cancelled))
            .transpose()?
    };
    let webp_snapshots = (webp_source
        && (png_metadata::png_path(&request.target)
            || gif_animation::gif_path(&request.target)
            || avif_target)
        && metadata.is_empty())
    .then(|| {
        webp_metadata::SnapshotConversion::prepare(&request.source, &request.target, cancelled)
    })
    .transpose()?
    .flatten();
    let retained = audio_tracks::retained(request, &configuration.audio_tracks)?;
    let mut streams = ExportStreams::probe_with_audio(request, retained.is_none())?;
    streams.audio_set = retained;
    if let Some(tracks) = &streams.audio_set {
        streams.audio = tracks.first().map(|track| track.stream);
        streams.audio_channels = tracks.first().map(|track| track.channels);
    }
    streams.video_encoding = video_encoding::HighDepth::probe(request)?;
    streams.video_quality = video_quality;
    streams.gif_animation = gif_animation.is_some();
    streams.png_animation = png_metadata
        .as_ref()
        .is_some_and(png_metadata::PngMetadata::is_animated);
    if png_source && !image_metadata && !png_to_webp && !png_to_gif && !png_to_avif {
        png_metadata::require_static(&request.source, cancelled)?;
    }
    if webp_source && !image_metadata && webp_snapshots.is_none() {
        webp_metadata::require_static(&request.source, cancelled)?;
    }
    if !image_metadata {
        streams.metadata = metadata.clone();
    }
    if request.kind == MediaKind::Audio && streams.audio.is_none() {
        return Err(ExportError::Message(Text::ExportSourceHasNoAudio));
    }
    rotation::validate(request)?;
    if request
        .operations
        .iter()
        .any(|operation| matches!(operation, EditOperation::Timeline(_)))
    {
        if request.kind == MediaKind::Image {
            return Err(ExportError::InvalidTimeline);
        }
        streams.timeline = Some(
            towavue_core::EditTimeline::from_operations(
                streams.duration.ok_or(ExportError::InvalidTimeline)?,
                &request.operations,
            )
            .ok_or(ExportError::InvalidTimeline)?,
        );
        if streams
            .timeline
            .as_ref()
            .is_some_and(|timeline| timeline.spans().is_empty())
        {
            return Err(ExportError::InvalidTimeline);
        }
    }
    if streams.audio_set.is_none() {
        streams.audio_post_filters = options.filters(streams.audio_channels)?;
    }
    let trimmed_kind = (request.kind == MediaKind::Audio
        || state.trim_start.is_some()
        || state.trim_end.is_some()
        || streams.timeline.is_some())
    .then_some(request.kind);
    let staging = StagedExport::new(&request.target)?;
    if avif_source && avif_target && request.operations.is_empty() {
        avif::copy_unedited(&request.source, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("AVIF source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(animation) = &gif_animation
        && gif_animation::gif_path(&request.target)
        && request.operations.is_empty()
    {
        animation.copy_unedited(&request.source, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("GIF source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(metadata) = &jpeg_metadata
        && jpeg_metadata::jpeg_path(&request.source)
        && request.operations.is_empty()
    {
        // Marker validation cannot detect broken compressed samples. Decode to a null sink
        // before splicing the source, without re-encoding pixels or baking in orientation.
        let executable = crate::media_tools::tool_path("ffmpeg.exe").map_err(ExportError::Start)?;
        let mut arguments: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "error",
            "-xerror",
            "-abort_on",
            "empty_output",
            "-nostdin",
            "-nostats",
            "-progress",
            "pipe:1",
            "-noautorotate",
            "-err_detect",
            "explode",
            "-i",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        arguments.push(request.source.display().to_string());
        arguments.extend(
            ["-map", "0:v:0", "-an", "-frames:v", "1", "-f", "null", "-"].map(String::from),
        );
        let output = run_ffmpeg(&executable, arguments, cancelled, progress)?;
        let stamp = source_stamp.as_ref().expect("JPEG source stamp");
        stamp.verify(&request.source)?;
        if !output.status.success() {
            return Err(crate::ExportFailure::jpeg_validation(
                output.status,
                String::from_utf8_lossy(&output.stderr).trim(),
            )
            .into());
        }
        metadata.apply_from(&request.source, &staging, cancelled)?;
        stamp.verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(metadata) = &png_metadata
        && png_source
        && png_metadata::png_path(&request.target)
        && request.operations.is_empty()
    {
        let validation = crate::image::apng::validate_png(
            &request.source,
            &|| !cancelled.load(Ordering::Relaxed),
            progress,
        );
        check_cancelled(cancelled)?;
        let stamp = source_stamp.as_ref().expect("PNG source stamp");
        stamp.verify(&request.source)?;
        validation.map_err(|error| {
            crate::ExportFailure::image(Text::ExportPngValidationContext, error)
        })?;
        metadata.apply_from(&request.source, &staging, cancelled)?;
        stamp.verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(metadata) = &webp_metadata
        && webp_source
        && request.operations.is_empty()
    {
        metadata.export_unedited(&request.source, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("WebP source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(conversion) = webp_snapshots {
        conversion.export(request, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("WebP source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(animation) = avif_animation {
        animation.export(request, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("AVIF source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if let Some(webp_metadata) = &webp_metadata
        && webp_metadata.is_animated()
    {
        webp_metadata.export_animation(request, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("WebP source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    if avif_source || (avif_target && gif_avif_delays.is_none() && !streams.png_animation) {
        avif::export_still(request, &staging, cancelled, progress)?;
        source_stamp
            .as_ref()
            .expect("AVIF source stamp")
            .verify(&request.source)?;
        staging.publish(&request.target, cancelled, trimmed_kind)?;
        return Ok(ExportOutcome {
            used_hardware_encoder: false,
        });
    }
    let mut staged_request = ExportRequest {
        target: staging.output.clone(),
        ..request.clone()
    };
    if let Some(png_metadata) = &png_metadata
        && png_metadata.is_animated()
    {
        staged_request.source = PathBuf::from("pipe:0");
        streams.png_image_sequence = true;
    }
    let executable = crate::media_tools::tool_path("ffmpeg.exe").map_err(ExportError::Start)?;
    let mut track_processing = audio_tracks::Processing::prepare(
        &staged_request,
        &mut streams,
        options,
        &staging,
        &executable,
        cancelled,
        analyzing,
    )?;
    if streams.audio_set.is_some()
        && let Some(stamp) = &source_stamp
    {
        stamp.verify(&request.source)?;
    }
    if streams.audio_set.is_none()
        && streams.timeline.is_none()
        && streams.audio.is_some()
        && state.rate != 1.0
    {
        if !(0.25..=4.0).contains(&state.rate) {
            return Err(ExportError::Message(Text::ExportInvalidAudioRate));
        }
        // Container duration can include longer video or another audio stream.
        // Bound EOF context by the selected, trimmed samples before tempo instead.
        let samples = audio_options::count_samples(
            &staged_request,
            &streams,
            &staging,
            &executable,
            cancelled,
            analyzing,
        )?;
        source_stamp
            .as_ref()
            .expect("rate export stamp")
            .verify(&request.source)?;
        // Every f32 rate in this range is an exact multiple of 2^-25.
        const SCALE: u128 = 1 << 25;
        let rate_units = (f64::from(state.rate) * SCALE as f64) as u128;
        streams.audio_output_samples = Some(
            u64::try_from((u128::from(samples) * SCALE).div_ceil(rate_units))
                .map_err(|_| ExportError::Message(Text::ExportAudioSampleCountTooLarge))?,
        );
    }
    if streams.audio_set.is_none() && options.normalization == AudioNormalization::Peak {
        let gain = audio_options::analyze(
            &staged_request,
            &streams,
            &staging,
            &executable,
            cancelled,
            analyzing,
        )?;
        if let Some(stamp) = &source_stamp {
            stamp.verify(&request.source)?;
        }
        streams
            .audio_post_filters
            .push(format!("volume={gain:.17e}:precision=double"));
    }
    let mut loudness = if let AudioNormalization::Loudness(target) = options.normalization
        && streams.audio_set.is_none()
    {
        let plan = loudness::Plan::analyze(
            target,
            &staged_request,
            &streams,
            &staging,
            &executable,
            cancelled,
            analyzing,
        )?;
        source_stamp
            .as_ref()
            .expect("normalization source stamp")
            .verify(&request.source)?;
        Some(plan)
    } else {
        None
    };
    // Sidecars are owned after staging so they are removed before its directory.
    // Keep preparation out of audio analysis and leave video input indices intact.
    let subtitle_files = subtitles::Prepared::prepare(request, &streams, &staging, cancelled)?;
    streams.subtitles = subtitle_files.tracks.clone();
    let base_audio_filters = streams.audio_post_filters.clone();
    let png_input = |writer: &mut dyn Write, stopped: &AtomicBool| {
        let result = crate::image::apng::write_frames(&request.source, writer, &|| {
            !cancelled.load(Ordering::Relaxed) && !stopped.load(Ordering::Relaxed)
        });
        check_cancelled(cancelled)?;
        result.map_err(|error| {
            crate::ExportFailure::prepared_image(
                towavue_core::localization::Text::ExportPngMetadataContext,
                error,
            )
            .into()
        })
    };
    let mut attempt = 0;
    let used_hardware_encoder = loop {
        track_processing.apply(&mut streams)?;
        streams.audio_post_filters = base_audio_filters.clone();
        if let Some(plan) = &loudness {
            streams.audio_post_filters.extend(plan.filters()?);
        }
        check_cancelled(cancelled)?;
        progress(Duration::ZERO);
        let mut hardware_succeeded = false;
        if request.hardware_encode
            && streams.video_encoding.is_none()
            && hardware_encode_supported_target(request)
        {
            hardware_succeeded = run_ffmpeg(
                &executable,
                staging.arguments(&staged_request, true, &streams)?,
                cancelled,
                progress,
            )?
            .status
            .success();
        }
        if !hardware_succeeded {
            let output = run_ffmpeg_with_input(
                &executable,
                staging.arguments(&staged_request, false, &streams)?,
                cancelled,
                progress,
                streams.png_image_sequence.then_some(&png_input),
            )?;
            if !output.status.success() {
                let message = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                return Err(if message.is_empty() {
                    crate::ExportFailure::process_exit(output.status).into()
                } else {
                    ExportError::Failed(message)
                });
            }
        }
        if let Some(stamp) = &source_stamp {
            stamp.verify(&request.source)?;
        }
        if let Some(plan) = &mut loudness
            && !plan.verify_candidate(&staging, &executable, cancelled, analyzing, attempt)?
        {
            attempt += 1;
            continue;
        }
        if !track_processing.verify(&staging, &executable, cancelled, analyzing, attempt)? {
            attempt += 1;
            continue;
        }
        break hardware_succeeded;
    };
    if let Some(gif_animation) = gif_animation {
        if let Some(delays) = gif_avif_delays {
            avif::apply_png_frames(
                &staging,
                &delays,
                1000,
                gif_animation.plays(),
                cancelled,
                progress,
            )?;
        } else if gif_to_png {
            gif_animation.apply_png(&staging, cancelled)?;
        } else if gif_to_webp {
            gif_animation.apply_webp(&staging, cancelled, progress)?;
        } else {
            gif_animation.apply(&staging, cancelled)?;
        }
    } else if let Some(png_metadata) = png_metadata {
        if png_to_webp {
            png_metadata.apply_webp(&staging, cancelled, progress)?;
        } else if png_to_gif {
            png_metadata.apply_gif(&staging, cancelled)?;
        } else if png_to_avif {
            png_metadata.apply_avif(&staging, cancelled, progress)?;
        } else {
            png_metadata.apply(&staging, cancelled)?;
        }
    } else if let Some(jpeg_metadata) = jpeg_metadata {
        jpeg_metadata.apply(&staging, cancelled)?;
    } else if let Some(webp_metadata) = webp_metadata {
        webp_metadata.apply(&staging, cancelled)?;
    } else {
        metadata.verify(&staging.output)?;
    }
    if let Some(stamp) = &source_stamp {
        stamp.verify(&request.source)?;
    }
    check_cancelled(cancelled)?;
    if let Some(encoding) = &streams.video_encoding {
        encoding.verify(&staging.output)?;
    }
    staging.publish(&request.target, cancelled, trimmed_kind)?;
    Ok(ExportOutcome {
        used_hardware_encoder,
    })
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), ExportError> {
    if cancelled.load(Ordering::Relaxed) {
        Err(ExportError::Cancelled)
    } else {
        Ok(())
    }
}

struct StagedExport {
    directory: PathBuf,
    output: PathBuf,
}

impl StagedExport {
    fn arguments(
        &self,
        request: &ExportRequest,
        hardware: bool,
        streams: &ExportStreams,
    ) -> Result<Vec<String>, ExportError> {
        let mut arguments = ffmpeg_arguments(request, hardware, streams);
        if let Some(index) = arguments
            .iter()
            .position(|argument| argument == "-filter_complex")
        {
            // A selection history can exceed Windows' command-line limit; keep the graph in staging.
            let path = self.directory.join("timeline-filter.txt");
            fs::write(&path, &arguments[index + 1]).map_err(ExportError::Output)?;
            arguments[index] = "-/filter_complex".into();
            arguments[index + 1] = path.display().to_string();
        }
        Ok(arguments)
    }

    fn new(target: &Path) -> Result<Self, ExportError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let target = std::path::absolute(target).map_err(ExportError::Output)?;
        let parent = target
            .parent()
            .ok_or(ExportError::Message(Text::ExportTargetNoParent))?;
        loop {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let directory = parent.join(format!(".towavue-export-{}-{id}", std::process::id()));
            match fs::create_dir(&directory) {
                Ok(()) => {
                    // A fixed basename prevents image-sequence expansion in user filenames.
                    let mut output = directory.join("output");
                    if let Some(extension) = target.extension() {
                        output.set_extension(extension);
                    }
                    return Ok(Self { directory, output });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(ExportError::Output(error)),
            }
        }
    }

    fn publish(
        &self,
        target: &Path,
        cancelled: &AtomicBool,
        trimmed_kind: Option<MediaKind>,
    ) -> Result<(), ExportError> {
        check_cancelled(cancelled)?;
        if let Some(kind) = trimmed_kind {
            let mut input = ffmpeg::format::input(&self.output).map_err(|error| {
                crate::ExportFailure::diagnostic(Text::ExportTrimProbeContext, error)
            })?;
            let expected = if kind == MediaKind::Audio {
                ffmpeg::media::Type::Audio
            } else {
                ffmpeg::media::Type::Video
            };
            let mut found = false;
            for (stream, packet) in input.packets() {
                check_cancelled(cancelled)?;
                if stream.parameters().medium() == expected && packet.size() > 0 {
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(crate::ExportFailure::empty_trim(kind != MediaKind::Audio).into());
            }
        }
        let output = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.output)
            .map_err(ExportError::Output)?;
        if output.metadata().map_err(ExportError::Output)?.len() == 0 {
            return Err(ExportError::Message(Text::ExportEmptyOutput));
        }
        output.sync_all().map_err(ExportError::Output)?;
        drop(output);
        check_cancelled(cancelled)?;
        // Both paths are on the same filesystem; replacement happens only after encoding succeeds.
        fs::rename(&self.output, target).map_err(ExportError::Output)
    }
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.output);
        let _ = fs::remove_file(self.directory.join("timeline-filter.txt"));
        let _ = fs::remove_file(self.directory.join("metadata.png"));
        let _ = fs::remove_file(self.directory.join("animation.png"));
        let _ = fs::remove_file(self.directory.join("animation.gif"));
        let _ = fs::remove_file(self.directory.join("animation.webp"));
        let _ = fs::remove_file(self.directory.join("animation-source.png"));
        let _ = fs::remove_file(self.directory.join("avif-source.png"));
        let _ = fs::remove_file(self.directory.join("metadata.jpg"));
        let _ = fs::remove_file(self.directory.join("metadata.webp"));
        let _ = fs::remove_dir(&self.directory);
    }
}

fn hardware_encode_supported_target(request: &ExportRequest) -> bool {
    request.kind == MediaKind::Video
        && request
            .target
            .extension()
            .and_then(|value| value.to_str())
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("webm"))
}

fn run_ffmpeg(
    executable: &Path,
    arguments: Vec<String>,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
) -> Result<std::process::Output, ExportError> {
    run_ffmpeg_with_input(executable, arguments, cancelled, progress, None)
}

type ExportInput<'a> = dyn Fn(&mut dyn Write, &AtomicBool) -> Result<(), ExportError> + Sync + 'a;

fn run_ffmpeg_with_input(
    executable: &Path,
    arguments: Vec<String>,
    cancelled: &AtomicBool,
    progress: &(impl Fn(Duration) + Sync),
    input: Option<&ExportInput<'_>>,
) -> Result<std::process::Output, ExportError> {
    check_cancelled(cancelled)?;
    progress(Duration::ZERO);
    let mut child = <Command as std::os::windows::process::CommandExt>::creation_flags(
        Command::new(executable).args(arguments),
        CREATE_NO_WINDOW,
    )
    .stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .map_err(ExportError::Start)?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();
    let input_stopped = AtomicBool::new(false);
    thread::scope(|scope| {
        let producer = input.map(|input| {
            scope.spawn(|| {
                let mut writer =
                    std::io::BufWriter::with_capacity(65536, stdin.expect("piped stdin"));
                input(&mut writer, &input_stopped)?;
                writer.flush().map_err(ExportError::Output)
            })
        });
        scope.spawn(|| {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(time) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|value| value.parse::<u64>().ok())
                {
                    progress(Duration::from_micros(time));
                }
            }
        });
        let diagnostics = scope.spawn(|| {
            let mut stderr = stderr;
            let mut tail = Vec::new();
            let mut buffer = [0; 4096];
            while let Ok(count) = stderr.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                tail.extend_from_slice(&buffer[..count]);
                if tail.len() > 16_384 {
                    tail.drain(..tail.len() - 16_384);
                }
            }
            tail
        });
        let status = loop {
            if let Err(error) = check_cancelled(cancelled) {
                input_stopped.store(true, Ordering::Relaxed);
                // Killing the child closes its pipe reader, releasing a blocked input
                // writer before scope exit joins every worker. Do not join first.
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(error) => {
                    input_stopped.store(true, Ordering::Relaxed);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ExportError::Start(error));
                }
            }
        };
        if !status.success() {
            input_stopped.store(true, Ordering::Relaxed);
        }
        let input_error = if let Some(producer) = producer {
            let result = producer
                .join()
                .map_err(|_| ExportError::Message(Text::ExportPngWorkerPanicked))?;
            check_cancelled(cancelled)?;
            result.err()
        } else {
            None
        };
        let mut stderr = diagnostics.join().expect("diagnostic reader completed");
        if let Some(error) = input_error {
            if status.success() {
                return Err(error);
            }
            stderr.extend_from_slice(format!("\n{error}").as_bytes());
            if stderr.len() > 16_384 {
                stderr.drain(..stderr.len() - 16_384);
            }
        }
        Ok(std::process::Output {
            status,
            stdout: Vec::new(),
            stderr,
        })
    })
}

#[derive(Clone, Default)]
struct ExportStreams {
    gif_animation: bool,
    png_animation: bool,
    png_image_sequence: bool,
    video: Option<(usize, ffmpeg::Rational)>,
    video_encoding: Option<video_encoding::HighDepth>,
    output: video_encoding::VideoOutput,
    video_quality: VideoExportQuality,
    audio: Option<(usize, ffmpeg::Rational)>,
    audio_channels: Option<u16>,
    audio_output_samples: Option<u64>,
    audio_post_filters: Vec<String>,
    audio_set: Option<Vec<audio_tracks::Track>>,
    audio_alignment: Option<String>,
    metadata: MetadataExportOptions,
    duration: Option<towavue_core::MediaTime>,
    timeline: Option<towavue_core::EditTimeline>,
    subtitles: Option<subtitles::Tracks>,
    subtitle_sources: Vec<subtitles::Source>,
}

impl ExportStreams {
    fn codec_arguments(&self, request: &ExportRequest, hardware: bool) -> Vec<String> {
        let mut arguments = self.video_encoding.as_ref().map_or_else(
            || codec_arguments_for_output(request, hardware, self.video_quality, self.output),
            |encoding| encoding.arguments(&request.target, self.video_quality),
        );
        if request.kind == MediaKind::Video {
            // Bound random-access preroll by output time, including rate/trim
            // edits and variable frame rates.
            arguments.extend(["-force_key_frames".into(), "expr:gte(t,n_forced*2)".into()]);
        }
        arguments
    }

    fn finish_video_filters(&self, chain: &mut Vec<String>, codecs: &[String], hardware: bool) {
        if !hardware
            && codecs.iter().any(|codec| codec == "h264_mf")
            && let Some((pad, _)) = video_encoding::small_h264_canvas(self.output.size)
        {
            chain.push(pad);
        }
        // AV1 needs positive strides. MF already copies signed source strides
        // into a contiguous sample, so avoid an extra full-frame copy there.
        if codecs
            .iter()
            .any(|codec| matches!(codec.as_str(), "libsvtav1" | "libaom-av1"))
        {
            chain.push("copy".into());
        }
    }

    fn visual_filters(&self, operations: &[EditOperation]) -> Vec<String> {
        self.video_encoding.as_ref().map_or_else(
            || visual_filters_with_depth(operations, false),
            |encoding| encoding.visual_filters(operations),
        )
    }

    fn probe(request: &ExportRequest) -> Result<Self, ExportError> {
        Self::probe_with_audio(request, true)
    }

    fn probe_with_audio(request: &ExportRequest, include_audio: bool) -> Result<Self, ExportError> {
        if request.kind == MediaKind::Image {
            return Ok(Self::default());
        }
        let probe = || -> Result<Self, ffmpeg::Error> {
            ffmpeg::init()?;
            let input = ffmpeg::format::input(&request.source)?;
            let video = (request.kind == MediaKind::Video)
                .then(|| selected_video(&input, request.video_track))
                .transpose()?
                .flatten()
                .map(|stream| {
                    let decoder =
                        ffmpeg::codec::context::Context::from_parameters(stream.parameters())?
                            .decoder()
                            .video()?;
                    let ratio = rotation::sample_aspect(&input, &stream);
                    let size = (decoder.width(), decoder.height());
                    let mut output = video_encoding::VideoOutput {
                        size,
                        sar: (ratio.num > 0 && ratio.den > 0 && ratio.num != ratio.den)
                            .then_some((ratio.num, ratio.den)),
                        compact_avc: decoder.id() == ffmpeg::codec::Id::H264
                            && video_encoding::compact_source(
                                size,
                                decoder.bit_rate(),
                                stream.avg_frame_rate(),
                            ),
                    };
                    if let Some(matrix) = stream.side_data().find(|data| {
                        data.kind() == ffmpeg::codec::packet::side_data::Type::DisplayMatrix
                    }) && crate::VideoOrientation::from_bytes(Some(matrix.data()))
                        .is_ok_and(|orientation| orientation.swaps_axes())
                    {
                        output.transpose();
                    }
                    Ok::<_, ffmpeg::Error>((
                        stream.index(),
                        stream.time_base(),
                        output.edited(&request.operations),
                    ))
                })
                .transpose()?;
            let audio = include_audio
                .then(|| input.streams().best(ffmpeg::media::Type::Audio))
                .flatten()
                .map(|stream| {
                    let decoder =
                        ffmpeg::codec::context::Context::from_parameters(stream.parameters())?
                            .decoder()
                            .audio()?;
                    Ok::<_, ffmpeg::Error>((
                        stream.index(),
                        ffmpeg::Rational(1, decoder.rate() as i32),
                        decoder.channels(),
                    ))
                })
                .transpose()?;
            let duration = input.duration();
            let duration = if input
                .format()
                .name()
                .split(',')
                .any(|name| matches!(name, "matroska" | "webm"))
            {
                duration.checked_sub(crate::decode::input_origin(&input))
            } else {
                Some(duration)
            };
            let duration = duration
                .filter(|duration| *duration > 0)
                .and_then(|duration| duration.checked_mul(1000))
                .map(towavue_core::MediaTime::from_nanoseconds);
            Ok(Self {
                png_animation: false,
                gif_animation: false,
                png_image_sequence: false,
                video: video.map(|(index, time_base, ..)| (index, time_base)),
                output: video.map(|(_, _, output)| output).unwrap_or_default(),
                video_encoding: None,
                video_quality: VideoExportQuality::High,
                audio: audio.map(|(index, time_base, _)| (index, time_base)),
                audio_channels: audio.map(|(_, _, channels)| channels),
                audio_output_samples: None,
                duration,
                timeline: None,
                subtitles: None,
                subtitle_sources: if request.kind == MediaKind::Video {
                    subtitles::catalog(&input)
                } else {
                    Vec::new()
                },
                audio_post_filters: Vec::new(),
                audio_set: None,
                audio_alignment: None,
                metadata: MetadataExportOptions::default(),
            })
        };
        probe().map_err(|error| {
            crate::ExportFailure::diagnostic(Text::ExportStreamProbeContext, error).into()
        })
    }
}

fn ffmpeg_arguments(
    request: &ExportRequest,
    hardware: bool,
    streams: &ExportStreams,
) -> Vec<String> {
    let mut arguments = media_arguments(request, hardware, streams);
    if request.kind == MediaKind::Video
        && let Some(tracks) = &streams.subtitles
    {
        tracks.arguments(&mut arguments);
    }
    arguments
}

fn media_arguments(
    request: &ExportRequest,
    hardware: bool,
    streams: &ExportStreams,
) -> Vec<String> {
    let state = EditState::from_operations(&request.operations);
    let video_seek = video_input_seek(request, streams);
    let video_input = usize::from(video_seek.is_some() && streams.audio.is_some());
    let mut arguments = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-nostdin".into(),
        "-nostats".into(),
        "-progress".into(),
        "pipe:1".into(),
    ];
    if video_input == 1 {
        // Audio retains sequential decoder priming and its exact sample axis.
        // A shared input seek changes coarse-timestamp PCM alignment and AAC
        // samples, even with preroll. The second input decodes only video.
        arguments.extend([
            "-vn".into(),
            "-i".into(),
            request.source.display().to_string(),
        ]);
    }
    if let Some(seek) = video_seek {
        let ns = seek.as_nanoseconds();
        arguments.extend([
            "-ss".into(),
            format!("{}.{:06}", ns / 1_000_000_000, ns % 1_000_000_000 / 1000),
        ]);
        if video_input == 1 {
            arguments.push("-an".into());
        }
    }
    if let Some(encoding) = &streams.video_encoding {
        arguments.extend(
            encoding
                .input_arguments()
                .iter()
                .map(|argument| (*argument).into()),
        );
    }
    arguments.extend([
        "-i".into(),
        request.source.display().to_string(),
        "-map_metadata".into(),
        "0".into(),
    ]);
    if streams.png_animation {
        let input = arguments
            .iter()
            .position(|argument| argument == "-i")
            .expect("input argument");
        let options: &[&str] = if streams.png_image_sequence {
            &["-f", "image2pipe"]
        } else {
            &["-ignore_loop", "1", "-f", "apng"]
        };
        arguments.splice(input..input, options.iter().map(|value| (*value).into()));
    }
    if streams.gif_animation {
        let input = arguments
            .iter()
            .position(|argument| argument == "-i")
            .expect("input");
        arguments.splice(
            input..input,
            ["-xerror", "-ignore_loop", "1", "-f", "gif"].map(String::from),
        );
    }
    arguments.extend(streams.metadata.arguments());
    if request.kind == MediaKind::Audio {
        arguments.extend(["-vn".into(), "-sn".into(), "-dn".into()]);
    }
    if streams.audio_set.is_some() {
        audio_tracks::arguments(&mut arguments, request, hardware, streams, video_input);
        return arguments;
    }
    if let Some(timeline) = &streams.timeline {
        arguments.extend([
            "-copyts".into(),
            "-start_at_zero".into(),
            "-filter_complex".into(),
            timeline_filters(request, streams, timeline, hardware, video_input),
        ]);
        if streams.video.is_some() {
            arguments.extend(["-map".into(), "[outv]".into()]);
        }
        if streams.audio.is_some() {
            arguments.extend(["-map".into(), "[outa]".into()]);
        }
        arguments.extend(streams.codec_arguments(request, hardware));
        arguments.push(request.target.display().to_string());
        return arguments;
    }
    if streams.video.is_some() || streams.audio.is_some() {
        if state.trim_start.is_some() || state.trim_end.is_some() {
            arguments.push("-copyts".into());
            arguments.push("-start_at_zero".into());
        }
        for (stream, input) in [(streams.video, video_input), (streams.audio, 0)] {
            if let Some((index, _)) = stream {
                arguments.extend(["-map".into(), format!("{input}:{index}")]);
            }
        }
    }
    let mut visual = streams.visual_filters(&request.operations);
    let codecs = if streams.png_animation || streams.gif_animation {
        [
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "-pix_fmt",
            "rgba",
            "-fps_mode",
            "passthrough",
            "-enc_time_base",
            "1/1000",
        ]
        .map(String::from)
        .to_vec()
    } else {
        streams.codec_arguments(request, hardware)
    };
    match request.kind {
        MediaKind::Image => {
            if streams.png_animation || streams.gif_animation {
                // Preserve frame order independently of timestamp rounding; restore exact source delays in staging.
                visual.extend(["settb=1/1000".into(), "setpts=N*100".into()]);
            }
            if !visual.is_empty() {
                arguments.extend(["-vf".into(), visual.join(",")]);
            }
            if !streams.png_animation && !streams.gif_animation {
                arguments.extend(["-frames:v".into(), "1".into()]);
            }
        }
        MediaKind::Video => {
            let mut video = video_filters(
                visual,
                &state,
                streams.video.map(|(_, time_base)| time_base),
            );
            streams.finish_video_filters(&mut video, &codecs, hardware);
            if !video.is_empty() {
                arguments.extend(["-vf".into(), video.join(",")]);
            }
            let mut audio = audio_filters(
                &state,
                streams.audio.map(|(_, time_base)| time_base),
                streams.audio_output_samples,
            );
            if let Some(alignment) = &streams.audio_alignment {
                audio.insert(0, alignment.clone());
            }
            audio.extend(streams.audio_post_filters.iter().cloned());
            if !audio.is_empty() {
                arguments.extend(["-af".into(), audio.join(",")]);
            }
        }
        MediaKind::Audio => {
            let mut audio = audio_filters(
                &state,
                streams.audio.map(|(_, time_base)| time_base),
                streams.audio_output_samples,
            );
            if let Some(alignment) = &streams.audio_alignment {
                audio.insert(0, alignment.clone());
            }
            audio.extend(streams.audio_post_filters.iter().cloned());
            if !audio.is_empty() {
                arguments.extend(["-af".into(), audio.join(",")]);
            }
        }
    }
    arguments.extend(codecs);
    arguments.push(request.target.display().to_string());
    arguments
}

// Seek video only before the earliest retained source interval. Keep a second
// of preroll and the original timestamp axis (-copyts/-start_at_zero); existing
// trim filters still determine exact frame inclusion. Interior gaps are unchanged.
fn video_input_seek(
    request: &ExportRequest,
    streams: &ExportStreams,
) -> Option<towavue_core::MediaTime> {
    if request.kind != MediaKind::Video || streams.video.is_none() {
        return None;
    }
    let start = if let Some(timeline) = &streams.timeline {
        timeline
            .spans()
            .iter()
            .map(|span| span.source().start())
            .min()?
    } else {
        EditState::from_operations(&request.operations).trim_start?
    };
    let nanoseconds = start.as_nanoseconds().saturating_sub(1_000_000_000) / 1000 * 1000;
    (nanoseconds > 0).then(|| towavue_core::MediaTime::from_nanoseconds(nanoseconds))
}

fn timeline_filters(
    request: &ExportRequest,
    streams: &ExportStreams,
    timeline: &towavue_core::EditTimeline,
    hardware: bool,
    video_input: usize,
) -> String {
    let master = EditState::from_operations(&request.operations);
    let count = timeline.spans().len();
    let mut filters = Vec::new();
    for (stream, prefix, split, input) in [
        (streams.video, "v", "split", video_input),
        (streams.audio, "a", "asplit", 0),
    ] {
        if let Some((index, _)) = stream {
            let outputs = (0..count)
                .map(|part| format!("[{prefix}s{part}]"))
                .collect::<String>();
            let align = if prefix == "a"
                && let Some(alignment) = &streams.audio_alignment
            {
                format!("{alignment},")
            } else {
                String::new()
            };
            filters.push(format!("[{input}:{index}]{align}{split}={count}{outputs}"));
        }
    }
    let mut inputs = String::new();
    let mut edited_ns = 0_i64;
    for (index, span) in timeline.spans().iter().enumerate() {
        let state = EditState {
            trim_start: Some(span.source().start()),
            trim_end: Some(span.source().end()),
            ..Default::default()
        };
        if let Some((_, time_base)) = streams.video {
            let trim = trim_filter("trim", &state, time_base).expect("validated timeline interval");
            filters.push(format!(
                "[vs{index}]{trim},setpts=(PTS-STARTPTS)*{}/{}/{:.9}[v{index}]",
                span.duration().as_nanoseconds(),
                span.source().duration().as_nanoseconds(),
                master.rate
            ));
            inputs.push_str(&format!("[v{index}]"));
        }
        if let Some((_, time_base)) = streams.audio {
            let mut audio = vec![
                trim_filter("atrim", &state, time_base).expect("validated timeline interval"),
                "asetpts=PTS-STARTPTS".into(),
                "aformat=sample_fmts=flt".into(),
            ];
            let rate = span.rate() * f64::from(master.rate);
            if rate != 1.0 {
                audio.extend(crate::tempo::timeline_filters(
                    rate,
                    9,
                    time_base.denominator() as u32,
                ));
            }
            let volume = f64::from(span.volume()) * f64::from(master.volume);
            if volume != 1.0 {
                audio.push(format!("volume={volume:.9}"));
            }
            // atempo may produce a short tail. Keep every join on the planned sample axis.
            let sample_at = |ns: i64| {
                crate::tempo::output_sample_boundary(
                    ns,
                    time_base.denominator() as u32,
                    master.rate,
                )
            };
            let samples =
                sample_at(edited_ns + span.duration().as_nanoseconds()) - sample_at(edited_ns);
            audio.push(format!("apad=whole_len={samples}"));
            audio.push(format!("atrim=end_sample={samples}"));
            filters.push(format!("[as{index}]{}[a{index}]", audio.join(",")));
            inputs.push_str(&format!("[a{index}]"));
        }
        edited_ns += span.duration().as_nanoseconds();
    }
    let video = usize::from(streams.video.is_some());
    let audio = usize::from(streams.audio.is_some());
    let outputs = format!(
        "{}{}",
        if video == 1 { "[joinedv]" } else { "" },
        if audio == 0 {
            ""
        } else if streams.audio_post_filters.is_empty() {
            "[outa]"
        } else {
            "[joineda]"
        }
    );
    filters.push(format!(
        "{inputs}concat=n={count}:v={video}:a={audio}{outputs}"
    ));
    if audio == 1 && !streams.audio_post_filters.is_empty() {
        filters.push(format!(
            "[joineda]{}[outa]",
            streams.audio_post_filters.join(",")
        ));
    }
    if video == 1 {
        let mut visual = streams.visual_filters(&request.operations);
        streams.finish_video_filters(
            &mut visual,
            &streams.codec_arguments(request, hardware),
            hardware,
        );
        if visual.is_empty() {
            visual.push("null".into());
        }
        filters.push(format!("[joinedv]{}[outv]", visual.join(",")));
    }
    filters.join(";")
}

#[cfg(test)]
fn codec_arguments(
    request: &ExportRequest,
    hardware: bool,
    quality: VideoExportQuality,
) -> Vec<String> {
    codec_arguments_for_output(
        request,
        hardware,
        quality,
        video_encoding::VideoOutput {
            size: (1920, 1080),
            ..Default::default()
        },
    )
}

fn codec_arguments_for_output(
    request: &ExportRequest,
    hardware: bool,
    quality: VideoExportQuality,
    output: video_encoding::VideoOutput,
) -> Vec<String> {
    let extension = request
        .target
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let codecs: &[&str] = match (request.kind, extension.as_str(), hardware) {
        (MediaKind::Video, _, true) => &["-c:v", "h264_mf", "-hw_encoding", "1", "-c:a", "aac"],
        (MediaKind::Video, "webm", false) => &["-c:v", "libvpx-vp9", "-c:a", "libopus"],
        (MediaKind::Video, "avi", false) => &["-c:v", "mpeg4", "-c:a", "pcm_s16le"],
        (MediaKind::Video, "wmv", false) => &["-c:v", "wmv2", "-c:a", "wmav2"],
        (MediaKind::Video, _, false) => &["-c:v", "h264_mf", "-c:a", "aac"],
        (MediaKind::Audio, "mp3", _) => &["-c:a", "libmp3lame"],
        (MediaKind::Audio, "ogg" | "opus", _) => &["-c:a", "libopus"],
        (MediaKind::Audio, "wav", _) => &["-c:a", "pcm_s16le"],
        (MediaKind::Audio, "flac", _) => &["-c:a", "flac"],
        (MediaKind::Audio, _, _) => &["-c:a", "aac"],
        (MediaKind::Image, "avif", _) => &["-c:v", "libaom-av1", "-still-picture", "1"],
        (MediaKind::Image, "webp", _) => &["-c:v", "libwebp"],
        (MediaKind::Image, "jpg" | "jpeg", _) => &["-c:v", "mjpeg"],
        (MediaKind::Image, "png", _) => &["-c:v", "png"],
        (MediaKind::Image, "apng", _) => &["-c:v", "apng", "-f", "apng"],
        (MediaKind::Image, "gif", _) => &["-c:v", "gif"],
        (MediaKind::Image, "tif" | "tiff", _) => &["-c:v", "tiff"],
        (MediaKind::Image, "bmp", _) => &["-c:v", "bmp"],
        (MediaKind::Image, _, _) => &[],
    };
    let mut arguments: Vec<String> = codecs.iter().map(|argument| (*argument).into()).collect();
    if !hardware && codecs.get(1) == Some(&"h264_mf") {
        arguments.extend(quality.software_h264(output.size, output.compact_avc));
    } else if request.kind == MediaKind::Video {
        arguments.extend(
            quality
                .codec_arguments(codecs[1])
                .iter()
                .map(|argument| (*argument).into()),
        );
    }
    if codecs.get(1) == Some(&"h264_mf")
        && let Some(metadata) = output.h264_metadata(hardware)
    {
        arguments.extend(["-bsf:v".into(), metadata]);
    }
    arguments
}

pub(crate) fn visual_filters(operations: &[EditOperation]) -> Vec<String> {
    visual_filters_with_depth(operations, false)
}

fn color_filter(color: towavue_core::ImageColor) -> String {
    let mut filters = vec!["format=rgba".to_owned()];
    if color.points() != [(0, 0), (255, 255)] {
        let points = color
            .points()
            .iter()
            .map(|&(x, y)| format!("{}/{}", f64::from(x) / 255.0, f64::from(y) / 255.0))
            .collect::<Vec<_>>()
            .join(" ");
        filters.push(format!("curves=interp=natural:all='{points}'"));
    }
    if color.saturation() != 100 {
        // Round once after mixing all channels. Rounding each contribution
        // separately can shift a neutral gray even when only saturation changes.
        let saturation = i32::from(color.saturation());
        let weights = [2126, 7152, 722].map(|w| w * (100 - saturation));
        let mut channels = Vec::new();
        for (index, name) in ["r", "g", "b"].into_iter().enumerate() {
            let mut row = weights;
            row[index] += 10000 * saturation;
            let [r, g, b] = row;
            channels.push(format!(
                "{name}='clip(floor(({r}*r(X,Y)+{g}*g(X,Y)+{b}*b(X,Y)+500000)/1000000),0,255)'"
            ));
        }
        filters.push(format!(
            "format=gbrap,geq={}:a='alpha(X,Y)':interpolation=nearest,format=rgba",
            channels.join(":")
        ));
    }
    filters.join(",")
}

fn visual_filters_with_depth(operations: &[EditOperation], high_depth: bool) -> Vec<String> {
    let rgb = if high_depth { "gbrp16le" } else { "gbrp" };
    // The rotate filter accepts full-depth planar YUV, but only 8-bit planar RGB.
    // Use unsubsampled 16-bit YUV throughout high-depth rotation and padding.
    let rotation_format = if high_depth { "yuv444p16le" } else { "gbrp" };
    operations
        .iter()
        .filter_map(|operation| match *operation {
            EditOperation::ResizeVideo(resize) => {
                if resize.is_identity() { return None; }
                let (width, height) = resize.size();
                let flags = match resize.filter() {
                    towavue_core::ResampleFilter::Nearest => "neighbor",
                    towavue_core::ResampleFilter::Bilinear => "bilinear",
                    towavue_core::ResampleFilter::Bicubic => "bicubic",
                    towavue_core::ResampleFilter::Lanczos => "lanczos",
                };
                // Preserve full RGB input; the scaler otherwise subsamples color
                // for even-width sources reduced by at least half, even in GBRP.
                Some(format!("format={rgb},scale={width}:{height}:flags={flags}+full_chroma_inp,format={rgb},setsar=1"))
            }
            EditOperation::RotateVideo(rotation) => {
                if rotation.tenths() == 0 { return None; }
                let (square_width, square_height) = rotation.square_size();
                let (raster_width, raster_height) = rotation.raster_size();
                let (width, height) = rotation.size();
                let rotate = match rotation.tenths() {
                    900 => "transpose=clock".into(),
                    -900 => "transpose=cclock".into(),
                    -1800 | 1800 => "hflip,vflip".into(),
                    tenths => format!("rotate={tenths}*PI/1800:ow={raster_width}:oh={raster_height}:c=black:bilinear=1"),
                };
                Some(format!("format={rotation_format},scale={square_width}:{square_height}:flags=bilinear,format={rotation_format},setsar=1,{rotate},pad={width}:{height}:0:0:color=black,setsar=1"))
            }
            EditOperation::AdjustColor(color) => Some(color_filter(color)),
            EditOperation::RotateImage(rotation) => Some(match rotation.tenths() {
                0 => "null".into(),
                900 => "transpose=clock".into(),
                -900 => "transpose=cclock".into(),
                -1800 | 1800 => "hflip,vflip".into(),
                tenths => {
                    let (width, height) = rotation.size();
                    // The pinned rotate filter supports GBRAP8, not GBRAP16.
                    // Premultiplication prevents hidden RGB from bleeding across alpha edges.
                    format!("format=gbrap,premultiply=inplace=1,rotate={tenths}*PI/1800:ow={width}:oh={height}:c=black@0:bilinear=1,unpremultiply=inplace=1,format=rgba")
                }
            }),
            EditOperation::Resize(resize) => {
                use towavue_core::ResampleFilter;
                let (width, height) = resize.size();
                let flags = match resize.filter {
                    ResampleFilter::Nearest => "neighbor",
                    ResampleFilter::Bilinear => "bilinear",
                    ResampleFilter::Bicubic => "bicubic",
                    ResampleFilter::Lanczos => "lanczos",
                };
                let scale = format!("scale={width}:{height}:flags={flags}");
                Some(if resize.filter == ResampleFilter::Nearest {
                    format!("format=rgba,{scale},format=rgba")
                } else {
                    format!("format=gbrap16le,premultiply=inplace=1,{scale},unpremultiply=inplace=1,format=rgba")
                })
            }
            EditOperation::Crop(region) => Some(format!(
                "crop={}:{}:{}:{}:exact=1",
                region.width, region.height, region.x, region.y
            )),
            EditOperation::RotateClockwise => Some("transpose=clock".into()),
            EditOperation::RotateCounterclockwise => Some("transpose=cclock".into()),
            EditOperation::FlipHorizontal => Some("hflip".into()),
            EditOperation::FlipVertical => Some("vflip".into()),
            EditOperation::SetAudioTrackOutput(..)
            | EditOperation::SetTrimStart(_)
            | EditOperation::SetTrimEnd(_)
            | EditOperation::SetVolume(_)
            | EditOperation::SetRate(_)
            | EditOperation::Timeline(_) => None,
        })
        .collect()
}

fn video_filters(
    mut filters: Vec<String>,
    state: &EditState,
    time_base: Option<ffmpeg::Rational>,
) -> Vec<String> {
    if let Some(trim) = time_base.and_then(|time_base| trim_filter("trim", state, time_base)) {
        filters.push(trim);
    }
    if state.trim_start.is_some() || state.trim_end.is_some() || state.rate != 1.0 {
        filters.push(if state.rate == 1.0 {
            "setpts=PTS-STARTPTS".into()
        } else {
            format!("setpts=(PTS-STARTPTS)/{:.4}", state.rate)
        });
    }
    filters
}

fn audio_filters(
    state: &EditState,
    time_base: Option<ffmpeg::Rational>,
    output_samples: Option<u64>,
) -> Vec<String> {
    let mut filters = Vec::new();
    if let Some(trim) = time_base.and_then(|time_base| trim_filter("atrim", state, time_base)) {
        filters.push(trim);
        filters.push("asetpts=PTS-STARTPTS".into());
    }
    if state.rate != 1.0 {
        if let Some(samples) = output_samples {
            let sample_rate = time_base.expect("counted audio stream").denominator() as u32;
            filters.extend(crate::tempo::timeline_filters(
                f64::from(state.rate),
                9,
                sample_rate,
            ));
            filters.push(format!("apad=whole_len={samples}"));
            filters.push(format!("atrim=end_sample={samples}"));
        } else {
            filters.extend(atempo_filters(state.rate));
        }
    }
    if state.volume != 1.0 {
        filters.push(format!("volume={:.4}", state.volume));
    }
    filters
}

fn trim_filter(name: &str, state: &EditState, time_base: ffmpeg::Rational) -> Option<String> {
    // A half-open source interval keeps the first tick/sample at or after each boundary.
    let ticks = |time: towavue_core::MediaTime| {
        let numerator = i128::from(time.as_nanoseconds()) * i128::from(time_base.denominator());
        let denominator = 1_000_000_000_i128 * i128::from(time_base.numerator());
        (numerator + denominator - 1) / denominator
    };
    match (state.trim_start, state.trim_end) {
        (Some(start), Some(end)) if start < end => Some(format!(
            "{name}=start_pts={}:end_pts={}",
            ticks(start),
            ticks(end)
        )),
        (Some(start), None) => Some(format!("{name}=start_pts={}", ticks(start))),
        (None, Some(end)) => Some(format!("{name}=start_pts=0:end_pts={}", ticks(end))),
        _ => None,
    }
}

fn atempo_filters(rate: f32) -> Vec<String> {
    tempo_filters(f64::from(rate), 4)
}

fn tempo_filters(rate: f64, precision: usize) -> Vec<String> {
    crate::tempo::filters(rate, precision)
}

pub(crate) fn same_path(left: &Path, right: &Path) -> bool {
    let normalize = |path: &Path| {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_owned())
            .to_string_lossy()
            .to_lowercase()
    };
    normalize(left) == normalize(right)
}

#[cfg(test)]
#[path = "export_seek_tests.rs"]
mod seek_tests;
#[cfg(test)]
#[path = "export_timeline_tests.rs"]
mod timeline_tests;
#[cfg(test)]
#[path = "export_video_quality_tests.rs"]
mod video_quality_tests;

fn selected_video(
    input: &ffmpeg::format::context::Input,
    track: Option<towavue_core::VideoTrackId>,
) -> Result<Option<ffmpeg::Stream<'_>>, ffmpeg::Error> {
    crate::decode::video_tracks::selected_stream(input, track)
        .map_err(|_| ffmpeg::Error::StreamNotFound)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::DecodeOutput;
    use image::{ImageFormat, Rgb, RgbImage};
    use towavue_core::{MediaTime, PixelCrop};

    use super::*;

    #[test]
    fn export_preserves_playback_streams_with_and_without_trim() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-export-streams-{unique}"));
        fs::create_dir(&directory).expect("fixture directory");
        let source = directory.join("source.mkv");
        let executable = PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg"))
            .join("bin/ffmpeg.exe");
        let generated = crate::hidden_test_command(executable)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=160x96:r=30:d=1",
            ])
            .args(["-f", "lavfi", "-i", "color=red:s=320x240:r=30:d=1"])
            .args([
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:sample_rate=48000:duration=1",
            ])
            .args(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo:d=1"])
            .args(["-map", "0:v", "-map", "1:v", "-map", "2:a", "-map", "3:a"])
            .args([
                "-c:v",
                "h264_mf",
                "-c:a",
                "pcm_s16le",
                "-disposition",
                "0",
                "-disposition:a:1",
                "hearing_impaired",
            ])
            .arg(&source)
            .output()
            .expect("generate multistream fixture");
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stderr)
        );
        let inspect = |path: &Path, dimensions: Option<(u32, u32)>| {
            let mut video_seen = false;
            let mut audible = false;
            crate::decode_file(path, |output| {
                match output {
                    DecodeOutput::Video(frame) => {
                        assert_eq!(
                            Some((frame.width, frame.height)),
                            dimensions,
                            "{}",
                            path.display()
                        );
                        assert!(
                            frame.rgba[0] < 10 && frame.rgba[2] > 240,
                            "export must retain the blue playback stream"
                        );
                        video_seen = true;
                    }
                    DecodeOutput::Audio(chunk) => {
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
            .expect("decode selected streams");
            assert_eq!(video_seen, dimensions.is_some());
            assert!(audible, "export must retain the audible playback stream");
        };
        inspect(&source, Some((160, 96)));
        for (name, kind, operations, dimensions) in [
            ("plain.mkv", MediaKind::Video, vec![], Some((160, 96))),
            (
                "crop.mkv",
                MediaKind::Video,
                vec![EditOperation::Crop(PixelCrop {
                    x: 0,
                    y: 0,
                    width: 32,
                    height: 32,
                })],
                Some((32, 32)),
            ),
            (
                "trim.mkv",
                MediaKind::Video,
                vec![EditOperation::SetTrimEnd(MediaTime::from_nanoseconds(
                    500_000_000,
                ))],
                Some((160, 96)),
            ),
            ("audio.wav", MediaKind::Audio, vec![], None),
        ] {
            let target = directory.join(name);
            let request = ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind,
                operations,
                hardware_encode: false,
                video_track: None,
            };
            let streams = ExportStreams::probe(&request).expect("selected input streams");
            for hardware in [false, true] {
                let arguments = ffmpeg_arguments(&request, hardware, &streams).join(" ");
                assert!(arguments.contains("-map 0:2"));
                assert_eq!(arguments.contains("-map 0:0"), kind == MediaKind::Video);
                assert_eq!(
                    arguments.contains("-copyts -start_at_zero"),
                    name == "trim.mkv"
                );
            }
            export_media(&request).expect("export selected streams");
            inspect(&target, dimensions);
        }
        fs::remove_dir_all(directory).expect("remove owned export fixtures");
    }

    #[test]
    fn trim_export_preserves_source_boundaries_and_rejects_empty_media() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-trim-boundary-{unique}"));
        fs::create_dir(&directory).expect("fixture directory");
        let source = directory.join("source.mkv");
        let executable =
            PathBuf::from(std::env::var_os("FFMPEG_DIR").expect("fixed FFmpeg directory"))
                .join("bin/ffmpeg.exe");
        let generated = crate::hidden_test_command(&executable).args([
            "-v", "error", "-f", "lavfi", "-i",
            "nullsrc=size=160x96:rate=30:duration=2,geq=r='mod(N*37,256)':g='mod(N*67,256)':b='mod(N*97,256)'",
            "-f", "lavfi", "-i", "sine=sample_rate=48000:duration=2", "-c:v", "ffv1", "-c:a", "pcm_s16le",
        ]).arg(&source).output().expect("generate boundary fixture");
        assert!(
            generated.status.success(),
            "{}",
            String::from_utf8_lossy(&generated.stderr)
        );
        for (start_ns, end_ns) in [
            (33_400_000, 99_600_000),
            (67_000_001, 100_000_001),
            (1_067_000_001, 1_100_000_001),
        ] {
            let start = MediaTime::from_nanoseconds(start_ns);
            let end = MediaTime::from_nanoseconds(end_ns);
            let (mut expected_pixels, mut expected_samples) = (Vec::new(), 0);
            let mut expected_audio = Vec::new();
            crate::decode::decode_file(&source, |output| {
                match output {
                    DecodeOutput::Video(frame)
                        if frame.presentation_time >= start && frame.presentation_time < end =>
                    {
                        expected_pixels.push(frame.rgba[..3].to_vec())
                    }
                    DecodeOutput::Audio(mut chunk) => {
                        crate::decode::clip_audio_chunk(&mut chunk, start, Some(end));
                        expected_samples += chunk.frames;
                        expected_audio.extend(chunk.bytes);
                    }
                    _ => {}
                }
                true
            })
            .expect("source interval");
            let (mut live_frames, mut live_audio) = (0, Vec::new());
            crate::decode::decode_file_parallel(&source, start, Some(end), None, |output| {
                match output {
                    crate::decode::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(_)) => {
                        live_frames += 1
                    }
                    crate::decode::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(
                        chunk,
                    )) => live_audio.extend(chunk.bytes),
                    _ => {}
                }
                true
            })
            .expect("live interval");
            assert_eq!(live_frames, expected_pixels.len());
            assert_eq!(live_audio.len(), expected_audio.len());
            // Seeking into coarse PTS can lose the original sub-tick sample phase.
            // Compare exact live samples only when demux preroll still starts at zero.
            if start_ns < 100_000_000 {
                assert!(
                    live_audio == expected_audio,
                    "live source samples at {start_ns}..{end_ns}"
                );
            } else {
                let probe = &live_audio[48 * 8..112 * 8];
                let offset = expected_audio
                    .windows(probe.len())
                    .step_by(8)
                    .position(|samples| samples == probe)
                    .expect("matching source samples") as i64
                    - 48;
                assert!(
                    offset.abs() <= 24,
                    "seek phase exceeds half a millisecond: {offset} samples"
                );
                eprintln!(
                    "coarse PTS seek at {start_ns} ns: source phase offset {offset} samples ({:.3} ms)",
                    offset as f64 / 48.0
                );
            }
            let target = directory.join(format!("{start_ns}.avi"));
            export_media(&ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind: MediaKind::Video,
                operations: vec![
                    EditOperation::SetTrimStart(start),
                    EditOperation::SetTrimEnd(end),
                ],
                hardware_encode: false,
                video_track: None,
            })
            .expect("trim export");
            let (mut actual_pixels, mut actual_samples) = (Vec::new(), 0);
            let mut actual_audio = Vec::new();
            crate::decode::decode_file(&target, |output| {
                match output {
                    DecodeOutput::Video(frame) => actual_pixels.push(frame.rgba[..3].to_vec()),
                    DecodeOutput::Audio(chunk) => {
                        actual_samples += chunk.frames;
                        actual_audio.extend(chunk.bytes);
                    }
                }
                true
            })
            .expect("decode trimmed output");
            assert_eq!(
                actual_pixels.len(),
                expected_pixels.len(),
                "frame count at {start_ns}..{end_ns}"
            );
            for (actual, expected) in actual_pixels.iter().zip(&expected_pixels) {
                assert!(
                    actual
                        .iter()
                        .zip(expected)
                        .all(|(actual, expected)| actual.abs_diff(*expected) <= 4),
                    "wrong source frame: {actual:?} != {expected:?}"
                );
            }
            assert_eq!(
                actual_samples, expected_samples,
                "sample count at {start_ns}..{end_ns}"
            );
            assert!(
                actual_audio == expected_audio,
                "export source samples at {start_ns}..{end_ns}"
            );
        }
        let shifted = directory.join("shifted.mkv");
        let remux = crate::hidden_test_command(&executable)
            .args(["-v", "error", "-i"])
            .arg(&source)
            .args(["-map", "0", "-c", "copy", "-output_ts_offset", "5"])
            .arg(&shifted)
            .output()
            .expect("offset fixture");
        assert!(
            remux.status.success(),
            "{}",
            String::from_utf8_lossy(&remux.stderr)
        );
        let shifted_target = directory.join("shifted.avi");
        let mut first_video = None;
        crate::decode::decode_file(&shifted, |output| {
            if let DecodeOutput::Video(frame) = output {
                first_video.get_or_insert(frame.presentation_time);
            }
            true
        })
        .expect("decode nonzero-origin source");
        assert_eq!(first_video, Some(MediaTime::ZERO));
        let (mut videos, mut samples) = (0, 0);
        crate::decode::decode_file_parallel(
            &shifted,
            MediaTime::from_nanoseconds(1_000_000_000),
            Some(MediaTime::from_nanoseconds(1_100_000_000)),
            None,
            |output| {
                match output {
                    crate::decode::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Video(_)) => {
                        videos += 1
                    }
                    crate::decode::ParallelSoftwareDecodeOutput::Item(DecodeOutput::Audio(
                        chunk,
                    )) => samples += chunk.frames,
                    _ => {}
                }
                true
            },
        )
        .expect("seek and trim relative to the source origin");
        assert_eq!((videos, samples), (3, 4_800));
        export_media(&ExportRequest {
            source: shifted,
            target: shifted_target.clone(),
            kind: MediaKind::Video,
            operations: vec![
                EditOperation::SetTrimStart(MediaTime::from_nanoseconds(67_000_001)),
                EditOperation::SetTrimEnd(MediaTime::from_nanoseconds(100_000_001)),
            ],
            hardware_encode: false,
            video_track: None,
        })
        .expect("source-offset trim export");
        let mut decoded_outputs = Vec::new();
        for path in [directory.join("67000001.avi"), shifted_target] {
            let (mut pixels, mut audio) = (Vec::new(), Vec::new());
            crate::decode::decode_file(&path, |output| {
                match output {
                    DecodeOutput::Video(frame) => pixels.extend(frame.rgba),
                    DecodeOutput::Audio(chunk) => audio.extend(chunk.bytes),
                }
                true
            })
            .expect("decode offset comparison");
            decoded_outputs.push((pixels, audio));
        }
        assert!(
            decoded_outputs[0] == decoded_outputs[1],
            "source offset changed selected media"
        );
        for (kind, end_ns) in [
            (MediaKind::Video, 2),
            (MediaKind::Video, 100_000),
            (MediaKind::Audio, 2),
        ] {
            let target = directory.join(if kind == MediaKind::Video {
                "empty.avi"
            } else {
                "empty.wav"
            });
            fs::write(&target, b"previous export").expect("existing target");
            let result = export_media(&ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind,
                operations: vec![
                    EditOperation::SetTrimStart(MediaTime::from_nanoseconds(1)),
                    EditOperation::SetTrimEnd(MediaTime::from_nanoseconds(end_ns)),
                ],
                hardware_encode: false,
                video_track: None,
            });
            assert!(result.is_err(), "empty {kind:?} must fail: {result:?}");
            assert_eq!(
                fs::read(target).expect("target remains"),
                b"previous export"
            );
        }
        fs::remove_dir_all(directory).expect("remove owned boundary fixtures");
    }

    #[test]
    fn image_export_preserves_operation_order() {
        let request = ExportRequest {
            source: "in.png".into(),
            target: "out.png".into(),
            kind: MediaKind::Image,
            operations: vec![
                EditOperation::Crop(PixelCrop {
                    x: 4,
                    y: 6,
                    width: 20,
                    height: 18,
                }),
                EditOperation::RotateClockwise,
                EditOperation::FlipHorizontal,
            ],
            hardware_encode: false,
            video_track: None,
        };

        let arguments = ffmpeg_arguments(&request, false, &ExportStreams::default());
        let filter = arguments
            .windows(2)
            .find_map(|pair| (pair[0] == "-vf").then_some(pair[1].as_str()))
            .expect("video filter argument");

        assert_eq!(filter, "crop=20:18:4:6:exact=1,transpose=clock,hflip");
    }

    #[test]
    fn trim_ticks_round_up_and_keep_implicit_source_start() {
        let mut state = EditState {
            trim_end: Some(MediaTime::from_nanoseconds(1)),
            ..EditState::default()
        };
        assert_eq!(
            trim_filter("trim", &state, ffmpeg::Rational(1, 1000)).as_deref(),
            Some("trim=start_pts=0:end_pts=1")
        );
        state.trim_start = Some(MediaTime::from_nanoseconds(33_333_334));
        state.trim_end = None;
        assert_eq!(
            trim_filter("trim", &state, ffmpeg::Rational(1, 30)).as_deref(),
            Some("trim=start_pts=2")
        );
        assert_eq!(
            trim_filter("atrim", &state, ffmpeg::Rational(1, 48000)).as_deref(),
            Some("atrim=start_pts=1601")
        );
    }

    #[test]
    fn video_export_builds_trim_rate_and_volume_filters() {
        let request = ExportRequest {
            source: "in.mp4".into(),
            target: "out.mp4".into(),
            kind: MediaKind::Video,
            operations: vec![
                EditOperation::SetTrimStart(MediaTime::from_nanoseconds(2_000_000_000)),
                EditOperation::SetTrimEnd(MediaTime::from_nanoseconds(5_000_000_000)),
                EditOperation::SetRate(4.0),
                EditOperation::SetVolume(0.5),
            ],
            hardware_encode: false,
            video_track: None,
        };

        let streams = ExportStreams {
            video: Some((0, ffmpeg::Rational(1, 1000))),
            audio: Some((1, ffmpeg::Rational(1, 48000))),
            ..Default::default()
        };
        let arguments = ffmpeg_arguments(&request, false, &streams).join(" ");

        assert!(
            arguments.contains("trim=start_pts=2000:end_pts=5000,setpts=(PTS-STARTPTS)/4.0000")
        );
        assert!(arguments.contains("atrim=start_pts=96000:end_pts=240000,asetpts=PTS-STARTPTS,atempo=2.0000,atempo=2.0000,volume=0.5000"));
        assert!(arguments.contains("-copyts -start_at_zero -map 1:0 -map 0:1"));
    }

    #[test]
    fn hardware_request_forces_media_foundation_hardware_mode() {
        let request = ExportRequest {
            source: "in.mp4".into(),
            target: "out.mp4".into(),
            kind: MediaKind::Video,
            operations: Vec::new(),
            hardware_encode: true,
            video_track: None,
        };

        let arguments = ffmpeg_arguments(&request, true, &ExportStreams::default()).join(" ");

        assert!(arguments.contains("-c:v h264_mf -hw_encoding 1"));
    }

    #[test]
    fn source_cannot_be_its_own_export_target() {
        let request = ExportRequest {
            source: "same.wav".into(),
            target: "same.wav".into(),
            kind: MediaKind::Audio,
            operations: Vec::new(),
            hardware_encode: false,
            video_track: None,
        };

        assert!(matches!(
            export_media(&request),
            Err(ExportError::SameAsSource)
        ));
    }

    #[test]
    fn invalid_trim_is_rejected_before_preparing_output_or_starting_ffmpeg() {
        for operations in [
            vec![EditOperation::SetTrimEnd(MediaTime::ZERO)],
            vec![EditOperation::SetTrimStart(MediaTime::from_nanoseconds(-1))],
            vec![
                EditOperation::SetTrimStart(MediaTime::from_nanoseconds(2_000_000_000)),
                EditOperation::SetTrimEnd(MediaTime::from_nanoseconds(1_000_000_000)),
            ],
        ] {
            let request = ExportRequest {
                source: "missing-source.mp4".into(),
                target: "missing-parent/output.mp4".into(),
                kind: MediaKind::Video,
                operations,
                hardware_encode: false,
                video_track: None,
            };
            assert!(matches!(
                export_media(&request),
                Err(ExportError::InvalidTrim)
            ));
        }
    }

    #[test]
    fn failed_encode_preserves_existing_target() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-failed-export-{unique}"));
        fs::create_dir(&directory).expect("create fixture directory");
        let source = directory.join("source.png");
        let target = directory.join("target.png");
        RgbImage::from_pixel(40, 30, Rgb([20, 40, 60]))
            .save(&source)
            .expect("source");
        fs::write(&target, b"previous export").expect("existing target");
        let result = export_media(&ExportRequest {
            source,
            target: target.clone(),
            kind: MediaKind::Image,
            operations: vec![EditOperation::Crop(PixelCrop {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            })],
            hardware_encode: false,
            video_track: None,
        });
        assert!(result.is_err(), "zero-pixel crop must fail");
        let contents = fs::read(&target).expect("target remains");
        fs::remove_dir_all(&directory).expect("remove fixture directory");
        assert_eq!(contents, b"previous export");
    }

    #[test]
    fn ffmpeg_exports_image_edits_without_changing_source() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let source = std::env::temp_dir().join(format!("towavue-export-{unique}-source.png"));
        let target = std::env::temp_dir().join(format!("towavue-export-{unique}-target.png"));
        RgbImage::from_pixel(40, 30, Rgb([20, 40, 60]))
            .save_with_format(&source, ImageFormat::Png)
            .expect("write export fixture");
        fs::write(&target, b"previous export").expect("existing target");
        let request = ExportRequest {
            source: source.clone(),
            target: target.clone(),
            kind: MediaKind::Image,
            operations: vec![
                EditOperation::Crop(PixelCrop {
                    x: 0,
                    y: 0,
                    width: 20,
                    height: 30,
                }),
                EditOperation::RotateClockwise,
            ],
            hardware_encode: false,
            video_track: None,
        };

        export_media(&request).expect("export edited image");
        let exported = crate::decode_image(&target).expect("decode exported image");
        let original = crate::decode_image(&source).expect("decode original image");
        fs::remove_file(source).expect("remove source fixture");
        fs::remove_file(target).expect("remove target fixture");

        assert_eq!(original.dimensions(), (40, 30));
        assert_eq!(exported.dimensions(), (30, 20));
    }

    #[test]
    fn pixel_crops_export_one_pixel_odd_bounds_and_nested_rotations_exactly() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-pixel-crop-{unique}"));
        fs::create_dir(&directory).expect("fixture directory");
        let source = directory.join("source.png");
        let pixels = RgbImage::from_fn(8, 8, |x, y| Rgb([(x * 30) as u8, (y * 30) as u8, 70]));
        pixels.save(&source).expect("source image");
        let original = fs::read(&source).expect("source bytes");
        for crop in [
            PixelCrop {
                x: 3,
                y: 2,
                width: 1,
                height: 1,
            },
            PixelCrop {
                x: 1,
                y: 3,
                width: 5,
                height: 3,
            },
        ] {
            let target = directory.join("crop.png");
            export_media(&ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind: MediaKind::Image,
                operations: vec![EditOperation::Crop(crop)],
                hardware_encode: false,
                video_track: None,
            })
            .expect("pixel crop export");
            let exported = crate::decode_image(&target).expect("decode cropped image");
            assert_eq!(exported.dimensions(), (crop.width, crop.height));
            for y in 0..crop.height {
                for x in 0..crop.width {
                    let index = ((y * crop.width + x) * 4) as usize;
                    assert_eq!(
                        &exported.frames[0].rgba[index..index + 3],
                        &pixels.get_pixel(crop.x + x, crop.y + y).0
                    );
                }
            }
        }
        let target = directory.join("nested.png");
        export_media(&ExportRequest {
            source: source.clone(),
            target: target.clone(),
            kind: MediaKind::Image,
            operations: vec![
                EditOperation::Crop(PixelCrop {
                    x: 1,
                    y: 3,
                    width: 5,
                    height: 3,
                }),
                EditOperation::RotateClockwise,
                EditOperation::Crop(PixelCrop {
                    x: 1,
                    y: 2,
                    width: 1,
                    height: 2,
                }),
            ],
            hardware_encode: false,
            video_track: None,
        })
        .expect("nested crop export");
        let exported = crate::decode_image(&target).expect("decode nested crop");
        assert_eq!(exported.dimensions(), (1, 2));
        assert_eq!(&exported.frames[0].rgba[..3], &pixels.get_pixel(3, 4).0);
        assert_eq!(&exported.frames[0].rgba[4..7], &pixels.get_pixel(4, 4).0);
        assert_eq!(fs::read(&source).expect("source remains"), original);
        fs::remove_dir_all(directory).expect("remove crop fixtures");
    }

    #[test]
    fn cancelling_background_export_keeps_files_and_cleans_staging() {
        use std::sync::{Mutex, mpsc};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-cancel-export-{unique}"));
        fs::create_dir(&directory).expect("fixture directory");
        let source = directory.join("source.png");
        let target = directory.join("target.png");
        RgbImage::from_pixel(40, 30, Rgb([20, 40, 60]))
            .save(&source)
            .expect("source");
        let original = fs::read(&source).expect("source bytes");
        fs::write(&target, b"previous export").expect("target");
        let (tx, rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let resume_rx = Mutex::new(resume_rx);
        let observed = AtomicBool::new(false);
        let job = ExportJob::start(
            ExportRequest {
                source: source.clone(),
                target: target.clone(),
                kind: MediaKind::Image,
                operations: vec![EditOperation::RotateClockwise],
                hardware_encode: false,
                video_track: None,
            },
            move |event| match event {
                ExportEvent::Progress(time)
                    if !time.is_zero() && !observed.swap(true, Ordering::Relaxed) =>
                {
                    tx.send(ExportEvent::Progress(time))
                        .expect("progress receiver");
                    resume_rx
                        .lock()
                        .expect("resume receiver")
                        .recv_timeout(Duration::from_secs(10))
                        .expect("resume progress callback");
                }
                ExportEvent::Finished(_) => {
                    tx.send(event).expect("completion receiver");
                }
                _ => {}
            },
        )
        .expect("start background export");
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)),
            Ok(ExportEvent::Progress(_))
        ));
        job.cancel();
        resume_tx.send(()).expect("resume progress callback");
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(10)),
            Ok(ExportEvent::Finished(Err(ExportError::Cancelled)))
        ));
        drop(job);
        assert_eq!(fs::read(&target).expect("target bytes"), b"previous export");
        assert_eq!(fs::read(&source).expect("source bytes"), original);
        assert_eq!(
            fs::read_dir(&directory).expect("fixture entries").count(),
            2
        );
        fs::remove_dir_all(directory).expect("remove fixture directory");
    }

    #[test]
    fn failed_publish_preserves_existing_target_and_removes_staging() {
        use std::os::windows::fs::OpenOptionsExt;

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("towavue-locked-export-{unique}"));
        fs::create_dir(&directory).expect("fixture directory");
        let target = directory.join("target.png");
        fs::write(&target, b"previous export").expect("target");
        let staging = StagedExport::new(&target).expect("stage output");
        fs::write(&staging.output, b"completed encode").expect("encoded file");
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&target)
            .expect("lock target");
        assert!(matches!(
            staging.publish(&target, &AtomicBool::new(false), None),
            Err(ExportError::Output(_))
        ));
        drop(staging);
        drop(locked);
        assert_eq!(fs::read(&target).expect("target bytes"), b"previous export");
        assert_eq!(
            fs::read_dir(&directory).expect("fixture entries").count(),
            1
        );
        fs::remove_dir_all(directory).expect("remove fixture directory");
    }
}
