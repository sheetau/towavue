//! Windows-specific media, graphics, audio, and Shell integration boundary.

// Private desktops still share the user's physical audio endpoint.
fn silent_verification() -> bool {
    cfg!(debug_assertions)
        && std::env::var_os("TOWAVUE_SILENT_VERIFICATION").is_some_and(|value| value == "1")
}

mod drag_ghost;
mod file_drop_target;
pub use file_drop_target::FileDropTarget;
pub use file_drop_target::clipboard as file_clipboard;
mod tab_cursor;
pub use drag_ghost::DragGhost;
pub use tab_cursor::{DropCursor, TabDragCursor};

mod audio;
mod audio_timestamps;
mod avif_container;
mod avif_failure;
pub use avif_failure::AvifFailure;
#[cfg(feature = "presentation-verification")]
mod burst_verification;
#[cfg(feature = "presentation-verification")]
pub use burst_verification::{
    BurstEvent, burst_enabled, burst_source_id, record_burst, write_burst_trace,
};
mod cancellation;
mod caption;
mod native_ui_error;
pub use native_ui_error::{NativeUiError, native_ui_error_message};
mod clipboard_image_error;
pub use clipboard_image_error::ClipboardImageError;
mod decode;
mod frame_image_failure;
pub use frame_image_failure::FrameImageFailure;
mod diagnostics;
mod dialog;
pub use diagnostics::{Diagnostics, record_diagnostic, start_diagnostics};
mod export;
mod file_details;
mod reference_image;
pub use reference_image::document::{ReferenceLayer, read_reference, write_reference};
pub use reference_image::{ReferenceImage, ReferenceStore};
mod file_operation;
mod io_error_messages;
mod operation_error_messages;
pub use io_error_messages::io_error_message;
mod recovery_detail;
pub use recovery_detail::RecoveryDetail;
mod export_failure;
pub use export_failure::ExportFailure;
mod source_save;
pub use source_save::{
    PreparedSaveAs, PreparedSourceSave, RetainedSource, SaveAsEvent, SaveAsJob, SaveAsRequest,
    SaveAsTarget, SavedAsSource, SavedSource, SourceSaveError, SourceSaveEvent, SourceSaveJob,
    commit_save_as, commit_source_save, prepare_save_as, prepare_source_recreation,
    prepare_source_save,
};
mod file_search;
mod folder_browser;
pub use folder_browser::{BrowserFolder, FolderBrowser, FolderListing};
mod fonts;
mod text_breaks;
pub use text_breaks::{TextBreaks, text_breaks};
mod image;
mod image_clipboard;
mod image_color;
mod image_edit_error;
mod image_edits;
pub use image_edit_error::ImageEditError;
mod image_loader;
mod image_paste;
mod input;
mod latest_task;
mod launch;
mod media_input;
mod subtitles;
pub use subtitles::{
    SubtitleBitmap, SubtitleContent, SubtitleDocument, SubtitleError, SubtitleLayout, SubtitleText,
    read_subtitles,
};
mod media_tools;
pub use media_input::MediaInput;
mod language_preferences;
mod orientation;
mod pinned_cursor;
mod playback;
mod playback_failure;
pub use language_preferences::{LanguagePreferenceError, LanguagePreferences};
pub use playback_failure::PlaybackFailure;
mod view_preferences;
pub use view_preferences::{ViewPreference, ViewPreferences, move_pinned_folder};
mod playback_preferences;
pub use playback_preferences::PlaybackVolumePreferences;
mod pin_preview;
#[cfg(feature = "presentation-verification")]
mod presentation_verification;
pub use pin_preview::{PIN_IMAGES, PinImage, PinLoader, PinStack};
mod preview;
mod preview_loader;
mod project_link;
pub mod update;
#[cfg(feature = "presentation-verification")]
pub use presentation_verification::{
    towavue_original_ready, towavue_original_submitted, towavue_presentation_stage,
};
pub use project_link::ProjectLink;
mod recent;
mod video_resume;
pub use video_resume::{
    VideoResume, VideoResumeError, VideoResumeEvent, VideoResumeHistory, VideoResumeSource,
};
mod renderer;
pub use egui_directx11::set_color_preview;
pub use renderer::startup::{StartupDevice, StartupSurface};
mod selection_outline;
mod shell;
mod taskbar;

pub use taskbar::{
    NativeTaskbar, TaskbarAction, TaskbarEvent, TaskbarIcons, TaskbarProgress, TaskbarTransport,
};

pub use recent::{
    COMMAND_HISTORY_LIMIT, RecentEntry, RecentFailure, RecentFiles, RecentKind, RecentUpdate,
};
mod tempo;
mod watch;
mod waveform;
mod window_activation;
mod window_placement;
mod window_point;
pub use window_placement::{SavedWindowPlacement, WindowPlacementPreferences};

pub use launch::{LaunchRequest, LaunchRole, LaunchServer};
pub use window_activation::{activate_window, alert_modal_window, allow_child_activation};
pub use window_point::{monitor_work_area, unobscured_window_point};

