//! Platform-independent state and interface definitions for towavue.

#![forbid(unsafe_code)]

mod audio_queue;
mod audio_tracks;
mod commands;
mod crop;
mod edit;
mod file_query;
mod file_search;
mod image;
pub mod localization;
mod media;
mod navigation;
pub mod release;
mod rotation_sequence;
mod subtitles;
mod tabs;
mod timeline;
mod video_resize;
mod video_rotation;
mod video_tracks;
pub use video_tracks::{VideoTrack, VideoTrackCatalog, VideoTrackId};

use std::fmt;
use std::time::Duration;

pub use audio_queue::{AudioQueue, RepeatMode};
pub use audio_tracks::{
    AudioTrack, AudioTrackCatalog, AudioTrackId, AudioTrackOutput, AudioTrackRetention,
    AudioTrackSelection, AudioTrackTarget,
};
pub use commands::{
    CommandContext, CommandDefinition, CommandId, Key, KeySequence, KeyStroke, Modifiers,
    ShortcutBindings, ShortcutMatch, command_definitions,
};
pub use crop::PixelCrop;
pub use edit::{
    EditHistory, EditOperation, EditState, ImageColor, ImageResize, ImageRotation, PlaybackRange,
    ResampleFilter,
};
pub use file_query::{FileQuery, FileQueryError, SearchDate};
pub use file_search::{file_search_score, search_text, search_text_score};
pub use image::{
    ImageViewState, ReadingAxis, ReadingSettings, UnitPoint, UnitRect, ZoomMode, fit_scale,
};
pub use media::MediaKind;
pub use navigation::{
    FolderMediaItem, FolderNavigation, FolderSnapshot, FolderSnapshotSource, ListingOrder,
    OrderKey, PropertyKey, ShellIdentity, SortColumn, SortDirection,
};
pub use rotation_sequence::compose_rotations;
pub use subtitles::{
    SUBTITLE_EXTENSIONS, SubtitleCue, SubtitleDelay, SubtitleTimeline, SubtitleTrack,
    SubtitleTrackId, is_external_subtitle,
};
pub use tabs::{Tab, TabId, TabSet, TabTarget, is_reference};
pub use timeline::{EditTimeline, TimeRange, TimelineEdit, TimelineSpan};
pub use video_resize::VideoResize;
pub use video_rotation::VideoRotation;

/// Maximum linear level of each listening/master control or relative gain operation.
/// Timeline gains can accumulate beyond this level through repeated operations.
pub const MAX_VOLUME: f32 = 2.0;
/// Listening gain is independent of the editable/exported gain.
pub const MAX_PLAYBACK_VOLUME: f32 = 1.0;

/// A signed media timestamp stored as nanoseconds.
#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub struct MediaTime(i64);

impl MediaTime {
    /// The zero timestamp.
    pub const ZERO: Self = Self(0);

    /// Creates a timestamp from nanoseconds.
    pub const fn from_nanoseconds(value: i64) -> Self {
        Self(value)
    }

    /// Returns the timestamp in nanoseconds.
    pub const fn as_nanoseconds(self) -> i64 {
        self.0
    }

    /// Returns the timestamp in seconds for presentation timing.
    pub fn as_seconds_f64(self) -> f64 {
        self.0 as f64 / 1_000_000_000.0
    }

    pub fn saturating_add(self, duration: Duration) -> Self {
        let nanoseconds = duration.as_nanos().min(i64::MAX as u128) as i64;
        Self(self.0.saturating_add(nanoseconds))
    }

    pub fn saturating_sub(self, duration: Duration) -> Self {
        let nanoseconds = duration.as_nanos().min(i64::MAX as u128) as i64;
        Self(self.0.saturating_sub(nanoseconds))
    }
}

impl fmt::Display for MediaTime {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:.3}s", self.as_seconds_f64())
    }
}

/// The user-visible lifecycle of the single M1 playback session.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum PlaybackState {
    #[default]
    Loading,
    Playing,
    Paused,
    Ended,
    Faulted,
}

impl PlaybackState {
    pub fn after_play_pause(self) -> Option<Self> {
        match self {
            Self::Playing => Some(Self::Paused),
            Self::Paused | Self::Ended => Some(Self::Playing),
            Self::Loading | Self::Faulted => None,
        }
    }
}

/// Identifies results belonging to one open or seek transaction.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PlaybackGeneration(u64);

impl PlaybackGeneration {
    pub const INITIAL: Self = Self(0);

    pub const fn value(self) -> u64 {
        self.0
    }

    pub const fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{MediaTime, PlaybackGeneration, PlaybackState};

    #[test]
    fn play_restarts_ended_media_but_does_not_resume_a_fault() {
        assert_eq!(
            PlaybackState::Ended.after_play_pause(),
            Some(PlaybackState::Playing)
        );
        assert_eq!(
            PlaybackState::Paused.after_play_pause(),
            Some(PlaybackState::Playing)
        );
        assert_eq!(
            PlaybackState::Playing.after_play_pause(),
            Some(PlaybackState::Paused)
        );
        assert_eq!(PlaybackState::Faulted.after_play_pause(), None);
        assert_eq!(PlaybackState::Loading.after_play_pause(), None);
    }

    #[test]
    fn media_time_preserves_signed_nanoseconds() {
        let time = MediaTime::from_nanoseconds(-1_250_000_000);

        assert_eq!(time.as_nanoseconds(), -1_250_000_000);
        assert_eq!(time.as_seconds_f64(), -1.25);
        assert_eq!(time.to_string(), "-1.250s");
    }

    #[test]
    fn playback_starts_in_loading_state() {
        assert_eq!(PlaybackState::default(), PlaybackState::Loading);
    }

    #[test]
    fn media_time_arithmetic_saturates() {
        assert_eq!(
            MediaTime::from_nanoseconds(i64::MAX - 1)
                .saturating_add(Duration::from_nanos(2))
                .as_nanoseconds(),
            i64::MAX
        );
        assert_eq!(
            MediaTime::ZERO
                .saturating_sub(Duration::from_secs(5))
                .as_nanoseconds(),
            -5_000_000_000
        );
    }

    #[test]
    fn playback_generation_advances_with_wrapping_identity() {
        let generation = PlaybackGeneration::INITIAL.next();

        assert_eq!(generation.value(), 1);
        assert_ne!(generation, PlaybackGeneration::INITIAL);
    }
}
