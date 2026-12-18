use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    pub const EXTENSIONS: &'static [(Self, &'static [&'static str])] = &[
        (
            Self::Image,
            &[
                "apng", "avif", "bmp", "gif", "ico", "jpeg", "jpg", "png", "tif", "tiff", "webp",
            ],
        ),
        (
            Self::Video,
            &[
                "3gp", "avi", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogv",
                "ts", "webm", "wmv",
            ],
        ),
        (
            Self::Audio,
            &[
                "aac", "aiff", "alac", "flac", "m4a", "mp3", "oga", "ogg", "opus", "wav", "wma",
            ],
        ),
    ];

    pub fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?.to_ascii_lowercase();
        Self::EXTENSIONS.iter().find_map(|(kind, extensions)| {
            extensions.contains(&extension.as_str()).then_some(*kind)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_supported_media_without_case_sensitivity() {
        assert_eq!(
            MediaKind::from_path(Path::new("photo.JPEG")),
            Some(MediaKind::Image)
        );
        for path in ["animation.apng", "ANIMATION.APNG", "icon.ICO"] {
            assert_eq!(
                MediaKind::from_path(Path::new(path)),
                Some(MediaKind::Image)
            );
        }
        assert_eq!(
            MediaKind::from_path(Path::new("movie.MKV")),
            Some(MediaKind::Video)
        );
        assert_eq!(
            MediaKind::from_path(Path::new("track.FLAC")),
            Some(MediaKind::Audio)
        );
        assert_eq!(MediaKind::from_path(Path::new("notes.txt")), None);
    }
}