pub use audio::{AudioOutput, AudioOutputError, AudioOutputEvent};
pub use cancellation::Cancellation;
pub use caption::{CaptionAction, CaptionButton, NativeCaption};
pub use decode::{
    AudioChunk, AudioFormat, DecodeError, DecodeOutput, DecodeSummary, FrameStepCache, VideoFrame,
    adjacent_video_frame, edited_video_frame_png, probe_audio_tracks, source_video_frame_png,
};
pub use dialog::{
    AboutEvent, AboutResponse, DeleteConfirmation, DialogError, FileDialogKind, FileOpenChoice,
    FileOpenTarget, PromptButtons, PromptResponse, SavePickerFormats, check_save_picker_target,
    confirm_file_delete, cursor_position_in_window, pick_files_at, pick_path, pick_path_at,
    pick_reference_save, pick_save_as, prepare_save_picker, request_native_save_folder, show_about,
    show_prompt, show_restart_failure,
};
pub use export::{
    AudioChannels, AudioExportOptions, AudioNormalization, ExportDialogRequest, ExportError,
    ExportEvent, ExportJob, ExportOptions, ExportOutcome, ExportOutput, ExportRequest,
    ImageMetadataFormat, LoudnessTarget, MetadataExportOptions, MetadataField, MetadataSourceScope,
    MetadataSourceValue, VideoExportQuality, VideoFrameSnapshot, export_media,
    export_media_with_options, export_media_with_output, export_video_frame, read_export_metadata,
    read_export_metadata_for_track,
};
pub use file_details::{FileDetails, current_local_date};
pub use file_operation::{
    FileOperationAction, FileOperationBatch, FileOperationError, FileOperationOutcome,
    FileOperationSource, FileRecycleReport, inspect_file_operation_source,
    inspect_file_operation_sources, start_file_operation, start_file_recycling,
    start_file_recycling_retaining_source, start_recycling,
};
pub use file_search::{
    FILE_SEARCH_LIMIT, FileSearch, FileSearchFailure, FileSearchRequest, FileSearchResult,
    FileSearchScope, everything_available,
};
pub use fonts::{
    UiFontFallback, UiFontPreparation, UiFonts, japanese_ui_font, ui_font_fallbacks, ui_symbol_font,
};
pub use image::{
    DecodedImage, DecodedImageFrame, ImageDecodeError, decode_image, decode_still,
    supports_color_edit,
};
pub use image_clipboard::{ImageCopyJob, ImageCopyRequest};
pub use image_color::{premultiplied_color_image, premultiplied_rgba_image};
pub use image_edits::{compare_image_edits, compare_rendered_image_edits, render_image_edits};
#[cfg(feature = "render-verification")]
pub use image_loader::verification::{
    ImageDecodeMetrics, ImageLoadMetrics, ImageLoadTrace, ImageLoadTraceEvent, ImageLoadTraceKind,
    Outcome as ImageDecodeOutcome,
};
pub use image_loader::{ImageLoader, LoadedImagePreview, LoadedImages};
pub use image_paste::{ImagePasteJob, PastedImage};
#[cfg(feature = "render-verification")]
pub use input::post_verification_cursor_move;
pub use input::{
    WheelScrollSettings, configure_mouse_input, primary_mouse_down, primary_mouse_release,
    wheel_scroll_settings,
};
pub use latest_task::LatestTask;
pub use orientation::VideoOrientation;
pub use pinned_cursor::PinnedCursor;
pub use playback::{
    DecodePath, PlaybackError, PlaybackEvent, PlaybackMetrics, PlaybackOpener, PlaybackProbe,
    PlaybackSession,
};
pub use preview::{
    CachedImagePreview, MediaPreview, PreviewCache, PreviewError, PreviewImage, VideoPreviewSheet,
    VideoSheetLayout,
};
pub use preview_loader::{PreviewLoader, VISIBLE_PREVIEW_LIMIT};
mod memory_budget;
pub use memory_budget::available_physical_memory;
pub use renderer::{AdapterLuid, FrameRenderer, GraphicsDevice, RenderError, video_edit_geometry};
#[cfg(feature = "render-verification")]
pub use renderer::{VerificationMemory, verification_thread_cpu_time};
pub use selection_outline::{paint_selection_outline, paint_time_selection};
#[cfg(feature = "shell-lifecycle-verification")]
pub use shell::verification::ShellLifetimeTrial;
pub use shell::{
    FolderNavigationFailure, FolderNavigationResult, FolderOrderError, FolderOrderProvider,
    canonical_shell_path, reveal_file, reveal_license_guide, shell_workers_pending,
};
pub use watch::{FolderWatchError, FolderWatcher};
pub use waveform::{source_audio_track_waveform, timeline_audio_track_waveform, timeline_waveform};

use std::path::Path;

/// Decodes a complete media file through the M1 software path.
pub fn decode_file(
    path: &Path,
    emit: impl FnMut(DecodeOutput) -> bool,
) -> Result<DecodeSummary, DecodeError> {
    decode::decode_file(path, emit)
}

/// Console fixtures have no visible parent console to inherit. Suppress their
/// own consoles as well; GUI fixture visibility remains the individual test's job.
#[cfg(test)]
pub(crate) fn hidden_test_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.creation_flags(0x0800_0000);
    command
}
