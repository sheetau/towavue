mod error;
mod everything;
pub use error::FileSearchFailure;
pub use everything::available as everything_available;

use std::collections::BinaryHeap;
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use towavue_core::{FileQuery, ListingOrder, MediaKind, OrderKey, search_text};

use crate::{Cancellation, LatestTask};

pub const FILE_SEARCH_LIMIT: usize = 1000;
const DEPTH_LIMIT: usize = 128;
const REPARSE_POINT: u32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FileSearchScope {
    RecursiveEntries,
    RecursiveFolders,
    CurrentEntries,
    CurrentFolders,
    Everything,
    EverythingSubtitles,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSearchRequest {
    pub root: PathBuf,
    pub query: String,
    pub scope: FileSearchScope,
}

#[derive(Debug)]
pub struct FileSearchResult {
    pub request: FileSearchRequest,
    pub paths: Vec<PathBuf>,
    pub folders: std::collections::HashSet<PathBuf>,
    pub matches: u64,
    /// Unreadable entries, reparse points, and directories beyond the depth bound.
    pub skipped: u64,
    pub error: Option<FileSearchFailure>,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct CurrentOrders {
    files: ListingOrder,
    folders: ListingOrder,
}

impl CurrentOrders {
    fn for_request(
        request: Option<&FileSearchRequest>,
        files: ListingOrder,
        folders: ListingOrder,
    ) -> Self {
        let scope = request.map(|request| request.scope);
        if !matches!(
            scope,
            Some(FileSearchScope::CurrentEntries | FileSearchScope::CurrentFolders)
        ) {
            return Self::default();
        }
        let mut orders = Self::default();
        if scope == Some(FileSearchScope::CurrentEntries) && files.key != OrderKey::Shell {
            orders.files = files;
        }
        if folders.key != OrderKey::Shell && ListingOrder::valid_for(folders.key, true) {
            orders.folders = folders;
        }
        orders
    }
}

#[derive(Default)]
struct State {
    request: Option<FileSearchRequest>,
    recent: (Vec<PathBuf>, Vec<PathBuf>),
    orders: CurrentOrders,
    revision: u64,
    result: Option<Arc<FileSearchResult>>,
}

/// One cancellable reader per window, with one bounded result slot. No media
/// bytes, Shell ordering, or native window/GPU resources are touched.
pub struct FileSearch {
    worker: LatestTask,
    state: Arc<Mutex<State>>,
    notify: Arc<dyn Fn() + Send + Sync>,
    #[cfg(test)]
    before_publish: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl FileSearch {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> std::io::Result<Self> {
        Ok(Self {
            worker: LatestTask::new("towavue-file-search")?,
            state: Arc::new(Mutex::new(State::default())),
            notify: Arc::new(notify),
            #[cfg(test)]
            before_publish: None,
        })
    }

    pub fn update(&mut self, request: Option<FileSearchRequest>) -> bool {
        self.update_with_orders(request, ListingOrder::default(), ListingOrder::default())
    }

    /// Fixed listing orders break ties only in current-folder results. Shell
    /// order keeps the existing text fallback without opening a Shell view.
    pub fn update_with_orders(
        &mut self,
        request: Option<FileSearchRequest>,
        files: ListingOrder,
        folders: ListingOrder,
    ) -> bool {
        self.update_with_recent(request, files, folders, (&[], &[]))
    }

    /// Check the supplied Open Recent candidates only for blank Everything
    /// pickers. Changes to history invalidate an in-flight lookup too.
    pub fn update_with_recent(
        &mut self,
        request: Option<FileSearchRequest>,
        files: ListingOrder,
        folders: ListingOrder,
        recent: (&[PathBuf], &[PathBuf]),
    ) -> bool {
        let recent = if request.as_ref().is_some_and(|r| {
            r.scope == FileSearchScope::Everything && matches!(r.query.trim(), "" | "folder:")
        }) {
            recent
        } else {
            (&[][..], &[][..])
        };
        let orders = CurrentOrders::for_request(request.as_ref(), files, folders);
        let (revision, history) = {
            let mut state = self.state.lock().expect("file search state");
            if state.request == request
                && state.orders == orders
                && state.recent.0 == recent.0
                && state.recent.1 == recent.1
            {
                return false;
            }
            state.revision = state.revision.wrapping_add(1);
            state.request = request.clone();
            state.orders = orders;
            state.result = None;
            state.recent = (recent.0.to_vec(), recent.1.to_vec());
            (state.revision, state.recent.clone())
        };
        let Some(request) = request else {
            self.worker.clear();
            return true;
        };
        let shared = Arc::clone(&self.state);
        let notify = Arc::clone(&self.notify);
        #[cfg(test)]
        let before_publish = self.before_publish.clone();
        self.worker.submit(move |cancellation| {
            let Some(mut result) = scan_with_orders(request, orders, &cancellation) else {
                return;
            };
            if !history.0.is_empty() || !history.1.is_empty() {
                everything::supplement_recent(&mut result, &history.0, &history.1, &cancellation);
            }
            #[cfg(test)]
            if let Some(hook) = before_publish {
                hook();
            }
            let mut state = shared.lock().expect("file search state");
            // The revision also rejects A -> B -> A completions, and closing
            // invalidates it before cancelling the worker. Notify holds no lock.
            if state.revision != revision || cancellation.is_cancelled() {
                return;
            }
            state.result = Some(Arc::new(result));
            drop(state);
            notify();
        });
        true
    }

    /// The request currently awaiting publication, for delayed foreground progress.
    pub fn pending(&self) -> Option<(u64, FileSearchScope)> {
        let state = self.state.lock().expect("file search state");
        state
            .request
            .as_ref()
            .filter(|_| state.result.is_none())
            .map(|request| (state.revision, request.scope))
    }

    pub fn result(&self) -> Option<Arc<FileSearchResult>> {
        self.completed().map(|(_, result)| result)
    }

    pub fn completed(&self) -> Option<(u64, Arc<FileSearchResult>)> {
        let state = self.state.lock().expect("file search state");
        Some((state.revision, state.result.clone()?))
    }
}

impl Drop for FileSearch {
    fn drop(&mut self) {
        self.update(None);
    }
}

// The heap compares the match score first, then this key, before applying
// the result limit. Sorting only the retained paths can lose the best ties.
#[derive(Eq, PartialEq, Ord, PartialOrd)]
enum RankedPath {
    Text(String, PathBuf),
    Fixed(crate::shell::FixedEntry),
}

impl RankedPath {
    fn into_path(self) -> PathBuf {
        match self {
            Self::Text(_, path) => path,
            Self::Fixed(entry) => entry.path,
        }
    }
}

#[cfg(test)]
fn scan(request: FileSearchRequest, cancellation: &Cancellation) -> Option<FileSearchResult> {
    scan_with_orders(request, CurrentOrders::default(), cancellation)
}

fn scan_with_orders(
    request: FileSearchRequest,
    orders: CurrentOrders,
    cancellation: &Cancellation,
) -> Option<FileSearchResult> {
    let mut result = FileSearchResult {
        request,
        paths: Vec::new(),
        folders: Default::default(),
        matches: 0,
        skipped: 0,
        error: None,
    };
    if cancellation.is_cancelled() {
        return None;
    }
    let scope = result.request.scope;
    if matches!(
        scope,
        FileSearchScope::Everything | FileSearchScope::EverythingSubtitles
    ) {
        if let Err(error) = everything::search(&mut result, cancellation) {
            result.error = Some(error);
        }
        return (!cancellation.is_cancelled()).then_some(result);
    }
    let recursive = matches!(
        scope,
        FileSearchScope::RecursiveEntries | FileSearchScope::RecursiveFolders
    );
    let folders_only = matches!(
        scope,
        FileSearchScope::CurrentFolders | FileSearchScope::RecursiveFolders
    );
    let expression = FileQuery::new(&result.request.query, None);
    if !result.request.root.is_absolute() || recursive && result.request.query.trim().is_empty() {
        result.error = Some(FileSearchFailure::InvalidRequest);
        return Some(result);
    }
    // Invalid/incomplete expressions have no results. Avoid walking
    // a hierarchy that cannot produce any matches while the user is still typing.
    if expression.error().is_some() || expression.uses_gallery_date() {
        return Some(result);
    }
    let root = match fs::read_dir(&result.request.root) {
        Ok(root) => root,
        Err(error) => {
            result.error = Some(FileSearchFailure::Folder(error));
            return (!cancellation.is_cancelled()).then_some(result);
        }
    };
    // Depth-first enumeration retains at most DEPTH_LIMIT native iterators,
    // not an unbounded queue of discovered directories or matching paths.
    let mut stack = vec![root];
    // A directory match must never evict or reorder a media match.
    let mut files = BinaryHeap::new();
    let mut folders = BinaryHeap::new();
    while let Some(entries) = stack.last_mut() {
        if cancellation.is_cancelled() {
            return None;
        }
        let Some(entry) = entries.next() else {
            stack.pop();
            continue;
        };
        let Ok(entry) = entry else {
            result.skipped += 1;
            continue;
        };
        let Ok(metadata) = entry.metadata() else {
            result.skipped += 1;
            continue;
        };
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            result.skipped += 1;
            continue;
        }
        if metadata.is_dir() && recursive {
            if stack.len() >= DEPTH_LIMIT {
                result.skipped += 1;
            } else if let Ok(entries) = fs::read_dir(entry.path()) {
                stack.push(entries);
            } else {
                result.skipped += 1;
            }
        }
        let path = entry.path();
        let (best, order, score) = if metadata.is_dir() {
            (&mut folders, orders.folders, expression.folder_score(&path))
        } else if !folders_only
            && metadata.is_file()
            && (MediaKind::from_path(&path).is_some() || towavue_core::is_reference(&path))
        {
            (&mut files, orders.files, expression.score(&path))
        } else {
            continue;
        };
        let Some(score) = score else {
            continue;
        };
        result.matches += 1;
        let key = if order.key == OrderKey::Shell {
            RankedPath::Text(search_text(&path.to_string_lossy()), path)
        } else {
            RankedPath::Fixed(crate::shell::FixedEntry::new(path, &metadata, order))
        };
        let ranked = (score, key);
        if best.len() < FILE_SEARCH_LIMIT {
            best.push(ranked);
        } else if best.peek().is_some_and(|worst| ranked < *worst) {
            best.pop();
            best.push(ranked);
        }
    }
    if cancellation.is_cancelled() {
        return None;
    }
    result.paths = files
        .into_sorted_vec()
        .into_iter()
        .map(|(_, key)| key.into_path())
        .collect();
    for (_, key) in folders.into_sorted_vec() {
        let path = key.into_path();
        result.folders.insert(path.clone());
        result.paths.push(path);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn current_order_changes_invalidate_only_affected_requests_and_preserve_relevance() {
        use towavue_core::SortDirection::{Ascending, Descending};
        let root = fixture("current-orders");
        for (name, size) in [("pic2.png", 2), ("pic10.png", 7), ("other-pic.png", 10)] {
            fs::write(root.join(name), vec![0; size]).expect("media");
        }
        for name in ["pic2", "pic10"] {
            fs::create_dir(root.join(name)).expect("folder");
        }
        let size = ListingOrder {
            key: OrderKey::Size,
            direction: Descending,
        };
        let name = ListingOrder {
            key: OrderKey::Name,
            direction: Ascending,
        };
        let shell = ListingOrder::default();
        let (tx, rx) = mpsc::channel();
        let mut worker = FileSearch::new(move || {
            let _ = tx.send(());
        })
        .expect("worker");
        let mut request = FileSearchRequest {
            root: root.clone(),
            scope: FileSearchScope::CurrentEntries,
            query: String::new(),
        };
        let check = |worker: &mut FileSearch,
                     request: &FileSearchRequest,
                     files,
                     folders,
                     expected: &[&str]| {
            assert!(worker.update_with_orders(Some(request.clone()), files, folders));
            rx.recv_timeout(Duration::from_secs(5)).expect("published");
            let result = worker.result().expect("completed");
            assert_eq!(
                result.paths,
                expected
                    .iter()
                    .map(|item| root.join(item))
                    .collect::<Vec<_>>()
            );
            assert!(!worker.update_with_orders(Some(request.clone()), files, folders));
        };
        check(
            &mut worker,
            &request,
            size,
            name,
            &["other-pic.png", "pic10.png", "pic2.png", "pic2", "pic10"],
        );
        check(
            &mut worker,
            &request,
            name,
            shell,
            &["other-pic.png", "pic2.png", "pic10.png", "pic10", "pic2"],
        );
        request.query = "pic".into();
        check(
            &mut worker,
            &request,
            size,
            name,
            &["pic10.png", "pic2.png", "other-pic.png", "pic2", "pic10"],
        );
        request.scope = FileSearchScope::CurrentFolders;
        check(&mut worker, &request, size, name, &["pic2", "pic10"]);
        assert!(!worker.update_with_orders(Some(request.clone()), shell, name));
        request.scope = FileSearchScope::RecursiveEntries;
        check(
            &mut worker,
            &request,
            name,
            name,
            &["pic10.png", "pic2.png", "other-pic.png", "pic10", "pic2"],
        );
        assert!(!worker.update(Some(request)));
        drop(worker);
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn current_scopes_list_only_immediate_children_and_allow_empty_queries() {
        let root = fixture("current-scopes");
        let child = root.join("child");
        fs::create_dir(&child).expect("child folder");
        fs::write(root.join("alpha.png"), []).expect("file");
        fs::write(root.join("notes.txt"), []).expect("unsupported file");
        fs::write(child.join("nested.png"), []).expect("nested file");
        for (scope, query, expected) in [
            (
                FileSearchScope::CurrentEntries,
                "",
                vec![root.join("alpha.png"), child.clone()],
            ),
            (FileSearchScope::CurrentFolders, "", vec![child.clone()]),
            (FileSearchScope::CurrentFolders, "ch", vec![child.clone()]),
            (FileSearchScope::RecursiveFolders, "ch", vec![child.clone()]),
            (FileSearchScope::CurrentEntries, "nested", vec![]),
            (
                FileSearchScope::RecursiveEntries,
                "nested",
                vec![child.join("nested.png")],
            ),
        ] {
            let result = scan(
                FileSearchRequest {
                    root: root.clone(),
                    query: query.into(),
                    scope,
                },
                &Cancellation::default(),
            )
            .expect("scan");
            assert!(result.error.is_none());
            assert_eq!(result.paths, expected);
            assert_eq!(
                result.folders.contains(&child),
                result.paths.contains(&child)
            );
        }
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn file_expressions_apply_to_current_and_recursive_scans_with_full_folder_context() {
        let root = fixture("expressions");
        let child = root.join("child");
        fs::create_dir(&child).expect("child");
        for name in ["alpha cat.png", "alpha dog.mp4", "beta.wav"] {
            fs::write(root.join(name), []).expect("owned file");
        }
        fs::write(child.join("nested.png"), []).expect("owned nested file");
        for (scope, query, expected) in [
            (
                FileSearchScope::CurrentEntries,
                "alpha image:|video:".into(),
                vec![root.join("alpha cat.png"), root.join("alpha dog.mp4")],
            ),
            (
                FileSearchScope::CurrentEntries,
                "!<alpha image:>".into(),
                vec![
                    root.join("alpha dog.mp4"),
                    root.join("beta.wav"),
                    child.clone(),
                ],
            ),
            (
                FileSearchScope::CurrentEntries,
                format!("folder:\"{}\" ext:png", root.display()),
                vec![root.join("alpha cat.png")],
            ),
            (
                FileSearchScope::RecursiveEntries,
                "folder:child *.png".into(),
                vec![child.join("nested.png")],
            ),
            (
                FileSearchScope::CurrentEntries,
                "\"alpha cat\"".into(),
                vec![root.join("alpha cat.png")],
            ),
            (FileSearchScope::RecursiveEntries, "ext:".into(), vec![]),
        ] {
            let result = scan(
                FileSearchRequest {
                    root: root.clone(),
                    query: query.clone(),
                    scope,
                },
                &Cancellation::default(),
            )
            .expect("scan");
            assert!(result.error.is_none());
            assert_eq!(result.paths, expected, "{query}");
        }
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn late_scans_cannot_publish_after_query_root_round_trip_clear_or_drop() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let root = fixture("late");
        let other = root.join("other");
        fs::create_dir(&other).expect("other root");
        fs::write(root.join("alpha.png"), []).expect("source");
        fs::write(root.join("beta.png"), []).expect("source");
        fs::write(other.join("alpha-other.png"), []).expect("other source");
        for mode in 0..6 {
            let (tx, rx) = mpsc::channel();
            let mut worker = FileSearch::new(move || {
                let _ = tx.send(());
            })
            .expect("worker");
            let (started_tx, started_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release_rx = Mutex::new(release_rx);
            let first = AtomicBool::new(true);
            worker.before_publish = Some(Arc::new(move || {
                if first.swap(false, Ordering::Relaxed) {
                    started_tx.send(()).expect("scan finished");
                    release_rx
                        .lock()
                        .expect("release receiver")
                        .recv_timeout(Duration::from_secs(5))
                        .expect("release scan");
                }
            }));
            let original = FileSearchRequest {
                scope: FileSearchScope::RecursiveEntries,
                root: root.clone(),
                query: "alpha".into(),
            };
            worker.update(Some(original.clone()));
            started_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("paused before publication");
            let first_revision = worker.pending().expect("unpublished request").0;
            let expected = match mode {
                5 => Some(FileSearchRequest {
                    root: root.clone(),
                    query: "alpha".into(),
                    scope: FileSearchScope::CurrentFolders,
                }),
                0 => Some(FileSearchRequest {
                    scope: FileSearchScope::RecursiveEntries,
                    root: root.clone(),
                    query: "beta".into(),
                }),
                1 => Some(FileSearchRequest {
                    scope: FileSearchScope::RecursiveEntries,
                    root: other.clone(),
                    query: "alpha".into(),
                }),
                2 => {
                    worker.update(Some(FileSearchRequest {
                        scope: FileSearchScope::RecursiveEntries,
                        root: other.clone(),
                        query: "beta".into(),
                    }));
                    fs::write(root.join("alpha-new.png"), [])
                        .expect("new result after the old scan");
                    Some(original)
                }
                _ => None,
            };
            if mode == 4 {
                drop(worker);
                release_tx.send(()).expect("finish after drop");
                assert_eq!(
                    rx.recv_timeout(Duration::from_secs(5)),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                );
                continue;
            }
            worker.update(expected.clone());
            assert_eq!(
                worker.pending().map(|(revision, scope)| {
                    assert_ne!(revision, first_revision);
                    scope
                }),
                expected.as_ref().map(|request| request.scope)
            );
            assert!(worker.result().is_none());
            release_tx.send(()).expect("finish obsolete scan");
            if let Some(expected) = expected {
                rx.recv_timeout(Duration::from_secs(5))
                    .expect("latest result");
                assert!(worker.pending().is_none());
                let result = worker.result().expect("latest result");
                assert_eq!(result.request, expected);
                if mode == 2 {
                    assert!(result.paths.contains(&root.join("alpha-new.png")));
                }
            } else {
                let (done_tx, done_rx) = mpsc::channel();
                worker.worker.submit(move |_| {
                    done_tx.send(()).expect("drained obsolete task");
                });
                done_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("worker drained");
                assert!(worker.result().is_none());
            }
            assert!(rx.try_recv().is_err(), "obsolete result never notifies");
        }
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    fn fixture(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("towavue-search-{name}-{}", std::process::id()));
        fs::create_dir(&root).expect("unique owned fixture");
        root
    }

    #[test]
    #[ignore = "requires Windows directory symlink creation permission; uses only owned fixtures"]
    fn descendant_reparse_points_do_not_escape_or_cycle_but_explicit_roots_are_allowed() {
        let root = fixture("reparse");
        let inside = root.join("inside");
        let outside = root.join("outside");
        fs::create_dir(&inside).expect("search root");
        fs::create_dir(&outside).expect("outside owned root");
        fs::write(inside.join("image.png"), []).expect("inside file");
        fs::write(outside.join("image-outside.png"), b"unchanged").expect("outside file");
        let escape = inside.join("escape");
        let cycle = inside.join("cycle");
        std::os::windows::fs::symlink_dir(&outside, &escape).expect("create owned escape symlink");
        std::os::windows::fs::symlink_dir(&inside, &cycle).expect("create owned cycle symlink");
        let result = scan(
            FileSearchRequest {
                scope: FileSearchScope::RecursiveEntries,
                root: inside.clone(),
                query: "image".into(),
            },
            &Cancellation::default(),
        )
        .expect("scan");
        assert_eq!(result.paths, [inside.join("image.png")]);
        assert_eq!(result.skipped, 2);
        let explicit = scan(
            FileSearchRequest {
                scope: FileSearchScope::RecursiveEntries,
                root: escape.clone(),
                query: "image".into(),
            },
            &Cancellation::default(),
        )
        .expect("explicit linked root");
        assert_eq!(explicit.paths, [escape.join("image-outside.png")]);
        assert_eq!(
            fs::read(outside.join("image-outside.png")).expect("source preserved"),
            b"unchanged"
        );
        fs::remove_dir(escape).expect("remove owned link, not target");
        fs::remove_dir(cycle).expect("remove owned cycle link");
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn hierarchy_search_ranks_all_matches_with_bounded_storage_and_no_media_reads() {
        let root = fixture("bounded");
        let nested = root.join(".hidden");
        fs::create_dir(&nested).expect("nested folder");
        let best = nested.join("image.png");
        fs::write(&best, "not image bytes").expect("metadata-only matching");
        fs::write(nested.join("image.txt"), []).expect("unsupported file");
        for index in 0..FILE_SEARCH_LIMIT + 10 {
            fs::write(root.join(format!("image-{index:04}.jpg")), []).expect("empty media fixture");
        }
        let directory = root.join("image");
        fs::create_dir(&directory).expect("matching directory");
        let request = FileSearchRequest {
            scope: FileSearchScope::RecursiveEntries,
            root: root.clone(),
            query: "image".into(),
        };
        let mut current = request.clone();
        current.scope = FileSearchScope::CurrentEntries;
        current.query = "ext:jpg".into();
        let descending = ListingOrder {
            key: OrderKey::Name,
            direction: towavue_core::SortDirection::Descending,
        };
        let ordered = scan_with_orders(
            current,
            CurrentOrders {
                files: descending,
                ..Default::default()
            },
            &Cancellation::default(),
        )
        .expect("limited search");
        assert_eq!(ordered.matches, FILE_SEARCH_LIMIT as u64 + 10);
        assert_eq!(ordered.paths.len(), FILE_SEARCH_LIMIT);
        assert_eq!(ordered.paths[0], root.join("image-1009.jpg"));
        assert_eq!(ordered.paths.last(), Some(&root.join("image-0010.jpg")));
        let result = scan(request, &Cancellation::default()).expect("scan");
        assert_eq!(result.matches, FILE_SEARCH_LIMIT as u64 + 12);
        assert_eq!(result.paths.len(), FILE_SEARCH_LIMIT + 1);
        assert_eq!(result.paths.last(), Some(&directory));
        assert!(result.folders.contains(&directory));
        assert_eq!(result.paths[0], best);
        assert_eq!(result.skipped, 0);
        assert!(result.error.is_none());
        assert_eq!(fs::read(&best).expect("source intact"), b"not image bytes");
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn changed_queries_roots_and_close_reject_obsolete_results() {
        let root = fixture("lifecycle");
        fs::write(root.join("alpha.png"), []).expect("fixture");
        let (tx, rx) = mpsc::channel();
        let mut worker = FileSearch::new(move || {
            let _ = tx.send(());
        })
        .expect("worker");
        let request = FileSearchRequest {
            scope: FileSearchScope::RecursiveEntries,
            root: root.clone(),
            query: "alpha".into(),
        };
        assert!(worker.update(Some(request.clone())));
        rx.recv_timeout(Duration::from_secs(5)).expect("completion");
        let first = worker.result().expect("result");
        assert_eq!(first.paths, [root.join("alpha.png")]);
        assert!(
            !worker.update(Some(request.clone())),
            "stable frames never rescan"
        );
        assert!(Arc::ptr_eq(
            &first,
            &worker.result().expect("shared result")
        ));
        let missing = FileSearchRequest {
            scope: FileSearchScope::RecursiveEntries,
            root: root.join("missing"),
            query: "alpha".into(),
        };
        worker.update(Some(missing));
        rx.recv_timeout(Duration::from_secs(5))
            .expect("missing folder completion");
        let result = worker.result().expect("error result");
        let error = result.error.as_ref().expect("folder failure");
        let FileSearchFailure::Folder(native) = error else {
            panic!("typed I/O failure")
        };
        assert_eq!(native.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(
            error.to_string(),
            format!("Cannot search this folder: {native}")
        );
        assert_eq!(
            error.message(towavue_core::localization::Language::Japanese),
            format!("このフォルダーを検索できません: {native}")
        );
        let invalid = scan(
            FileSearchRequest {
                scope: FileSearchScope::RecursiveEntries,
                root: PathBuf::from("relative"),
                query: "image".into(),
            },
            &Cancellation::default(),
        )
        .expect("invalid request result");
        assert_eq!(
            invalid
                .error
                .expect("request refusal")
                .message(towavue_core::localization::Language::Japanese),
            "検索にはフォルダーの絶対パスと空でない検索語が必要です"
        );
        worker.update(None);
        assert!(worker.result().is_none());
        let cancellation = Cancellation::default();
        cancellation.cancel();
        assert!(scan(request, &cancellation).is_none());
        drop(worker);
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }
}
