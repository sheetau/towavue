use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::{MediaKind, ReadingSettings};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ShellIdentity(Vec<u8>);

impl ShellIdentity {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PropertyKey {
    pub format_id: u128,
    pub property_id: u32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum SortDirection {
    Ascending,
    Descending,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct SortColumn {
    pub property: PropertyKey,
    pub direction: SortDirection,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum OrderKey {
    Shell,
    Name,
    Created,
    Modified,
    Accessed,
    Size,
    Extension,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ListingOrder {
    pub key: OrderKey,
    pub direction: SortDirection,
}

impl Default for ListingOrder {
    fn default() -> Self {
        Self {
            key: OrderKey::Shell,
            direction: SortDirection::Ascending,
        }
    }
}

impl ListingOrder {
    pub const KEYS: [OrderKey; 7] = [
        OrderKey::Shell,
        OrderKey::Name,
        OrderKey::Created,
        OrderKey::Modified,
        OrderKey::Accessed,
        OrderKey::Size,
        OrderKey::Extension,
    ];

    pub fn valid_for(key: OrderKey, folders: bool) -> bool {
        !folders || !matches!(key, OrderKey::Size | OrderKey::Extension)
    }

    pub fn encode(self) -> u16 {
        let index = Self::KEYS
            .iter()
            .position(|key| *key == self.key)
            .expect("registered key");
        2 * index as u16 + u16::from(self.direction == SortDirection::Descending)
    }

    pub fn decode(value: u16, folders: bool) -> Option<Self> {
        let key = *Self::KEYS.get(usize::from(value / 2))?;
        Self::valid_for(key, folders).then_some(Self {
            key,
            direction: if value.is_multiple_of(2) {
                SortDirection::Ascending
            } else {
                SortDirection::Descending
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FolderSnapshotSource {
    Fixed(ListingOrder),
    LiveExplorerView,
    PersistedShellView,
    NaturalNameFallback,
    DroppedImages,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderMediaItem {
    pub identity: ShellIdentity,
    pub path: PathBuf,
    pub kind: MediaKind,
}

#[derive(Clone, Debug)]
pub struct FolderSnapshot {
    pub folder_identity: ShellIdentity,
    pub folder_path: PathBuf,
    pub items: Vec<FolderMediaItem>,
    pub sort_columns: Vec<SortColumn>,
    pub source: FolderSnapshotSource,
    pub generation: u64,
    pub captured_at: SystemTime,
}

impl FolderSnapshot {
    pub fn is_image_selection(&self) -> bool {
        self.source == FolderSnapshotSource::DroppedImages
    }

    pub fn covers_path(&self, path: &Path) -> bool {
        if self.is_image_selection() {
            self.item_index(path).is_some()
        } else {
            path.parent() == Some(self.folder_path.as_path())
        }
    }

    /// Preserve the removed file's ordinal within its media kind, using the new
    /// authoritative Shell view and clamping at the end. Never return the removed path.
    pub fn replacement_after_removal(
        &self,
        before: &Self,
        removed: &Path,
        kind: MediaKind,
    ) -> Option<PathBuf> {
        let index = before
            .items_of_kind(kind)
            .position(|item| item.path == removed)
            .unwrap_or(0);
        let candidates: Vec<_> = self
            .items_of_kind(kind)
            .filter(|item| item.path != removed)
            .collect();
        candidates
            .get(index.min(candidates.len().saturating_sub(1)))
            .map(|item| item.path.clone())
    }

    pub fn item_index(&self, path: &Path) -> Option<usize> {
        self.items.iter().position(|item| item.path == path)
    }

    pub fn items_of_kind(
        &self,
        kind: MediaKind,
    ) -> impl DoubleEndedIterator<Item = &FolderMediaItem> {
        self.items.iter().filter(move |item| item.kind == kind)
    }

    pub fn match_item(
        &self,
        identity: Option<&ShellIdentity>,
        path: &Path,
    ) -> Option<&FolderMediaItem> {
        identity
            .and_then(|identity| self.items.iter().find(|item| &item.identity == identity))
            .or_else(|| self.items.iter().find(|item| item.path == path))
    }

    pub fn reading_items(
        &self,
        current_path: &Path,
        settings: ReadingSettings,
    ) -> Vec<&FolderMediaItem> {
        let images = self.items_of_kind(MediaKind::Image).collect::<Vec<_>>();
        let Some(current) = images.iter().position(|item| item.path == current_path) else {
            return Vec::new();
        };
        let range = settings.spread(current, images.len());
        let mut selected = images
            .into_iter()
            .skip(range.start)
            .take(range.len())
            .collect::<Vec<_>>();
        if settings.reversed {
            selected.reverse();
        }
        selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleted_item_replacement_uses_shell_kind_order_clamps_and_handles_empty_views() {
        let mut before = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![0]),
            folder_path: "media".into(),
            items: vec![
                item("z.jpg", MediaKind::Image),
                item("clip.mp4", MediaKind::Video),
                item("a.jpg", MediaKind::Image),
                item("m.jpg", MediaKind::Image),
            ],
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::PersistedShellView,
            generation: 1,
            captured_at: SystemTime::UNIX_EPOCH,
        };
        for (removed, expected) in [("z.jpg", "a.jpg"), ("a.jpg", "m.jpg"), ("m.jpg", "a.jpg")] {
            let mut after = before.clone();
            after.items.retain(|item| item.path != Path::new(removed));
            assert_eq!(
                after.replacement_after_removal(&before, Path::new(removed), MediaKind::Image),
                Some(expected.into())
            );
        }
        let mut after = before.clone();
        after.items.retain(|item| item.kind != MediaKind::Image);
        assert_eq!(
            after.replacement_after_removal(&before, Path::new("a.jpg"), MediaKind::Image),
            None
        );
        // Even a lagging Shell view must never select the deleted source again.
        before.items.retain(|item| item.path == Path::new("a.jpg"));
        assert_eq!(
            before.replacement_after_removal(&before, Path::new("a.jpg"), MediaKind::Image),
            None
        );
    }

    #[test]
    fn kind_filters_preserve_shell_view_order() {
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![0]),
            folder_path: PathBuf::from("media"),
            items: vec![
                item("second.mp4", MediaKind::Video),
                item("first.jpg", MediaKind::Image),
                item("third.mkv", MediaKind::Video),
            ],
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::UNIX_EPOCH,
        };

        let videos = snapshot
            .items_of_kind(MediaKind::Video)
            .map(|item| item.path.as_path())
            .collect::<Vec<_>>();

        assert_eq!(videos, [Path::new("second.mp4"), Path::new("third.mkv")]);
    }

    #[test]
    fn shell_identity_remaps_an_item_before_its_old_path() {
        let mut snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![0]),
            folder_path: PathBuf::from("media"),
            items: vec![item("renamed.jpg", MediaKind::Image)],
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 2,
            captured_at: SystemTime::UNIX_EPOCH,
        };
        snapshot.items[0].identity = ShellIdentity::new(vec![42]);

        assert_eq!(
            snapshot
                .match_item(Some(&ShellIdentity::new(vec![42])), Path::new("old.jpg"))
                .map(|item| item.path.as_path()),
            Some(Path::new("renamed.jpg"))
        );
    }

    #[test]
    fn reading_items_follow_shell_order_and_can_reverse_visual_order() {
        let snapshot = FolderSnapshot {
            folder_identity: ShellIdentity::new(vec![0]),
            folder_path: PathBuf::from("media"),
            items: vec![
                item("one.jpg", MediaKind::Image),
                item("clip.mp4", MediaKind::Video),
                item("two.png", MediaKind::Image),
                item("three.webp", MediaKind::Image),
            ],
            sort_columns: Vec::new(),
            source: FolderSnapshotSource::LiveExplorerView,
            generation: 1,
            captured_at: SystemTime::UNIX_EPOCH,
        };

        let paths = snapshot
            .reading_items(
                Path::new("one.jpg"),
                ReadingSettings {
                    reversed: true,
                    ..Default::default()
                },
            )
            .into_iter()
            .map(|item| item.path.as_path())
            .collect::<Vec<_>>();

        assert_eq!(paths, [Path::new("two.png"), Path::new("one.jpg")]);
    }

    fn item(path: &str, kind: MediaKind) -> FolderMediaItem {
        FolderMediaItem {
            identity: ShellIdentity::new(path.as_bytes().to_vec()),
            path: PathBuf::from(path),
            kind,
        }
    }

    #[test]
    fn reading_spreads_follow_shell_order_independently_of_direction() {
        for total in 0..25 {
            let images: Vec<_> = (0..total)
                .map(|index| item(&format!("{}.png", 30 - index), MediaKind::Image))
                .collect();
            let snapshot = FolderSnapshot {
                folder_identity: ShellIdentity::new(vec![]),
                folder_path: "pages".into(),
                items: images
                    .iter()
                    .cloned()
                    .flat_map(|image| [image, item("sound.wav", MediaKind::Audio)])
                    .collect(),
                sort_columns: vec![],
                source: FolderSnapshotSource::LiveExplorerView,
                generation: 1,
                captured_at: SystemTime::UNIX_EPOCH,
            };
            let original = snapshot.items.clone();

            let expected = images.clone();
            assert_eq!(
                snapshot
                    .items_of_kind(MediaKind::Image)
                    .cloned()
                    .collect::<Vec<_>>(),
                expected
            );
            for page_count in 2..=10 {
                for first_page_count in 1..=page_count {
                    for reversed in [false, true] {
                        let settings = ReadingSettings {
                            page_count,
                            first_page_count,
                            reversed,
                            ..Default::default()
                        };
                        let mut start = 0;
                        while start < total {
                            let count = if start == 0 {
                                first_page_count
                            } else {
                                page_count
                            }
                            .min(total - start);
                            let end = start + count;
                            let mut spread = expected[start..end].iter().collect::<Vec<_>>();
                            if reversed {
                                spread.reverse();
                            }
                            for entry in &expected[start..end] {
                                assert_eq!(snapshot.reading_items(&entry.path, settings), spread);
                            }
                            assert_eq!(
                                settings.adjacent_spread(start, total, true),
                                (end < total).then_some(end)
                            );
                            if start > 0 {
                                let previous = settings
                                    .adjacent_spread(start, total, false)
                                    .expect("previous");
                                assert_eq!(
                                    settings.adjacent_spread(previous, total, true),
                                    Some(start)
                                );
                            }
                            start = end;
                        }
                    }
                }
            }

            assert_eq!(
                snapshot.items, original,
                "reading never mutates Shell order"
            );
        }
    }
}

/// Relative folder traversal, independent of in-folder media repeat preferences.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderNavigation {
    Previous,
    Next,
    Parent,
    FirstChild,
}
