//! Everything's published IPC2 Unicode query/list wire format (Everything_IPC.h).
use super::*;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("towavue-everything-reply");
const MATCH_PATH: u32 = 0x00000004;
const FULL_PATH: u32 = 4;
static NEXT_REPLY: AtomicU32 = AtomicU32::new(1);

fn server() -> Option<HWND> {
    // SAFETY: both class names are static, null-terminated UTF-16.
    unsafe {
        FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), None)
            .or_else(|_| FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"), None))
            .ok()
    }
}

pub fn available() -> bool {
    server().is_some()
}

struct Reply {
    cookie: u32,
    bytes: Option<Vec<u8>>,
}
struct Receiver(HWND);
impl Drop for Receiver {
    fn drop(&mut self) {
        // SAFETY: created and dropped on the search worker before its Reply goes out of scope.
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

unsafe extern "system" fn receive(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the worker owns this message-only HWND and its Reply for the entire
    // callback lifetime. WM_COPYDATA bytes are valid only during the synchronous call.
    unsafe {
        if msg == WM_COPYDATA && lp.0 != 0 {
            let reply = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Reply;
            let data = &*(lp.0 as *const COPYDATASTRUCT);
            if !reply.is_null()
                && data.dwData == (*reply).cookie as usize
                && !data.lpData.is_null()
                && (20..=64 * 1024 * 1024).contains(&data.cbData)
            {
                (*reply).bytes = Some(
                    std::slice::from_raw_parts(data.lpData.cast(), data.cbData as usize).to_vec(),
                );
                return LRESULT(1);
            }
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

pub(super) fn search(
    result: &mut FileSearchResult,
    cancellation: &Cancellation,
) -> Result<(), FileSearchFailure> {
    let unavailable = || FileSearchFailure::Everything;
    let server = server().ok_or_else(unavailable)?;
    let mut query = if result.request.scope == FileSearchScope::EverythingSubtitles {
        format!("file: ext:{}", towavue_core::SUBTITLE_EXTENSIONS.join(";"))
    } else {
        let extensions = MediaKind::EXTENSIONS
            .iter()
            .flat_map(|(_, ext)| ext.iter().copied())
            .collect::<Vec<_>>()
            .join(";");
        format!("<folder:|ext:{extensions};ref>")
    };
    if !result.request.query.trim().is_empty() {
        query.push_str(&format!(" <{}>", result.request.query.trim()));
    }
    if query.contains('\0') || query.encode_utf16().count() > 32_767 {
        return Err(FileSearchFailure::InvalidRequest);
    }
    let mut reply = Reply {
        cookie: NEXT_REPLY.fetch_add(1, Ordering::Relaxed),
        bytes: None,
    };
    // SAFETY: each request owns a reply HWND on this worker. Only synchronous
    // WM_COPYDATA crosses processes. No pointer is embedded in the IPC2 payload.
    unsafe {
        let instance = GetModuleHandleW(None).map_err(|_| unavailable())?.into();
        let class = WNDCLASSW {
            lpfnWndProc: Some(receive),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(unavailable());
        }
        let hwnd = Receiver(
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                None,
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance),
                None,
            )
            .map_err(|_| unavailable())?,
        );
        SetWindowLongPtrW(hwnd.0, GWLP_USERDATA, (&raw mut reply) as isize);
        let mut bytes: Vec<u8> = [
            hwnd.0.0 as usize as u32,
            reply.cookie,
            MATCH_PATH,
            0,
            FILE_SEARCH_LIMIT as u32,
            FULL_PATH,
            1,
        ]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
        bytes.extend(
            query
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes),
        );
        let data = COPYDATASTRUCT {
            dwData: 18,
            cbData: bytes.len() as u32,
            lpData: bytes.as_mut_ptr().cast(),
        };
        let mut accepted = 0;
        if SendMessageTimeoutW(
            server,
            WM_COPYDATA,
            WPARAM(hwnd.0.0 as usize),
            LPARAM((&raw const data) as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut accepted),
        )
        .0 == 0
            || accepted == 0
        {
            return Err(unavailable());
        }
        let limit = Instant::now() + Duration::from_secs(3);
        while !cancellation.is_cancelled() && Instant::now() < limit {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(hwnd.0), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            if let Some(bytes) = reply.bytes.take() {
                return parse(&bytes, result).ok_or_else(unavailable);
            }
            let _ = MsgWaitForMultipleObjectsEx(None, 25, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
        }
    }
    Err(unavailable())
}

// An unfiltered name-ordered page rarely contains the latest files.
// Ask the same index about the missing menu paths in one bounded lookup.
// Never publish a history-only path or turn a failed supplement into an
// error on the original page.
pub(super) fn supplement_recent(
    result: &mut FileSearchResult,
    files: &[PathBuf],
    folders: &[PathBuf],
    cancellation: &Cancellation,
) {
    if result.error.is_some()
        || result.matches <= result.paths.len() as u64
        || cancellation.is_cancelled()
    {
        return;
    }
    let mut page = FileSearchResult {
        request: result.request.clone(),
        paths: Vec::new(),
        folders: Default::default(),
        matches: 0,
        skipped: 0,
        error: None,
    };
    merge_recent(result, files, folders, |query| {
        page.request.query = query;
        search(&mut page, cancellation).ok()?;
        Some(page)
    });
}

fn merge_recent(
    result: &mut FileSearchResult,
    files: &[PathBuf],
    folders: &[PathBuf],
    lookup: impl FnOnce(String) -> Option<FileSearchResult>,
) {
    use std::collections::HashSet;
    const TARGET: usize = 5;
    let key = |path: &PathBuf| search_text(&path.to_string_lossy());
    let mut existing = HashSet::new();
    let mut missing = Vec::new();
    let mut seen = HashSet::new();
    // Interleave the two menu lists by recency rank.
    let page: HashSet<_> = result
        .paths
        .iter()
        .map(|p| (key(p), result.folders.contains(p)))
        .collect();
    for i in 0..files.len().max(folders.len()) {
        for (path, folder) in [(files.get(i), false), (folders.get(i), true)] {
            let Some(path) = path else { continue };
            let Some(name) = path.to_str().filter(|s| !s.contains(['"', '|', '\0'])) else {
                continue;
            };
            let id = (key(path), folder);
            if !path.is_absolute() || !seen.insert(id.clone()) {
                continue;
            }
            if page.contains(&id) {
                existing.insert(id);
            } else {
                missing.push((id, name));
            }
        }
    }
    if existing.len() >= TARGET || missing.is_empty() {
        return;
    }
    let names = missing
        .iter()
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join("|");
    let Some(mut reply) = lookup(format!("filelist:\"{names}\"")) else {
        return;
    };
    let hits: HashSet<_> = reply
        .paths
        .iter()
        .map(|p| (key(p), reply.folders.contains(p)))
        .collect();
    let mut wanted: HashSet<_> = missing
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| hits.contains(id))
        .take(TARGET - existing.len())
        .collect();
    if wanted.is_empty() {
        return;
    }
    // Displace only non-history rows at the tail, keeping the global count
    // and the page limit. The palette partitions the combined page once.
    let mut remove = (result.paths.len() + wanted.len()).saturating_sub(FILE_SEARCH_LIMIT);
    for i in (0..result.paths.len()).rev() {
        if remove == 0 {
            break;
        }
        let path = &result.paths[i];
        if !existing.contains(&(key(path), result.folders.contains(path))) {
            result.folders.remove(path);
            result.paths.remove(i);
            remove -= 1;
        }
    }
    for path in reply.paths.drain(..) {
        let folder = reply.folders.contains(&path);
        if wanted.remove(&(key(&path), folder)) {
            if folder {
                result.folders.insert(path.clone());
            }
            result.paths.push(path);
        }
    }
}

fn parse(bytes: &[u8], result: &mut FileSearchResult) -> Option<()> {
    let word = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
        ))
    };
    let count = word(4)? as usize;
    if count > FILE_SEARCH_LIMIT || word(12)? != FULL_PATH || bytes.len() < 20 + count * 8 {
        return None;
    }
    let mut paths = Vec::with_capacity(count);
    let mut folders = std::collections::HashSet::new();
    for index in 0..count {
        let flags = word(20 + index * 8)?;
        let offset = word(24 + index * 8)? as usize;
        let length = word(offset)? as usize;
        if offset < 20 + count * 8 || length > 32767 {
            return None;
        }
        let start = offset + 4;
        let data = bytes.get(start..start + length * 2)?;
        let units = data
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        let path = PathBuf::from(OsString::from_wide(&units));
        if !path.is_absolute() {
            continue;
        }
        if result.request.scope == FileSearchScope::EverythingSubtitles {
            if flags & 7 != 0 || !towavue_core::is_external_subtitle(&path) {
                continue;
            }
        } else if flags & 7 != 0 {
            folders.insert(path.clone());
        } else if MediaKind::from_path(&path).is_none() && !towavue_core::is_reference(&path) {
            continue;
        }
        paths.push(path);
    }
    result.matches = word(0)?.into();
    result.paths = paths;
    result.folders = folders;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page(paths: Vec<PathBuf>, folders: &[PathBuf]) -> FileSearchResult {
        FileSearchResult {
            request: FileSearchRequest {
                root: PathBuf::new(),
                scope: FileSearchScope::Everything,
                query: String::new(),
            },
            paths,
            folders: folders.iter().cloned().collect(),
            matches: 50_000,
            skipped: 0,
            error: None,
        }
    }

    #[test]
    fn blank_page_supplements_only_confirmed_menu_hits_up_to_five() {
        let paths: Vec<_> = (0..FILE_SEARCH_LIMIT)
            .map(|i| PathBuf::from(format!("C:/index/{i}.png")))
            .collect();
        let last = paths[FILE_SEARCH_LIMIT - 1].clone();
        let files = [
            last.clone(),
            PathBuf::from("C:/other/abc.png"),
            PathBuf::from("C:/missing.png"),
        ];
        let folders =
            ["C:/recent", "C:/moved", "C:/album", "C:/later", "C:/old"].map(PathBuf::from);
        let mut main = page(paths, &[]);
        merge_recent(&mut main, &files, &folders, |query| {
            assert!(query.starts_with("filelist:\""));
            assert!(!query.contains("index/"));
            let mut hits = folders.to_vec();
            hits.push(files[1].clone());
            hits.push(PathBuf::from("C:/extra.png"));
            hits.push(files[2].clone());
            let mut directories = folders.to_vec();
            directories.push(files[2].clone()); // same name, wrong kind
            Some(page(hits, &directories))
        });
        assert_eq!(main.paths.len(), FILE_SEARCH_LIMIT);
        assert_eq!(main.matches, 50_000);
        assert!(main.paths.contains(&last));
        assert!(main.paths.contains(&files[1]));
        assert!(!main.paths.contains(&files[2]));
        assert!(!main.paths.contains(&PathBuf::from("C:/extra.png")));
        assert_eq!(main.folders, folders[..3].iter().cloned().collect());
        merge_recent(&mut main, &files, &folders, |_| panic!("already five hits"));
        let before = main.paths.clone();
        merge_recent(&mut main, &[], &folders, |_| None);
        assert_eq!(main.paths, before);
    }

    #[test]
    #[ignore = "requires a running Everything index on this desktop"]
    fn live_blank_recent_lookup() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/images/towavue-product-preview.png")
            .canonicalize()
            .expect("tracked product image");
        let file = PathBuf::from(file.to_string_lossy().trim_start_matches(r"\\?\"));
        let folder = file.parent().expect("image directory").to_owned();
        let mut main = page(Vec::new(), &[]);
        supplement_recent(
            &mut main,
            std::slice::from_ref(&file),
            std::slice::from_ref(&folder),
            &Cancellation::default(),
        );
        assert!(main.paths.contains(&file));
        assert!(main.folders.contains(&folder));
    }

    #[test]
    #[ignore = "requires a running Everything index on this desktop"]
    fn live_index() {
        // This tracked PNG has the directory and filename terms in distinct components.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/images/towavue-product-preview.png")
            .canonicalize()
            .expect("tracked product image");
        let result = scan(
            FileSearchRequest {
                root: PathBuf::new(),
                query: "docs towavue-product-preview ext:png".into(),
                scope: FileSearchScope::Everything,
            },
            &Cancellation::default(),
        )
        .expect("index reply");
        assert!(
            result
                .paths
                .iter()
                .any(|found| found.canonicalize().ok().as_ref() == Some(&path)),
            "parent and filename terms must match together"
        );
        for (query, folders) in [("folder:", true), ("file: ext:png", false)] {
            let result = scan(
                FileSearchRequest {
                    root: PathBuf::new(),
                    query: query.into(),
                    scope: FileSearchScope::Everything,
                },
                &Cancellation::default(),
            )
            .expect("completed index search");
            assert!(result.error.is_none(), "{:?}", result.error);
            assert!(!result.paths.is_empty() && result.matches >= result.paths.len() as u64);
            assert!(
                result
                    .paths
                    .iter()
                    .all(|p| result.folders.contains(p) == folders)
            );
        }

        // A media file and a supported subtitle share the same indexed stem.
        let stem = format!("towavue-index-subtitle-{}", std::process::id());
        let root = std::env::temp_dir().join(&stem);
        std::fs::create_dir(&root).expect("owned index fixture");
        let subtitle = root.join("captions.SRT");
        let media = root.join("captions.png");
        std::fs::write(&subtitle, b"").expect("subtitle fixture");
        std::fs::write(&media, b"").expect("media fixture");
        let deadline = Instant::now() + Duration::from_secs(10);
        let result = loop {
            let reply = scan(
                FileSearchRequest {
                    root: PathBuf::new(),
                    query: stem.clone(),
                    scope: FileSearchScope::EverythingSubtitles,
                },
                &Cancellation::default(),
            )
            .expect("subtitle index reply");
            if !reply.paths.is_empty() || reply.error.is_some() || Instant::now() >= deadline {
                break reply;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        std::fs::remove_file(&media).expect("remove fixture media");
        std::fs::remove_file(&subtitle).expect("remove fixture subtitle");
        std::fs::remove_dir(&root).expect("remove fixture folder");
        assert!(result.error.is_none(), "{:?}", result.error);
        assert_eq!(result.paths, [subtitle]);
        assert!(result.folders.is_empty());
    }
}
