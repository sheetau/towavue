//! File-system listings that never create a Shell view or request per-item PIDLs.
use super::*;
use std::os::windows::fs::MetadataExt;

#[derive(Eq, PartialEq)]
pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    order: ListingOrder,
    value: Option<u64>,
    name: Vec<u16>,
    extension: Vec<u16>,
}

impl Entry {
    // Reuse the enumeration metadata for both browsing and bounded search.
    pub(crate) fn new(path: PathBuf, metadata: &std::fs::Metadata, order: ListingOrder) -> Self {
        debug_assert_ne!(order.key, OrderKey::Shell);
        let value = match order.key {
            OrderKey::Created => time_bucket(metadata.creation_time(), order.key),
            OrderKey::Modified => time_bucket(metadata.last_write_time(), order.key),
            OrderKey::Accessed => time_bucket(metadata.last_access_time(), order.key),
            OrderKey::Size => Some(metadata.file_size()),
            _ => None,
        };
        let extension = if order.key == OrderKey::Extension {
            wide_null(path.extension().unwrap_or_default())
        } else {
            Vec::new()
        };
        Self {
            order,
            name: wide_null(path.file_name().unwrap_or_default()),
            path,
            value,
            extension,
        }
    }
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        if self.order != other.order {
            return self.order.encode().cmp(&other.order.encode());
        }
        compare(self, other, self.order)
    }
}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn time_bucket(file_time: u64, key: OrderKey) -> Option<u64> {
    // Match the filesystem Shell folder's column comparisons at exact
    // boundaries, including a one-tick difference across a two-second mark.
    const SECOND: u64 = 10_000_000;
    (file_time != 0).then(|| match key {
        OrderKey::Modified => file_time / SECOND,
        OrderKey::Created | OrderKey::Accessed => file_time.div_ceil(2 * SECOND),
        _ => unreachable!("expected a filesystem date"),
    })
}

fn logical(a: &[u16], b: &[u16]) -> Ordering {
    // SAFETY: keys are owned, NUL-terminated file names or extensions.
    unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())).cmp(&0) }
}

fn compare(a: &Entry, b: &Entry, order: ListingOrder) -> Ordering {
    let by_name = || logical(&a.name, &b.name).then_with(|| a.path.cmp(&b.path));
    let primary = match order.key {
        OrderKey::Shell => unreachable!("Shell order must use the Shell worker"),
        OrderKey::Name => by_name(),
        OrderKey::Extension => logical(&a.extension, &b.extension),
        _ => a.value.cmp(&b.value),
    };
    let directed = match order.direction {
        SortDirection::Ascending => primary,
        SortDirection::Descending => primary.reverse(),
    };
    directed.then_with(by_name)
}

pub(super) fn paths(
    folder: &Path,
    order: ListingOrder,
    directories: bool,
    current: &impl Fn() -> bool,
) -> Option<Vec<PathBuf>> {
    if !current() {
        return None;
    }
    let flags = navigation::folder_enum_flags();
    let mut rows = Vec::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        if !current() {
            return None;
        }
        let path = entry.path();
        if !directories && MediaKind::from_path(&path).is_none() {
            continue;
        }
        // Windows DirEntry metadata comes from directory enumeration. Do not
        // open or decode each media file to discover its sort value.
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        let attributes = metadata.file_attributes();
        if directories {
            if !navigation::visible_directory(attributes, flags) {
                continue;
            }
        } else if !navigation::visible_item(attributes, flags)
            || !(metadata.is_file() || (metadata.is_symlink() && path.is_file()))
        {
            continue;
        }
        rows.push(Entry::new(path, &metadata, order));
    }
    if !current() {
        return None;
    }
    rows.sort_unstable();
    current().then(|| rows.into_iter().map(|entry| entry.path).collect())
}

pub(super) fn snapshot(
    folder: &Path,
    generation: u64,
    order: ListingOrder,
    current: &impl Fn() -> bool,
) -> Option<FolderSnapshot> {
    let folder = canonical_shell_path(folder).unwrap_or_else(|_| folder.to_owned());
    let paths = paths(&folder, order, false, current).unwrap_or_default();
    if !current() {
        return None;
    }
    let mut items = Vec::with_capacity(paths.len());
    for path in paths {
        if !current() {
            return None;
        }
        let kind = MediaKind::from_path(&path)?;
        items.push(FolderMediaItem {
            identity: path_identity(&path),
            path,
            kind,
        });
    }
    Some(FolderSnapshot {
        folder_identity: path_identity(&folder),
        folder_path: folder,
        items,
        sort_columns: Vec::new(),
        source: FolderSnapshotSource::Fixed(order),
        generation,
        captured_at: SystemTime::now(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use SortDirection::*;
    use std::fs;

    #[test]
    fn fixed_dates_use_two_second_buckets_natural_ties_and_missing_values() {
        let row = |name: &str, time| Entry {
            order: ListingOrder {
                key: OrderKey::Created,
                direction: Ascending,
            },
            name: wide_null(OsStr::new(name)),
            path: PathBuf::from(name),
            extension: Vec::new(),
            value: time_bucket(time, OrderKey::Created),
        };
        let a = row("item2.jpg", 20_000_001);
        let b = row("item10.jpg", 39_999_999);
        let c = row("item1.jpg", 40_000_001);
        for key in [OrderKey::Created, OrderKey::Accessed] {
            assert_eq!(time_bucket(40_000_000, key), Some(2));
            assert_eq!(time_bucket(40_000_001, key), Some(3));
        }
        assert_eq!(time_bucket(39_999_999, OrderKey::Modified), Some(3));
        assert_eq!(time_bucket(40_000_000, OrderKey::Modified), Some(4));
        let missing = row("none.jpg", 0);
        for direction in [Ascending, Descending] {
            let order = ListingOrder {
                key: OrderKey::Created,
                direction,
            };
            assert_eq!(compare(&a, &b, order), Ordering::Less);
            let expected = if direction == Ascending {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            assert_eq!(compare(&b, &c, order), expected);
            assert_eq!(compare(&missing, &a, order), expected);
        }
    }

    #[test]
    fn independent_orders_restart_unread_work_and_sort_before_directory_limit() {
        let root = super::super::tests::test_directory("fixed");
        fs::create_dir_all(&root).expect("create root");
        for name in ["dir2", "dir10", "dir1"] {
            fs::create_dir(root.join(name)).expect("create folder");
            fs::write(root.join(name).join("inner.png"), []).expect("write inner file");
        }
        for (name, size) in [
            ("item10.png", 5),
            ("item2.png", 5),
            ("a.mp3", 9),
            ("ignore.txt", 1),
        ] {
            fs::write(root.join(name), vec![0; size]).expect("write test file");
        }
        let root = canonical_shell_path(&root).expect("canonical root");
        let media = ListingOrder {
            key: OrderKey::Size,
            direction: Descending,
        };
        let folders = ListingOrder {
            key: OrderKey::Name,
            direction: Descending,
        };
        let provider = FolderOrderProvider::new().expect("start provider");
        provider.set_orders(folders, folders);
        let old = provider.request_refreshed(root.clone());
        let new = provider
            .set_orders(media, folders)
            .expect("repeat pending work");
        assert_ne!(old, new);
        let deadline = Instant::now() + Duration::from_secs(10);
        let snapshot = loop {
            if let Some(done) = provider.take_completed() {
                break done;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        };
        assert_eq!(snapshot.generation, new);
        assert_eq!(snapshot.source, FolderSnapshotSource::Fixed(media));
        assert_eq!(
            snapshot
                .items
                .into_iter()
                .map(|i| i.path)
                .collect::<Vec<_>>(),
            ["a.mp3", "item2.png", "item10.png"].map(|name| root.join(name))
        );
        let mut used_fallback = false;
        let paths = navigation::directories(
            &root,
            &mut None,
            &|| true,
            false,
            &mut used_fallback,
            2,
            folders,
        )
        .expect("fixed folder listing");
        assert_eq!(paths, [root.join("dir10"), root.join("dir2")]);
        assert!(!used_fallback);
        provider.request_navigation(root.clone(), FolderNavigation::FirstChild);
        loop {
            if let Some(done) = provider.take_navigation() {
                assert_eq!(done.target, Ok(root.join("dir10")));
                assert!(!done.used_name_fallback);
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(super::paths(&root, media, false, &|| false).is_none());
        drop(provider);
        fs::remove_dir_all(root).expect("fixture cleanup");
    }
}
