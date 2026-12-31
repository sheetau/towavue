pub(crate) use navigation::has_visible_children;
use std::cmp::Ordering;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use thiserror::Error;
use towavue_core::{
    FolderMediaItem, FolderNavigation, FolderSnapshot, FolderSnapshotSource, ListingOrder,
    MediaKind, OrderKey, PropertyKey, ShellIdentity, SortColumn, SortDirection,
};
use windows::Win32::Foundation::{HANDLE, HWND, PROPERTYKEY, RECT, WAIT_FAILED};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, DISPATCH_FLAGS, DISPPARAMS, EXCEPINFO,
    IConnectionPoint, IConnectionPointContainer, IDispatch, IDispatch_Impl, IServiceProvider,
    ITypeInfo,
};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DISPID_FILELISTENUMDONE, DISPID_SORTDONE, DShellFolderViewEvents, DShellFolderViewEvents_Impl,
    EBO_NOBORDER, EBO_NOPERSISTVIEWSTATE, EBO_NOTRAVELLOG, ExplorerBrowser, FWF_NOBROWSERVIEWSTATE,
    IExplorerBrowser, IExplorerBrowserEvents, IExplorerBrowserEvents_Impl, IFolderView2,
    IPersistFolder2, IShellBrowser, IShellItem, IShellItemArray, IShellView, IShellWindows,
    IWebBrowserApp, SBSP_ABSOLUTE, SHCreateItemFromIDList, SHGetIDListFromObject,
    SHOpenFolderAndSelectItems, SHParseDisplayName, SID_STopLevelBrowser, SIGDN_FILESYSPATH,
    SORT_ASCENDING, SORT_DESCENDING, SORTCOLUMN, SVGIO_ALLVIEW, SVGIO_FLAG_VIEWORDER, ShellWindows,
    StrCmpLogicalW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::{Interface, PCWSTR, w};

mod fixed;
pub(crate) use fixed::Entry as FixedEntry;
mod navigation;
pub use navigation::{FolderNavigationFailure, FolderNavigationResult};
mod refresh;
mod retry;
pub(crate) use refresh::notify_published_file;
mod shutdown;
pub use shutdown::shell_workers_pending;
pub(crate) use shutdown::spawn as spawn_worker;

#[cfg(feature = "shell-lifecycle-verification")]
pub(crate) mod verification;

#[cfg(test)]
#[path = "shell/tests/enumeration_tests.rs"]
mod enumeration_tests;

#[derive(Debug, Error)]
pub enum FolderOrderError {
    #[error("the Shell worker stopped")]
    WorkerStopped,
    #[error("the Shell worker did not return a snapshot")]
    ResponseLost,
}

/// Reveals the packaged guide in Explorer; no HTML, archive or browser is launched.
pub fn reveal_license_guide(
    notify: impl FnOnce(std::io::Result<PathBuf>) + Send + 'static,
) -> std::io::Result<()> {
    reveal_path(|| license_guide(&std::env::current_exe()?), notify)
}

/// Selects a path in Explorer without executing it or interpreting command-line syntax.
pub fn reveal_file(
    path: PathBuf,
    notify: impl FnOnce(std::io::Result<PathBuf>) + Send + 'static,
) -> std::io::Result<()> {
    reveal_path(move || canonical_shell_path(&path), notify)
}

fn reveal_path(
    resolve: impl FnOnce() -> std::io::Result<PathBuf> + Send + 'static,
    notify: impl FnOnce(std::io::Result<PathBuf>) + Send + 'static,
) -> std::io::Result<()> {
    shutdown::spawn("towavue-reveal-sta", move || {
        let result = (|| {
            let guide = resolve()?;
            // SAFETY: this fresh worker owns its STA. All PIDLs are created, borrowed and
            // dropped on this thread before balancing initialization; none crosses to app.
            unsafe { OleInitialize(None) }.map_err(std::io::Error::other)?;
            let result = (|| {
                let pidl = parse_path(&guide).ok_or_else(|| {
                    std::io::Error::other(crate::RecoveryDetail::from(
                        towavue_core::localization::Text::ShellSelectedPath,
                    ))
                })?;
                // SAFETY: the owned absolute PIDL stays live through the call. A zero item
                // count selects this file in its parent; it does not execute the file.
                unsafe { SHOpenFolderAndSelectItems(pidl.as_ptr(), None, 0) }
                    .map_err(std::io::Error::other)?;
                Ok(guide)
            })();
            // SAFETY: balances this worker's successful initialization after PIDL drop.
            unsafe { OleUninitialize() };
            result
        })();
        notify(result);
    })?;
    Ok(())
}

fn license_guide(executable: &Path) -> std::io::Result<PathBuf> {
    let directory = executable
        .parent()
        .filter(|_| executable.is_absolute())
        .ok_or_else(|| {
            std::io::Error::other(crate::RecoveryDetail::from(
                towavue_core::localization::Text::ShellApplicationDirectory,
            ))
        })?;
    let guide = directory.join("licenses").join("START-HERE.html");
    if !guide.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            crate::io_error_messages::PathReason::MissingLicenseGuide(guide),
        ));
    }
    canonical_shell_path(&guide)
}

#[derive(Clone)]
struct Request {
    folder: PathBuf,
    refresh: bool,
    navigation: Option<FolderNavigation>,
    browser: bool,
    generation: u64,
    reply: Option<mpsc::Sender<FolderSnapshot>>,
}

enum Completion {
    Snapshot(FolderSnapshot),
    Navigation(FolderNavigationResult),
    Browser(crate::folder_browser::FolderListing),
}

struct PropertyRequest {
    files: Vec<PathBuf>,
    failed: Box<dyn FnOnce() + Send>,
}

#[derive(Default)]
struct Mailbox {
    properties: std::collections::VecDeque<PropertyRequest>,
    generation: u64,
    pending: Option<Request>,
    outstanding: Option<Request>,
    media_order: ListingOrder,
    folder_order: ListingOrder,
    refresh_folder: Option<PathBuf>,
    completed: Option<Completion>,
    closed: bool,
}

pub(crate) struct ShellWake(OwnedHandle);

impl ShellWake {
    pub(crate) fn new() -> Result<Self, FolderOrderError> {
        // SAFETY: unnamed auto-reset event, with no borrowed security/name data. Transfer
        // its sole ownership to OwnedHandle; shared worker state keeps it live through waits.
        let handle = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|_| FolderOrderError::WorkerStopped)?;
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    pub(crate) fn signal(&self) {
        // SAFETY: the borrowed event remains live; signaling is thread-safe and carries no data.
        unsafe { SetEvent(HANDLE(self.0.as_raw_handle())).expect("signal Shell worker") };
    }

    pub(crate) fn wait(&self) {
        // SAFETY: this worker retains the event for the entire wait. No mailbox lock is held.
        // Wake for queued/sent Windows messages as well as requests; dispatch on the owning STA.
        let result = unsafe {
            MsgWaitForMultipleObjectsEx(
                Some(&[HANDLE(self.0.as_raw_handle())]),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        assert_ne!(result, WAIT_FAILED, "wait for Shell requests or messages");
    }
}

/// The STA owns all Shell objects; requests and results carry only owned domain values.
pub struct FolderOrderProvider {
    shared: Arc<(Mutex<Mailbox>, ShellWake)>,
}

impl FolderOrderProvider {
    pub fn new() -> Result<Self, FolderOrderError> {
        Self::with_notify(|| {})
    }

    pub fn with_notify(notify: impl Fn() + Send + 'static) -> Result<Self, FolderOrderError> {
        let shared = Arc::new((Mutex::new(Mailbox::default()), ShellWake::new()?));
        let worker_shared = Arc::clone(&shared);
        // Count before spawning so verification cannot miss a not-yet-scheduled worker.
        #[cfg(feature = "shell-lifecycle-verification")]
        let lifetime = verification::Worker::new();
        shutdown::spawn("towavue-shell-sta", move || {
            #[cfg(feature = "shell-lifecycle-verification")]
            let _lifetime = lifetime;
            shell_worker(worker_shared, notify);
        })
        .map_err(|_| FolderOrderError::WorkerStopped)?;
        Ok(Self { shared })
    }

    /// Queue separately from replaceable folder enumerations. The Shell can
    /// return from SHMultiFileProperties before it requests the selection
    /// through COM. Its originating STA must still be alive and pumping.
    pub fn show_properties(&self, files: Vec<PathBuf>, failed: impl FnOnce() + Send + 'static) {
        let (mutex, ready) = &*self.shared;
        mutex
            .lock()
            .expect("Shell mailbox")
            .properties
            .push_back(PropertyRequest {
                files,
                failed: Box::new(failed),
            });
        ready.signal();
    }

    pub fn media_order(&self) -> ListingOrder {
        self.shared.0.lock().expect("Shell mailbox").media_order
    }

    /// Change both policies atomically. Repeat any affected asynchronous request
    /// (including an unread completion) so its original open/navigation intent survives.
    pub fn set_orders(&self, media: ListingOrder, folders: ListingOrder) -> Option<u64> {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("Shell mailbox");
        let media_changed = mailbox.media_order != media;
        let folders_changed = mailbox.folder_order != folders;
        mailbox.media_order = media;
        mailbox.folder_order = folders;
        let request = mailbox.outstanding.as_ref()?;
        if !(if request.browser || request.navigation.is_some() {
            folders_changed
        } else {
            media_changed
        }) {
            return None;
        }
        let mut request = request.clone();
        mailbox.generation = mailbox.generation.wrapping_add(1);
        request.generation = mailbox.generation;
        mailbox.completed = None;
        mailbox.outstanding = Some(request.clone());
        mailbox.pending = Some(request);
        ready.signal();
        Some(mailbox.generation)
    }

    /// Blocking interface for callers outside the UI event loop.
    pub fn snapshot(&mut self, folder: &Path) -> Result<FolderSnapshot, FolderOrderError> {
        let (reply, response) = mpsc::channel();
        self.enqueue(Some(folder.to_owned()), Some(reply));
        response.recv().map_err(|_| FolderOrderError::ResponseLost)
    }

    /// Replaces queued work. None invalidates pending and in-flight results.
    pub fn request(&self, folder: Option<PathBuf>) -> u64 {
        self.enqueue(folder, None)
    }

    /// Notify Shell after a disk change, then enumerate current files.
    /// Every request uses fresh rows with the live view's sort/group settings.
    pub fn request_refreshed(&self, folder: PathBuf) -> u64 {
        self.enqueue_mode(Some(folder), None, true, None, false)
    }

    /// Resolve a related folder on the same cancellable STA. An empty result means stay.
    pub fn request_navigation(&self, folder: PathBuf, direction: FolderNavigation) -> u64 {
        self.enqueue_mode(Some(folder), None, false, Some(direction), false)
    }

    fn enqueue(&self, folder: Option<PathBuf>, reply: Option<mpsc::Sender<FolderSnapshot>>) -> u64 {
        self.enqueue_mode(folder, reply, false, None, false)
    }

    fn enqueue_mode(
        &self,
        folder: Option<PathBuf>,
        reply: Option<mpsc::Sender<FolderSnapshot>>,
        refresh: bool,
        navigation: Option<FolderNavigation>,
        browser: bool,
    ) -> u64 {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("Shell mailbox");
        mailbox.generation = mailbox.generation.wrapping_add(1);
        // A watcher/navigation request for the same folder must not replace an
        // unfinished publication refresh with a stale live-view capture.
        if refresh {
            mailbox.refresh_folder = folder.clone();
        } else if mailbox.refresh_folder != folder {
            mailbox.refresh_folder = None;
        }
        let refresh = mailbox.refresh_folder.is_some();
        mailbox.pending = folder.map(|folder| Request {
            folder,
            refresh,
            navigation,
            browser,
            generation: mailbox.generation,
            reply,
        });
        mailbox.outstanding = mailbox
            .pending
            .as_ref()
            .filter(|request| request.reply.is_none())
            .cloned();
        mailbox.completed = None;
        ready.signal();
        mailbox.generation
    }

    pub(crate) fn request_browser(&self, folder: Option<PathBuf>) {
        self.enqueue_mode(folder, None, false, None, true);
    }

    pub(crate) fn take_browser(&self) -> Option<crate::folder_browser::FolderListing> {
        let mut mailbox = self.shared.0.lock().expect("Shell mailbox");
        if !matches!(mailbox.completed, Some(Completion::Browser(_))) {
            return None;
        }
        mailbox.outstanding = None;
        match mailbox.completed.take()? {
            Completion::Browser(listing) => Some(listing),
            _ => unreachable!("checked under mailbox lock"),
        }
    }

    pub fn take_completed(&self) -> Option<FolderSnapshot> {
        let mut mailbox = self.shared.0.lock().expect("Shell mailbox");
        if !matches!(mailbox.completed, Some(Completion::Snapshot(_))) {
            return None;
        }
        mailbox.outstanding = None;
        match mailbox.completed.take()? {
            Completion::Snapshot(snapshot) => Some(snapshot),
            Completion::Navigation(_) | Completion::Browser(_) => {
                unreachable!("checked under mailbox lock")
            }
        }
    }

    /// Consume a path-only navigation result without constructing a media listing.
    pub fn take_navigation(&self) -> Option<FolderNavigationResult> {
        let mut mailbox = self.shared.0.lock().expect("Shell mailbox");
        if !matches!(mailbox.completed, Some(Completion::Navigation(_))) {
            return None;
        }
        mailbox.outstanding = None;
        match mailbox.completed.take()? {
            Completion::Navigation(result) => Some(result),
            Completion::Snapshot(_) | Completion::Browser(_) => {
                unreachable!("checked under mailbox lock")
            }
        }
    }
}

impl Drop for FolderOrderProvider {
    fn drop(&mut self) {
        let (mutex, ready) = &*self.shared;
        let mut mailbox = mutex.lock().expect("Shell mailbox");
        mailbox.closed = true;
        mailbox.pending = None;
        mailbox.outstanding = mailbox
            .pending
            .as_ref()
            .filter(|request| request.reply.is_none())
            .cloned();
        mailbox.completed = None;
        ready.signal();
        // A Shell extension can block inside COM. The STA finishes and releases its own objects.
    }
}

fn run_requests(
    shared: Arc<(Mutex<Mailbox>, ShellWake)>,
    notify: impl Fn(),
    mut resolve: impl FnMut(&Path, u64, bool, Option<FolderNavigation>, bool) -> Option<Completion>,
) {
    let (mutex, ready) = &*shared;
    let mut properties_sta = None;
    loop {
        if mutex.lock().expect("Shell mailbox").closed {
            return;
        }
        // SAFETY: pump only this worker's queue, outside the mailbox lock. Shell/COM may
        // retain apartment-affine helper windows after a folder snapshot has completed.
        unsafe { pump_messages() };
        let (properties, request) = {
            let mut mailbox = mutex.lock().expect("Shell mailbox");
            if mailbox.closed {
                return;
            }
            (mailbox.properties.pop_front(), mailbox.pending.take())
        };
        if let Some(property) = properties {
            // Lazy initialization also covers fixed listing orders that never
            // instantiate a Shell view. Balance this reference on worker exit.
            if !properties_sta.get_or_insert_with(ShellApartment::new).0
                || property_selection(&property.files)
                    .and_then(|data| {
                        // SAFETY: data was built on this STA. The Shell retains
                        // its own COM reference for the asynchronous sheet.
                        unsafe { windows::Win32::UI::Shell::SHMultiFileProperties(&data, 0) }
                    })
                    .is_err()
            {
                (property.failed)();
            }
            if request.is_none() {
                continue;
            }
        }
        let Some(request) = request else {
            ready.wait();
            continue;
        };
        let Some(result) = resolve(
            &request.folder,
            request.generation,
            request.refresh,
            request.navigation,
            request.browser,
        ) else {
            continue;
        };
        let publish = {
            let mut mailbox = mutex.lock().expect("Shell mailbox");
            if mailbox.closed {
                return;
            }
            if mailbox.generation != request.generation {
                false
            } else {
                mailbox.refresh_folder = None;
                match (request.reply, result) {
                    (Some(reply), Completion::Snapshot(snapshot)) => {
                        let _ = reply.send(snapshot);
                        false
                    }
                    (_, result) => {
                        mailbox.completed = Some(result);
                        true
                    }
                }
            }
        };
        if publish {
            notify();
        }
    }
}

fn shell_worker(shared: Arc<(Mutex<Mailbox>, ShellWake)>, notify: impl Fn()) {
    // Opening Welcome or dropping a newly created provider needs no COM work.
    // Keep the apartment for actual requests, and release it after all local interfaces.
    let mut apartment = None;
    let mut last_live_window = None;
    let current_shared = Arc::clone(&shared);
    run_requests(
        shared,
        notify,
        |folder, generation, refresh, direction, browser| {
            let current = || request_is_current(&current_shared, generation);
            if !current() {
                return None;
            }
            let order = {
                let mailbox = current_shared.0.lock().expect("Shell mailbox");
                if mailbox.generation != generation {
                    return None;
                }
                if browser || direction.is_some() {
                    mailbox.folder_order
                } else {
                    mailbox.media_order
                }
            };
            // Fixed orders bypass apartment initialization, live Explorer lookup,
            // hidden views, retries and publication-refresh notifications.
            let shell_ready = order.key == OrderKey::Shell
                && retry::read(&current, |_| {
                    if !apartment
                        .as_ref()
                        .is_some_and(|apartment: &ShellApartment| apartment.0)
                    {
                        apartment = Some(ShellApartment::new());
                    }
                    apartment
                        .as_ref()
                        .is_some_and(|apartment| apartment.0)
                        .then_some(())
                })
                .is_some();
            if !current() {
                return None;
            }
            if browser {
                return crate::folder_browser::enumerate(folder.to_owned(), &current, |path| {
                    navigation::directories(
                        path,
                        &mut last_live_window,
                        &current,
                        shell_ready,
                        &mut false,
                        crate::folder_browser::FOLDER_BROWSER_LIMIT + 1,
                        order,
                    )
                })
                .map(Completion::Browser);
            }
            if let Some(direction) = direction {
                return navigation::resolve(
                    folder,
                    direction,
                    generation,
                    &mut last_live_window,
                    &current,
                    shell_ready,
                    order,
                )
                .map(Completion::Navigation);
            }
            if order.key != OrderKey::Shell {
                return fixed::snapshot(folder, generation, order, &current)
                    .map(Completion::Snapshot);
            }
            if shell_ready {
                if let Some(snapshot) =
                    shell_snapshot(folder, generation, &mut last_live_window, &current, refresh)
                {
                    return Some(Completion::Snapshot(snapshot));
                }
                if !current() {
                    return None;
                }
                crate::diagnostic!(
                    "towavue: Shell view unavailable for {}; using natural-name order",
                    folder.display()
                );
            } else {
                crate::diagnostic!(
                    "towavue: Shell STA initialization failed for {}; using natural-name order",
                    folder.display()
                );
            }
            fallback_snapshot(folder, generation, &current).map(Completion::Snapshot)
        },
    );
}

fn request_is_current(shared: &(Mutex<Mailbox>, ShellWake), generation: u64) -> bool {
    let mailbox = shared.0.lock().expect("Shell mailbox");
    !mailbox.closed && mailbox.generation == generation
}

#[cfg(test)]
thread_local! {
    static SHELL_INITIALIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SHELL_UNINITIALIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

struct ShellApartment(bool);

#[cfg(feature = "shell-lifecycle-verification")]
fn trace_apartment(phase: &str) {
    use std::sync::OnceLock;
    use windows::Win32::System::Com::{APTTYPE_CURRENT, APTTYPEQUALIFIER_NONE, CoGetApartmentType};
    use windows::Win32::System::Threading::GetCurrentThreadId;

    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed().as_micros();
    let mut apartment = APTTYPE_CURRENT;
    let mut qualifier = APTTYPEQUALIFIER_NONE;
    // SAFETY: this query only writes to local outputs; it does not initialize COM,
    // retain an interface or prolong the apartment being measured.
    let result = unsafe { CoGetApartmentType(&mut apartment, &mut qualifier) };
    // SAFETY: the OS thread-id query takes no pointers and changes no thread state.
    let thread = unsafe { GetCurrentThreadId() };
    eprintln!(
        "SHELL_APARTMENT pid={} tid={thread} us={elapsed} phase={phase} type={} qualifier={} hr={:#010x}",
        std::process::id(),
        apartment.0,
        qualifier.0,
        result.err().map_or(0, |error| error.code().0 as u32)
    );
}

impl ShellApartment {
    fn new() -> Self {
        #[cfg(test)]
        SHELL_INITIALIZATIONS.set(SHELL_INITIALIZATIONS.get() + 1);
        #[cfg(feature = "shell-lifecycle-verification")]
        trace_apartment("initialize-begin");
        // SAFETY: this local guard never leaves its Shell worker. All COM interfaces
        // are local to request calls and drop before this guard, including on unwind.
        let apartment = Self(unsafe { OleInitialize(None).is_ok() });
        #[cfg(feature = "shell-lifecycle-verification")]
        trace_apartment("initialize-end");
        apartment
    }
}

impl Drop for ShellApartment {
    fn drop(&mut self) {
        if self.0 {
            #[cfg(feature = "shell-lifecycle-verification")]
            trace_apartment("uninitialize-begin");
            // SAFETY: balances this guard's successful initialization on its owning thread.
            unsafe { OleUninitialize() };
            #[cfg(feature = "shell-lifecycle-verification")]
            trace_apartment("uninitialize-end");
            #[cfg(test)]
            SHELL_UNINITIALIZATIONS.set(SHELL_UNINITIALIZATIONS.get() + 1);
        }
    }
}

fn shell_snapshot(
    folder: &Path,
    generation: u64,
    last_live_window: &mut Option<HWND>,
    current: &impl Fn() -> bool,
    refresh: bool,
) -> Option<FolderSnapshot> {
    shell_listing(
        folder,
        last_live_window,
        current,
        refresh,
        false,
        &|view, folder, pidl, source| {
            // SAFETY: the listing callback is synchronous on the owning initialized STA.
            unsafe { capture_view(view, folder, pidl, source, generation, current) }
        },
    )
}

#[cfg(test)]
unsafe fn hidden_snapshot(
    folder: &Path,
    folder_pidl: &OwnedPidl,
    generation: u64,
    current: &impl Fn() -> bool,
) -> Option<FolderSnapshot> {
    // SAFETY: forward the caller's initialized STA and owned PIDL invariants.
    unsafe { hidden_snapshot_with_order(folder, folder_pidl, generation, current, None) }
}

#[cfg(test)]
unsafe fn hidden_snapshot_with_order(
    folder: &Path,
    folder_pidl: &OwnedPidl,
    generation: u64,
    current: &impl Fn() -> bool,
    order: Option<&refresh::ViewOrder>,
) -> Option<FolderSnapshot> {
    // SAFETY: tests retain the same initialized STA and PIDL ownership contract.
    unsafe {
        hidden_listing(
            folder,
            folder_pidl,
            current,
            order,
            false,
            &|view, folder, pidl, source| {
                capture_view(view, folder, pidl, source, generation, current)
            },
        )
    }
}

fn shell_listing<T>(
    folder: &Path,
    last_live_window: &mut Option<HWND>,
    current: &impl Fn() -> bool,
    refresh: bool,
    folders_only: bool,
    capture: &impl Fn(&IFolderView2, &Path, &OwnedPidl, FolderSnapshotSource) -> Option<T>,
) -> Option<T> {
    retry::read(current, |deadline| {
        shell_listing_once(
            folder,
            last_live_window,
            &|| current() && Instant::now() < deadline,
            refresh,
            folders_only,
            capture,
        )
    })
}

fn shell_listing_once<T>(
    folder: &Path,
    last_live_window: &mut Option<HWND>,
    current: &impl Fn() -> bool,
    refresh: bool,
    folders_only: bool,
    capture: &impl Fn(&IFolderView2, &Path, &OwnedPidl, FolderSnapshotSource) -> Option<T>,
) -> Option<T> {
    #[cfg(test)]
    if retry::fail_read() {
        return None;
    }
    if !current() {
        return None;
    }
    let folder = canonical_shell_path(folder).ok()?;
    if !current() {
        return None;
    }
    let folder_pidl = parse_path(&folder)?;

    // SAFETY: all COM and PIDL values remain on the initialized STA worker.
    unsafe {
        if refresh {
            refresh::notify_folder(&folder_pidl);
        }
        if let Some((view, window)) =
            matching_live_view(folder_pidl.as_ptr(), *last_live_window, current)
        {
            *last_live_window = Some(window);
            // Live views can append newly created items or retain old properties,
            // even after an earlier publication refresh. Borrow their settings,
            // never their row cache, for every request including ordinary opens.
            let order = refresh::ViewOrder::read(&view)?;
            // Retry failed live-order reads rather than silently substituting a
            // different persisted order while that live view is still available.
            return hidden_listing(
                &folder,
                &folder_pidl,
                current,
                Some(&order),
                folders_only,
                capture,
            );
        }

        hidden_listing(&folder, &folder_pidl, current, None, folders_only, capture)
    }
}

// SAFETY: all callers own an initialized STA; callbacks are synchronous and never escape it. Settings are copied only to a
// private, non-persisting view; the caller's live view is never rearranged.
unsafe fn hidden_listing<T>(
    folder: &Path,
    folder_pidl: &OwnedPidl,
    current: &impl Fn() -> bool,
    order: Option<&refresh::ViewOrder>,
    folders_only: bool,
    capture: &impl Fn(&IFolderView2, &Path, &OwnedPidl, FolderSnapshotSource) -> Option<T>,
) -> Option<T> {
    unsafe {
        if !current() {
            return None;
        }
        let browser = HiddenExplorerBrowser::new()?;
        if folders_only {
            navigation::filter_folders(&browser.browser)?;
        }
        let enumeration = HiddenEnumeration::new(&browser.browser)?;
        if !current() {
            return None;
        }
        if let Err(error) = browser
            .browser
            .BrowseToIDList(folder_pidl.as_ptr(), SBSP_ABSOLUTE)
        {
            eprintln!("towavue: hidden Shell navigation failed: {error}");
            return None;
        }
        enumeration.wait(current)?;
        let view = browser.browser.GetCurrentView::<IFolderView2>().ok()?;
        if !current() || !view_matches(&view, folder_pidl.as_ptr()) {
            return None;
        }
        let saved_order;
        let requested_order = if let Some(order) = order {
            order
        } else {
            saved_order = refresh::ViewOrder::read(&view)?;
            &saved_order
        };
        requested_order.apply_ready(&view, folder, &enumeration, current, folders_only)?;
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if !current() {
                return None;
            }
            pump_messages();
            if let Ok(view) = browser.browser.GetCurrentView::<IFolderView2>()
                && view_matches(&view, folder_pidl.as_ptr())
                && let Some(snapshot) = capture(
                    &view,
                    folder,
                    folder_pidl,
                    if order.is_some() {
                        FolderSnapshotSource::LiveExplorerView
                    } else {
                        FolderSnapshotSource::PersistedShellView
                    },
                )
            {
                return Some(snapshot);
            }
            if Instant::now() >= deadline {
                return None;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

// State 0: pending; 1: enumeration complete; 2: navigation/subscription failed.
// The view sink owns only atomic readiness/event counters. The browser sink owns a thread-bound
// subscription slot, explicitly disconnected before browser teardown. No stack
// storage is borrowed by either callback.
#[windows::core::implement(DShellFolderViewEvents)]
struct EnumerationReady(Arc<AtomicU8>, Arc<AtomicU64>, Arc<AtomicU64>);

impl DShellFolderViewEvents_Impl for EnumerationReady_Impl {}
impl IDispatch_Impl for EnumerationReady_Impl {
    fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
        Ok(0)
    }
    fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
        Err(windows::Win32::Foundation::DISP_E_BADINDEX.into())
    }
    fn GetIDsOfNames(
        &self,
        _: *const windows::core::GUID,
        _: *const PCWSTR,
        _: u32,
        _: u32,
        _: *mut i32,
    ) -> windows::core::Result<()> {
        Err(windows::Win32::Foundation::DISP_E_UNKNOWNNAME.into())
    }
    fn Invoke(
        &self,
        id: i32,
        _: *const windows::core::GUID,
        _: u32,
        _: DISPATCH_FLAGS,
        _: *const DISPPARAMS,
        result: *mut VARIANT,
        _: *mut EXCEPINFO,
        _: *mut u32,
    ) -> windows::core::Result<()> {
        if id == DISPID_FILELISTENUMDONE as i32 {
            self.0.store(1, AtomicOrdering::Release);
            self.2.fetch_add(1, AtomicOrdering::Release);
        }
        if id == DISPID_SORTDONE as i32 {
            self.1.fetch_add(1, AtomicOrdering::Release);
        }
        if !result.is_null() {
            // SAFETY: IDispatch supplies writable output storage. Unobserved
            // selection/verb notifications keep their default allowed behavior.
            unsafe {
                result.write(VARIANT::from(true));
            }
        }
        Ok(())
    }
}

struct ViewSubscription {
    point: IConnectionPoint,
    cookie: u32,
}
impl Drop for ViewSubscription {
    fn drop(&mut self) {
        // SAFETY: subscriptions and the view are released on the owning STA.
        unsafe {
            let _ = self.point.Unadvise(self.cookie);
        }
    }
}

// This sink owns STA-only connection points/RefCell storage. Do not advertise
// agility: COM must marshal callbacks back to the creating apartment.
#[windows::core::implement(IExplorerBrowserEvents, Agile = false)]
struct EnumerationEvents {
    enumerations: Arc<AtomicU64>,
    state: Arc<AtomicU8>,
    sorts: Arc<AtomicU64>,
    view: std::rc::Rc<std::cell::RefCell<Option<ViewSubscription>>>,
}

impl IExplorerBrowserEvents_Impl for EnumerationEvents_Impl {
    fn OnNavigationPending(&self, _: *const ITEMIDLIST) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnNavigationComplete(&self, _: *const ITEMIDLIST) -> windows::core::Result<()> {
        Ok(())
    }
    fn OnNavigationFailed(&self, _: *const ITEMIDLIST) -> windows::core::Result<()> {
        self.state.store(2, AtomicOrdering::Release);
        Ok(())
    }
    fn OnViewCreated(&self, view: windows::core::Ref<IShellView>) -> windows::core::Result<()> {
        let result = (|| {
            let view = view.as_ref().ok_or_else(|| {
                windows::core::Error::from_hresult(windows::Win32::Foundation::E_POINTER)
            })?;
            // SAFETY: register the view's automation EnumDone event during
            // creation, before synchronous navigation can finish. View order is
            // captured only after EnumDone and a usable item array are available.
            let subscription = unsafe {
                let dispatch: IDispatch =
                    view.GetItemObject(windows::Win32::UI::Shell::SVGIO_BACKGROUND)?;
                let points: IConnectionPointContainer = dispatch.cast()?;
                let point = points.FindConnectionPoint(&DShellFolderViewEvents::IID)?;
                let callback: DShellFolderViewEvents = EnumerationReady(
                    self.state.clone(),
                    self.sorts.clone(),
                    self.enumerations.clone(),
                )
                .into();
                let cookie = point.Advise(&callback)?;
                ViewSubscription { point, cookie }
            };
            self.view.replace(Some(subscription));
            Ok(())
        })();
        if result.is_err() {
            self.state.store(2, AtomicOrdering::Release);
        }
        result
    }
}

struct HiddenEnumeration {
    enumerations: Arc<AtomicU64>,
    sorts: Arc<AtomicU64>,
    browser: IExplorerBrowser,
    cookie: u32,
    state: Arc<AtomicU8>,
    view: std::rc::Rc<std::cell::RefCell<Option<ViewSubscription>>>,
}

impl HiddenEnumeration {
    unsafe fn new(browser: &IExplorerBrowser) -> Option<Self> {
        let state = Arc::new(AtomicU8::new(0));
        let sorts = Arc::new(AtomicU64::new(0));
        let enumerations = Arc::new(AtomicU64::new(0));
        let view = std::rc::Rc::new(std::cell::RefCell::new(None));
        let events: IExplorerBrowserEvents = EnumerationEvents {
            state: state.clone(),
            sorts: sorts.clone(),
            enumerations: enumerations.clone(),
            view: view.clone(),
        }
        .into();
        // SAFETY: registration precedes BrowseToIDList, so synchronous initial
        // callbacks cannot be missed. The guard drops on this same STA.
        let cookie = unsafe { browser.Advise(&events) }.ok()?;
        Some(Self {
            browser: browser.clone(),
            sorts,
            enumerations,
            cookie,
            state,
            view,
        })
    }

    fn sort_serial(&self) -> u64 {
        self.sorts.load(AtomicOrdering::Acquire)
    }

    unsafe fn wait_sort_after(&self, serial: u64, current: &impl Fn() -> bool) -> Option<()> {
        unsafe { self.wait_serial(&self.sorts, serial, current) }
    }

    unsafe fn wait_serial(
        &self,
        counter: &AtomicU64,
        serial: u64,
        current: &impl Fn() -> bool,
    ) -> Option<()> {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if !current() || Instant::now() >= deadline {
                return None;
            }
            // SAFETY: subscription and view belong to this STA. No locks or
            // RefCell borrows are held across reentrant Shell message dispatch.
            unsafe { pump_messages() };
            if counter.load(AtomicOrdering::Acquire) != serial {
                return Some(());
            }
            unsafe {
                MsgWaitForMultipleObjectsEx(None, 10, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
        }
    }

    unsafe fn wait(&self, current: &impl Fn() -> bool) -> Option<()> {
        if !current() {
            return None;
        }
        loop {
            match self.state.load(AtomicOrdering::Acquire) {
                1 => {
                    if !current() {
                        return None;
                    }
                    // SAFETY: settings have loaded on this STA. Protect the view
                    // only after navigation has read the saved settings.
                    unsafe { prevent_view_persistence(&self.browser) }.ok()?;
                    return current().then_some(());
                }
                2 => return None,
                _ => {}
            }
            if !current() {
                return None;
            }
            // SAFETY: dispatch on the owning STA lets Shell finish enumeration.
            unsafe { pump_messages() };
            if self.state.load(AtomicOrdering::Acquire) == 0 {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

impl Drop for HiddenEnumeration {
    fn drop(&mut self) {
        let subscription = self.view.borrow_mut().take();
        drop(subscription);
        // SAFETY: unsubscribe before the owning hidden browser is destroyed.
        // Drop the view subscription first, with no RefCell borrow across COM calls.
        unsafe {
            let _ = self.browser.Unadvise(self.cookie);
        }
    }
}

unsafe fn matching_live_view(
    folder_pidl: *const ITEMIDLIST,
    last_live_window: Option<HWND>,
    current: &impl Fn() -> bool,
) -> Option<(IFolderView2, HWND)> {
    unsafe {
        if !current() {
            return None;
        }
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let foreground = windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow();
        let mut recent = None;
        let mut first = None;
        for index in 0..windows.Count().ok()? {
            if !current() {
                return None;
            }
            let Ok(dispatch) = windows.Item(&VARIANT::from(index)) else {
                continue;
            };
            let Ok(web) = dispatch.cast::<IWebBrowserApp>() else {
                continue;
            };
            let Ok(native_window) = web.HWND() else {
                continue;
            };
            let hwnd = HWND(native_window.0 as *mut _);
            let Ok(services) = dispatch.cast::<IServiceProvider>() else {
                continue;
            };
            let Ok(browser) = services.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) else {
                continue;
            };
            let Ok(shell_view) = browser.QueryActiveShellView() else {
                continue;
            };
            let Ok(view) = shell_view.cast::<IFolderView2>() else {
                continue;
            };
            if !view_matches(&view, folder_pidl) {
                continue;
            }
            if hwnd == foreground {
                return Some((view, hwnd));
            }
            if Some(hwnd) == last_live_window {
                recent = Some((view.clone(), hwnd));
            }
            first.get_or_insert((view, hwnd));
        }
        recent.or(first)
    }
}

unsafe fn view_matches(view: &IFolderView2, folder_pidl: *const ITEMIDLIST) -> bool {
    unsafe {
        let Ok(folder) = view.GetFolder::<IPersistFolder2>() else {
            return false;
        };
        let Ok(current) = folder.GetCurFolder() else {
            return false;
        };
        let current = OwnedPidl(current);
        windows::Win32::UI::Shell::ILIsEqual(current.as_ptr(), folder_pidl).as_bool()
            || pidl_path(current.as_ptr()).is_some_and(|current_path| {
                pidl_path(folder_pidl).is_some_and(|folder_path| {
                    canonical_shell_path(&current_path).ok()
                        == canonical_shell_path(&folder_path).ok()
                })
            })
    }
}

unsafe fn pidl_path(pidl: *const ITEMIDLIST) -> Option<PathBuf> {
    unsafe {
        let item: IShellItem = SHCreateItemFromIDList(pidl).ok()?;
        shell_item_path(&item)
    }
}

unsafe fn capture_view(
    view: &IFolderView2,
    folder: &Path,
    folder_pidl: &OwnedPidl,
    source: FolderSnapshotSource,
    generation: u64,
    current: &impl Fn() -> bool,
) -> Option<FolderSnapshot> {
    unsafe {
        if !current() {
            return None;
        }
        let array = view_order_array(view, folder, false, current)?;
        let mut items = Vec::new();
        for index in 0..array
            .as_ref()
            .map_or(Some(0), |array| array.GetCount().ok())?
        {
            if !current() {
                return None;
            }
            let item = array.as_ref()?.GetItemAt(index).ok()?;
            let Some(path) = shell_item_path(&item) else {
                continue;
            };
            let Some(kind) = MediaKind::from_path(&path) else {
                continue;
            };
            // A directory can have a media extension. Reuse Shell attributes instead
            // of issuing a filesystem metadata query for every supported row.
            let folders = windows::Win32::System::SystemServices::SFGAO_FOLDER;
            if item.GetAttributes(folders).ok()?.0 & folders.0 != 0 {
                continue;
            }
            let absolute_pidl = OwnedPidl(SHGetIDListFromObject(&item).ok()?);
            items.push(FolderMediaItem {
                identity: absolute_pidl.identity(),
                path,
                kind,
            });
        }

        if !current() {
            return None;
        }
        let count = view.GetSortColumnCount().ok()?.max(0) as usize;
        let mut native_columns = vec![SORTCOLUMN::default(); count];
        view.GetSortColumns(&mut native_columns).ok()?;
        let sort_columns = native_columns
            .into_iter()
            .map(sort_column)
            .collect::<Option<Vec<_>>>()?;

        Some(FolderSnapshot {
            folder_identity: folder_pidl.identity(),
            folder_path: folder.to_owned(),
            items,
            sort_columns,
            source,
            generation,
            captured_at: SystemTime::now(),
        })
    }
}

fn sort_column(column: SORTCOLUMN) -> Option<SortColumn> {
    let direction = match column.direction {
        SORT_ASCENDING => SortDirection::Ascending,
        SORT_DESCENDING => SortDirection::Descending,
        _ => return None,
    };
    Some(SortColumn {
        property: property_key(column.propkey),
        direction,
    })
}

fn property_key(key: PROPERTYKEY) -> PropertyKey {
    PropertyKey {
        format_id: key.fmtid.to_u128(),
        property_id: key.pid,
    }
}

// SAFETY: the caller owns this enumerated view on its STA. Shell can publish an
// item array before the row population is available. Counts only establish
// membership readiness; hidden_listing separately waits for native SortDone.
unsafe fn view_order_array(
    view: &IFolderView2,
    folder: &Path,
    folders_only: bool,
    current: &impl Fn() -> bool,
) -> Option<Option<IShellItemArray>> {
    unsafe {
        match view.Items::<IShellItemArray>(SVGIO_ALLVIEW | SVGIO_FLAG_VIEWORDER) {
            Ok(array) => {
                let count = array.GetCount().ok()?;
                if u32::try_from(view.ItemCount(SVGIO_ALLVIEW).ok()?).ok()? != count {
                    return None;
                }
                // Shell can report zero before its filtered view has populated.
                // Accept an empty menu only after checking visible filesystem children.
                if folders_only && !navigation::directory_count_ready(folder, count, current) {
                    return None;
                }
                Some(Some(array))
            }
            Err(_)
                if (folders_only
                    && view.ItemCount(SVGIO_ALLVIEW).ok()? == 0
                    && navigation::directory_count_ready(folder, 0, current))
                    || empty_directory(folder) =>
            {
                Some(None)
            }
            Err(_) => None,
        }
    }
}

fn empty_directory(folder: &Path) -> bool {
    std::fs::read_dir(folder).is_ok_and(|mut entries| entries.next().is_none())
}

fn fallback_snapshot(
    folder: &Path,
    generation: u64,
    current: &impl Fn() -> bool,
) -> Option<FolderSnapshot> {
    if !current() {
        return None;
    }
    let folder = canonical_shell_path(folder).unwrap_or_else(|_| folder.to_owned());
    if !current() {
        return None;
    }
    let mut items = Vec::new();
    for entry in std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
    {
        if !current() {
            return None;
        }
        let path = entry.path();
        let Some(kind) = MediaKind::from_path(&path) else {
            continue;
        };
        if !entry
            .file_type()
            .is_ok_and(|kind| kind.is_file() || (kind.is_symlink() && path.is_file()))
        {
            continue;
        }
        let identity = parse_path(&path)
            .map(|pidl| pidl.identity())
            .unwrap_or_else(|| path_identity(&path));
        items.push(FolderMediaItem {
            identity,
            path,
            kind,
        });
    }
    if !current() {
        return None;
    }
    items.sort_by(|left, right| natural_path_cmp(&left.path, &right.path));
    if !current() {
        return None;
    }
    let folder_identity = parse_path(&folder)
        .map(|pidl| pidl.identity())
        .unwrap_or_else(|| path_identity(&folder));
    Some(FolderSnapshot {
        folder_identity,
        folder_path: folder,
        items,
        sort_columns: Vec::new(),
        source: FolderSnapshotSource::NaturalNameFallback,
        generation,
        captured_at: SystemTime::now(),
    })
}

pub(crate) fn natural_path_cmp(left: &Path, right: &Path) -> Ordering {
    let left = wide_null(left.file_name().unwrap_or_else(|| OsStr::new("")));
    let right = wide_null(right.file_name().unwrap_or_else(|| OsStr::new("")));
    // SAFETY: both arguments are valid, terminated UTF-16 strings for this call.
    match unsafe { StrCmpLogicalW(PCWSTR(left.as_ptr()), PCWSTR(right.as_ptr())) } {
        value if value < 0 => Ordering::Less,
        0 => Ordering::Equal,
        _ => Ordering::Greater,
    }
}

/// The properties handler needs a real parent folder in CFSTR_SHELLIDLIST.
/// A desktop-relative array can still support drag and copy while producing
/// the Desktop "properties not available" dialog for the very same files.
pub(crate) fn property_selection(
    paths: &[PathBuf],
) -> windows::core::Result<windows::Win32::System::Com::IDataObject> {
    use windows::Win32::{
        Foundation::E_INVALIDARG,
        UI::Shell::{ILFindChild, ILRemoveLastID, SHCreateDataObject},
    };
    let ids = selection_ids(paths)?;
    let parent = parse_path(&paths[0]).ok_or(E_INVALIDARG)?;
    // SAFETY: shorten only the separate, owned list. Relative pointers borrow
    // the unmodified absolute lists until SHCreateDataObject copies them.
    unsafe {
        while ILRemoveLastID(Some(parent.0)).as_bool() {
            let children = ids
                .iter()
                .map(|id| ILFindChild(parent.as_ptr(), id.as_ptr()).cast_const())
                .collect::<Vec<_>>();
            if children.iter().all(|id| !id.is_null()) {
                return SHCreateDataObject(Some(parent.as_ptr()), Some(&children), None);
            }
        }
    }
    Err(E_INVALIDARG.into())
}

/// Bind absolute identities together, including Gallery items from different
/// directories. The returned data object stays on its caller's OLE STA.
pub(crate) fn file_selection(
    paths: &[PathBuf],
) -> windows::core::Result<windows::Win32::System::Com::IDataObject> {
    use windows::Win32::UI::Shell::{BHID_DataObject, SHCreateShellItemArrayFromIDLists};
    let ids = selection_ids(paths)?;
    let raw = ids.iter().map(OwnedPidl::as_ptr).collect::<Vec<_>>();
    // SAFETY: each absolute PIDL lives through both calls. The array and
    // data object acquire their own references before the inputs are freed.
    unsafe { SHCreateShellItemArrayFromIDLists(&raw)?.BindToHandler(None, &BHID_DataObject) }
}

fn selection_ids(paths: &[PathBuf]) -> windows::core::Result<Vec<OwnedPidl>> {
    use windows::Win32::Foundation::E_INVALIDARG;
    if paths.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let ids = paths
        .iter()
        .map(|path| {
            if !path.is_absolute()
                || path.as_os_str().encode_wide().any(|c| c == 0)
                || !path.is_file()
            {
                return Err(E_INVALIDARG);
            }
            parse_path(path).ok_or(E_INVALIDARG)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

fn parse_path(path: &Path) -> Option<OwnedPidl> {
    let wide = wide_null(path.as_os_str());
    let mut pidl = std::ptr::null_mut();
    #[cfg(feature = "shell-lifecycle-verification")]
    trace_apartment("parse-begin");
    // SAFETY: output ownership is transferred to OwnedPidl; the input is terminated UTF-16.
    let result = unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut pidl, 0, None) };
    #[cfg(feature = "shell-lifecycle-verification")]
    trace_apartment(if result.is_ok() {
        "parse-ok"
    } else {
        "parse-failed"
    });
    result.ok()?;
    (!pidl.is_null()).then_some(OwnedPidl(pidl))
}

unsafe fn shell_item_path(item: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let value = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = value.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(value.0.cast()));
        // Shell may shorten long filesystem paths to DOS aliases. Match the
        // canonical identity used by direct opens before publishing a row;
        // retain the native PIDL and its view position independently. Ordinary
        // names avoid an additional filesystem query on every enumeration.
        path.map(|path| {
            let path = normalized_shell_path(&path);
            if path
                .as_os_str()
                .encode_wide()
                .any(|unit| unit == u16::from(b'~'))
            {
                canonical_shell_path(&path).unwrap_or(path)
            } else {
                path
            }
        })
    }
}

fn path_identity(path: &Path) -> ShellIdentity {
    let bytes = path
        .as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect();
    ShellIdentity::new(bytes)
}

fn wide_null(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

pub fn canonical_shell_path(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    Ok(normalized_shell_path(&canonical))
}

fn normalized_shell_path(path: &Path) -> PathBuf {
    let wide = path.as_os_str().encode_wide().collect::<Vec<_>>();
    const EXTENDED: &[u16] = &[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    const UNC: &[u16] = &[
        b'\\' as u16,
        b'\\' as u16,
        b'?' as u16,
        b'\\' as u16,
        b'U' as u16,
        b'N' as u16,
        b'C' as u16,
        b'\\' as u16,
    ];
    let normalized = if let Some(rest) = wide.strip_prefix(UNC) {
        [b'\\' as u16, b'\\' as u16]
            .into_iter()
            .chain(rest.iter().copied())
            .collect()
    } else if let Some(rest) = wide.strip_prefix(EXTENDED) {
        rest.to_vec()
    } else {
        wide
    };
    PathBuf::from(OsString::from_wide(&normalized))
}

struct OwnedPidl(*mut ITEMIDLIST);

impl OwnedPidl {
    fn as_ptr(&self) -> *const ITEMIDLIST {
        self.0.cast_const()
    }

    fn identity(&self) -> ShellIdentity {
        // SAFETY: the PIDL is owned and valid for the lifetime of self.
        unsafe {
            let size = windows::Win32::UI::Shell::ILGetSize(Some(self.as_ptr())) as usize;
            ShellIdentity::new(std::slice::from_raw_parts(self.0.cast::<u8>(), size).to_vec())
        }
    }
}

impl Drop for OwnedPidl {
    fn drop(&mut self) {
        // SAFETY: this allocation came from a Shell API using the COM allocator and is freed once.
        unsafe { CoTaskMemFree(Some(self.0.cast())) };
    }
}

struct HiddenExplorerBrowser {
    browser: IExplorerBrowser,
    host: HWND,
}

impl HiddenExplorerBrowser {
    unsafe fn new() -> Option<Self> {
        unsafe {
            let host = match CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE::default(),
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            ) {
                Ok(host) => host,
                Err(error) => {
                    eprintln!("towavue: hidden Shell host creation failed: {error}");
                    return None;
                }
            };
            let browser: IExplorerBrowser =
                match CoCreateInstance(&ExplorerBrowser, None, CLSCTX_ALL) {
                    Ok(browser) => browser,
                    Err(_) => {
                        eprintln!("towavue: IExplorerBrowser creation failed");
                        let _ = DestroyWindow(host);
                        return None;
                    }
                };
            if browser
                .SetOptions(EBO_NOBORDER | EBO_NOPERSISTVIEWSTATE | EBO_NOTRAVELLOG)
                .is_err()
            {
                eprintln!("towavue: IExplorerBrowser SetOptions failed");
                let _ = DestroyWindow(host);
                return None;
            }
            let rect = RECT {
                left: 0,
                top: 0,
                right: 1,
                bottom: 1,
            };
            if browser.Initialize(host, &rect, None).is_err() {
                eprintln!("towavue: IExplorerBrowser initialization failed");
                let _ = DestroyWindow(host);
                return None;
            }
            // Explicitly read Explorer's per-folder view state. An unnamed bag
            // can resolve a template's name order instead of the saved sort.
            // Keep the observer options explicit after selecting the bag. The
            // view's separate no-save flag is applied after it reads this state.
            if browser
                .SetPropertyBag(w!("Shell"))
                .and_then(|()| {
                    browser.SetOptions(EBO_NOBORDER | EBO_NOPERSISTVIEWSTATE | EBO_NOTRAVELLOG)
                })
                .is_err()
            {
                eprintln!("towavue: IExplorerBrowser view-state selection failed");
                let _ = browser.Destroy();
                let _ = DestroyWindow(host);
                return None;
            }
            Some(Self { browser, host })
        }
    }
}

// SAFETY: the caller must own this browser on the current STA.
unsafe fn prevent_view_persistence(browser: &IExplorerBrowser) -> windows::core::Result<()> {
    unsafe {
        browser
            .GetCurrentView::<IFolderView2>()?
            .SetCurrentFolderFlags(
                FWF_NOBROWSERVIEWSTATE.0 as u32,
                FWF_NOBROWSERVIEWSTATE.0 as u32,
            )
    }
}

impl Drop for HiddenExplorerBrowser {
    fn drop(&mut self) {
        // SAFETY: both objects were created and are destroyed on this STA thread.
        unsafe {
            // Also cover cancellation/error before enumeration completed. A
            // missing view has no settings to save; never alter a live Explorer.
            let _ = prevent_view_persistence(&self.browser);
            let _ = self.browser.Destroy();
            let _ = DestroyWindow(self.host);
        }
    }
}

pub(crate) unsafe fn pump_messages() {
    unsafe {
        let mut message = MSG::default();
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    mod lifetime_tests;
    pub(super) mod saved_order_tests;

    // Explorer persists these views in the shared Shell property bag. Concurrent
    // saves can change another fixture's observed sort even for different paths.
    // Hold the guard through the fresh reads and STA teardown, not just the save.
    pub(super) fn persisted_sort_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn rejected_property_requests_are_independent_of_navigation_generations() {
        let provider = super::FolderOrderProvider::new().expect("Shell worker");
        let (tx, rx) = std::sync::mpsc::channel();
        for i in 0..2 {
            let sent = tx.clone();
            provider.show_properties(Vec::new(), move || {
                let _ = sent.send(i);
            });
            provider.request(None);
        }
        for i in 0..2 {
            assert_eq!(
                rx.recv_timeout(std::time::Duration::from_secs(5))
                    .expect("reply"),
                i
            );
        }
    }

    #[test]
    fn missing_reveal_target_reports_failure_without_opening_explorer() {
        let path = std::env::temp_dir()
            .join(format!("towavue-missing-reveal-{}", std::process::id()))
            .join("missing.png");
        assert!(!path.exists());
        let (sent, events) = std::sync::mpsc::channel();
        super::reveal_file(path, move |result| {
            sent.send(result).expect("result receiver");
        })
        .expect("worker");
        assert!(
            events
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("worker result")
                .is_err()
        );
    }
    use super::*;
    use std::fs;
    use std::fs::OpenOptions;
    use std::os::windows::io::AsRawHandle;
    use std::process::Command;
    use windows::Win32::Foundation::{FILETIME, HANDLE, LPARAM, WPARAM};
    use windows::Win32::Storage::FileSystem::SetFileTime;
    use windows::Win32::UI::Shell::{FWF_AUTOARRANGE, IShellView, SORTDIRECTION};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
    use windows::core::GUID;

    #[test]
    fn license_guide_is_adjacent_and_missing_materials_never_fall_back() {
        let root = test_directory("license-guide");
        let application = root.join("application space & Japanese").join("licenses");
        fs::create_dir_all(&application).expect("create materials fixture");
        let executable = application
            .parent()
            .expect("fixture parent")
            .join("towavue.exe");
        let guide = application.join("START-HERE.html");
        let missing = license_guide(&executable).expect_err("missing guide");
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        assert_eq!(
            missing.to_string(),
            format!(
                "Packaged licenses and sources are unavailable. Expected: {}",
                guide.display()
            )
        );
        assert_eq!(
            crate::io_error_message(&missing, towavue_core::localization::Language::Japanese),
            format!(
                "同梱のライセンスとソースコードが見つかりません。確認先: {}",
                guide.display()
            )
        );
        fs::create_dir(&guide).expect("directory is not a guide");
        assert!(license_guide(&executable).is_err());
        fs::remove_dir(&guide).expect("remove empty fixture directory");
        fs::write(&guide, b"fixture guide; never executed").expect("write fixture guide");
        assert_eq!(
            license_guide(&executable).expect("adjacent guide"),
            canonical_shell_path(&guide).expect("canonical fixture guide")
        );
        assert!(
            license_guide(&root.join("towavue.exe")).is_err(),
            "do not search another application directory"
        );
        assert!(
            license_guide(Path::new("towavue.exe")).is_err(),
            "never resolve against cwd"
        );
        assert_eq!(
            fs::read(&guide).expect("unchanged fixture guide"),
            b"fixture guide; never executed"
        );
        fs::remove_dir_all(root).expect("remove owned materials fixture");
    }

    #[test]
    fn relative_paths_match_shell_style_absolute_paths() {
        let relative = canonical_shell_path(Path::new("Cargo.toml")).expect("relative manifest");
        let directory = std::env::current_dir().expect("test directory");
        let absolute =
            canonical_shell_path(&directory.join("Cargo.toml")).expect("absolute manifest");
        assert!(relative.is_absolute());
        assert_eq!(relative, absolute);
        assert!(!relative.to_string_lossy().starts_with(r"\\?\"));
    }

    const STORAGE_PROPERTY_FORMAT: GUID = GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac);
    const NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: STORAGE_PROPERTY_FORMAT,
        pid: 10,
    };
    const SIZE: PROPERTYKEY = PROPERTYKEY {
        fmtid: STORAGE_PROPERTY_FORMAT,
        pid: 12,
    };
    const DATE_MODIFIED: PROPERTYKEY = PROPERTYKEY {
        fmtid: STORAGE_PROPERTY_FORMAT,
        pid: 14,
    };
    const DATE_CREATED: PROPERTYKEY = PROPERTYKEY {
        fmtid: STORAGE_PROPERTY_FORMAT,
        pid: 15,
    };
    const TYPE: PROPERTYKEY = PROPERTYKEY {
        fmtid: STORAGE_PROPERTY_FORMAT,
        pid: 4,
    };

    #[test]
    fn idle_shell_worker_services_window_messages_and_closes_without_requests() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL,
        };

        let shared = Arc::new((
            Mutex::new(Mailbox::default()),
            ShellWake::new().expect("wake event"),
        ));
        let provider = FolderOrderProvider {
            shared: Arc::clone(&shared),
        };
        let (window_tx, window_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            // SAFETY: this thread owns the hidden test window until its request loop returns.
            // Only its integer identity crosses threads for a bounded, scalar message probe.
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!(""),
                    WINDOW_STYLE::default(),
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    None,
                    None,
                )
                .expect("hidden Shell-thread test window")
            };
            window_tx
                .send(window.0 as usize)
                .expect("test window identity");
            run_requests(shared, || {}, |_, _, _, _, _| panic!("no folder requests"));
            // SAFETY: the request loop has stopped; destroy this thread's retained window.
            unsafe { DestroyWindow(window).expect("destroy test window") };
        });
        let window = window_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("worker window");
        let responsive = (0..3).all(|_| {
            // Separate probes so dispatch at startup alone cannot normally satisfy this test.
            thread::sleep(Duration::from_millis(20));
            // SAFETY: the worker retains this HWND until provider drop below. WM_NULL has no
            // pointer payload; timeout bounds the call without terminating the worker.
            unsafe {
                SendMessageTimeoutW(
                    HWND(window as *mut _),
                    WM_NULL,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    1000,
                    None,
                )
                .0 != 0
            }
        });
        drop(provider);
        worker.join().expect("idle worker exits on close");
        assert!(
            responsive,
            "idle Shell STA must dispatch incoming window messages"
        );
    }

    #[test]
    fn closed_shell_worker_never_initializes_an_apartment() {
        for queued in [false, true] {
            let worker = thread::spawn(move || {
                let shared = Arc::new((
                    Mutex::new(Mailbox::default()),
                    ShellWake::new().expect("wake"),
                ));
                let provider = FolderOrderProvider {
                    shared: Arc::clone(&shared),
                };
                if queued {
                    provider.request(Some("discarded".into()));
                }
                drop(provider);
                shell_worker(shared, || panic!("closed worker must not notify"));
                assert_eq!(
                    SHELL_INITIALIZATIONS.get(),
                    0,
                    "closing before startup must not start COM work"
                );
            });
            worker.join().expect("closed worker");
        }
    }

    #[test]
    fn shell_apartment_is_reused_and_balanced_on_unwind() {
        thread::spawn(|| {
            let result = std::panic::catch_unwind(|| {
                let mut apartment = None;
                for _ in 0..2 {
                    assert!(
                        apartment.get_or_insert_with(ShellApartment::new).0,
                        "fresh STA initialization"
                    );
                }
                assert_eq!(SHELL_INITIALIZATIONS.get(), 1);
                assert_eq!(SHELL_UNINITIALIZATIONS.get(), 0);
                panic!("test worker failure after initialization");
            });
            assert!(result.is_err());
            assert_eq!(SHELL_UNINITIALIZATIONS.get(), 1);
        })
        .join()
        .expect("apartment owner");
    }

    #[test]
    fn cancelled_shell_requests_skip_later_phases_and_fallback_items() {
        let shared = Arc::new((
            Mutex::new(Mailbox::default()),
            ShellWake::new().expect("wake"),
        ));
        let provider = FolderOrderProvider {
            shared: Arc::clone(&shared),
        };
        let first = provider.request(Some("first".into()));
        assert!(request_is_current(&shared, first));
        let next = provider.request(Some("next".into()));
        assert!(!request_is_current(&shared, first));
        assert!(request_is_current(&shared, next));
        provider.request(None);
        assert!(!request_is_current(&shared, next));
        let generation = provider.request(Some("closed".into()));
        drop(provider);
        let current = || request_is_current(&shared, generation);
        assert!(!current());
        assert!(
            shell_snapshot(
                Path::new("never accessed"),
                generation,
                &mut None,
                &current,
                false
            )
            .is_none()
        );
        assert!(fallback_snapshot(Path::new("never accessed"), generation, &current).is_none());

        let root = test_directory("cancelled-fallback");
        fs::create_dir(&root).expect("owned directory");
        for name in ["first.png", "second.png"] {
            fs::write(root.join(name), []).expect("fixture");
        }
        let phases = std::cell::Cell::new(0);
        let snapshot = fallback_snapshot(&root, 1, &|| {
            phases.set(phases.get() + 1);
            phases.get() < 3
        });
        assert!(snapshot.is_none());
        assert_eq!(
            phases.get(),
            3,
            "stop before resolving the first enumerated item"
        );
        fs::remove_dir_all(root).expect("owned fixture cleanup");
    }

    #[test]
    fn asynchronous_requests_replace_queued_work_and_reject_stale_results() {
        for abandon_first in [false, true] {
            let shared = Arc::new((
                Mutex::new(Mailbox::default()),
                ShellWake::new().expect("wake event"),
            ));
            let provider = FolderOrderProvider {
                shared: Arc::clone(&shared),
            };
            let (started_tx, started_rx) = mpsc::channel();
            let (resume_tx, resume_rx) = mpsc::channel();
            let (ready_tx, ready_rx) = mpsc::channel();
            let worker = thread::spawn(move || {
                run_requests(
                    shared,
                    || {
                        ready_tx.send(()).expect("completion notification");
                    },
                    |path, generation, refresh, _, _| {
                        assert_eq!(refresh, path == Path::new("last"));
                        started_tx.send(path.to_owned()).expect("started request");
                        if path == Path::new("first") {
                            resume_rx
                                .recv_timeout(Duration::from_secs(5))
                                .expect("release first request");
                            if abandon_first {
                                return None;
                            }
                        }
                        Some(Completion::Snapshot(FolderSnapshot {
                            folder_identity: ShellIdentity::new(Vec::new()),
                            folder_path: path.to_owned(),
                            items: Vec::new(),
                            sort_columns: Vec::new(),
                            source: FolderSnapshotSource::PersistedShellView,
                            generation,
                            captured_at: SystemTime::now(),
                        }))
                    },
                )
            });
            provider.request(Some("first".into()));
            assert_eq!(
                started_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("first starts"),
                PathBuf::from("first")
            );
            provider.request(Some("middle".into()));
            provider.request_refreshed("last".into());
            let generation = provider.request(Some("last".into()));
            assert!(provider.take_completed().is_none());
            resume_tx.send(()).expect("resume worker");
            ready_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("latest result");
            let result = provider.take_completed().expect("completed snapshot");
            assert_eq!(result.generation, generation);
            assert_eq!(result.folder_path, PathBuf::from("last"));
            assert_eq!(
                started_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("last starts"),
                PathBuf::from("last")
            );
            assert!(started_rx.try_recv().is_err());
            assert!(ready_rx.try_recv().is_err());
            provider.request(Some("ready".into()));
            ready_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("completed slot");
            provider.request(None);
            assert!(provider.take_completed().is_none());
            drop(provider);
            worker.join().expect("closed worker exits");
        }
    }

    #[test]
    fn closing_during_shell_work_does_not_wait_or_publish() {
        let shared = Arc::new((
            Mutex::new(Mailbox::default()),
            ShellWake::new().expect("wake event"),
        ));
        let provider = FolderOrderProvider {
            shared: Arc::clone(&shared),
        };
        let (started_tx, started_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            run_requests(
                shared,
                || {
                    ready_tx.send(()).expect("completion notification");
                },
                |path, generation, _, _, _| {
                    started_tx.send(()).expect("started request");
                    resume_rx
                        .recv_timeout(Duration::from_secs(5))
                        .expect("release after close");
                    Some(Completion::Snapshot(FolderSnapshot {
                        folder_identity: ShellIdentity::new(Vec::new()),
                        folder_path: path.to_owned(),
                        items: Vec::new(),
                        sort_columns: Vec::new(),
                        source: FolderSnapshotSource::PersistedShellView,
                        generation,
                        captured_at: SystemTime::now(),
                    }))
                },
            )
        });
        provider.request(Some("blocked".into()));
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("request starts");
        drop(provider);
        resume_tx
            .send(())
            .expect("close returned before worker completed");
        worker.join().expect("worker exits without publishing");
        assert!(ready_rx.try_recv().is_err());
    }

    #[test]
    fn windows_natural_order_handles_numeric_names() {
        assert_eq!(
            natural_path_cmp(Path::new("item2.jpg"), Path::new("item10.jpg")),
            Ordering::Less
        );
    }

    #[test]
    fn hidden_shell_view_returns_ordered_media() {
        let root = test_directory("basic");
        fs::create_dir(&root).expect("create fixture folder");
        fs::write(root.join("item10.jpg"), []).expect("create fixture");
        fs::write(root.join("item2.jpg"), []).expect("create fixture");

        let mut provider = FolderOrderProvider::new().expect("start Shell worker");
        let snapshot = provider.snapshot(&root).expect("capture folder order");

        assert_eq!(snapshot.items.len(), 2);
        assert_ne!(
            snapshot.source,
            FolderSnapshotSource::NaturalNameFallback,
            "IExplorerBrowser must resolve the persisted/default Shell view"
        );
        assert_eq!(
            snapshot.items[0].path.file_name(),
            Some(OsStr::new("item2.jpg"))
        );

        drop(provider);
        fs::remove_dir_all(root).expect("remove fixture folder");
    }

    #[test]
    #[ignore = "opens and closes a real Explorer window"]
    fn live_explorer_sort_matrix_matches_metadata_and_view_order() {
        let _guard = persisted_sort_guard();
        let root = test_directory("sort-matrix");
        fs::create_dir(&root).expect("create fixture folder");
        create_timed_file(&root.join("item10.jpg"), 100, 1, 4);
        create_timed_file(&root.join("item2.jpg"), 200, 2, 3);
        create_timed_file(&root.join("alpha.png"), 100, 3, 2);
        create_timed_file(&root.join("beta.gif"), 300, 4, 1);

        // SAFETY: this test owns the apartment, browser, PIDL, and all view
        // interfaces on the current thread.
        unsafe {
            OleInitialize(None).expect("initialize Shell test STA");
            let folder = canonical_shell_path(&root).expect("canonical fixture folder");
            let folder_pidl = parse_path(&folder).expect("parse fixture folder");
            let mut explorer_launcher = Command::new("explorer.exe")
                .arg(&folder)
                .spawn()
                .expect("open fixture folder in Explorer");
            let (view, explorer_window) = wait_for_live_view(folder_pidl.as_ptr());
            view.SetCurrentFolderFlags(FWF_AUTOARRANGE.0 as u32, FWF_AUTOARRANGE.0 as u32)
                .expect("enable automatic Shell view arrangement");

            for direction in [SORT_ASCENDING, SORT_DESCENDING] {
                let snapshot = set_sort_and_capture(
                    &view,
                    &folder,
                    &folder_pidl,
                    &[native_column(NAME, direction)],
                );
                for pair in snapshot.items.windows(2) {
                    let ordering = natural_path_cmp(&pair[0].path, &pair[1].path);
                    if direction == SORT_DESCENDING {
                        assert!(ordering != Ordering::Less);
                    } else {
                        assert!(ordering != Ordering::Greater);
                    }
                }
            }

            for (property, value) in [
                (DATE_MODIFIED, order_by_modified as fn(&Path) -> SortValue),
                (DATE_CREATED, order_by_created),
                (SIZE, order_by_size),
            ] {
                let ascending = set_sort_and_capture(
                    &view,
                    &folder,
                    &folder_pidl,
                    &[native_column(property, SORT_ASCENDING)],
                );
                assert_monotonic(&ascending, value, false);
                let descending = set_sort_and_capture(
                    &view,
                    &folder,
                    &folder_pidl,
                    &[native_column(property, SORT_DESCENDING)],
                );
                assert_monotonic(&descending, value, true);
            }

            let type_ascending = set_sort_and_capture(
                &view,
                &folder,
                &folder_pidl,
                &[
                    native_column(TYPE, SORT_ASCENDING),
                    native_column(NAME, SORT_ASCENDING),
                ],
            );
            let type_descending = set_sort_and_capture(
                &view,
                &folder,
                &folder_pidl,
                &[
                    native_column(TYPE, SORT_DESCENDING),
                    native_column(NAME, SORT_ASCENDING),
                ],
            );
            let mut ascending_groups = extension_groups(&type_ascending);
            let descending_groups = extension_groups(&type_descending);
            ascending_groups.reverse();
            assert_eq!(descending_groups, ascending_groups);

            let multiple = set_sort_and_capture(
                &view,
                &folder,
                &folder_pidl,
                &[
                    native_column(SIZE, SORT_ASCENDING),
                    native_column(NAME, SORT_DESCENDING),
                ],
            );
            assert_monotonic(&multiple, order_by_size, false);
            let size_tie = multiple
                .items
                .windows(2)
                .find(|pair| order_by_size(&pair[0].path) == order_by_size(&pair[1].path))
                .expect("fixture contains a size tie");
            assert_eq!(
                natural_path_cmp(&size_tie[0].path, &size_tie[1].path),
                Ordering::Greater
            );
            view.cast::<IShellView>()
                .expect("query Shell view")
                .SaveViewState()
                .expect("save fixture view state");

            drop(view);
            PostMessageW(Some(explorer_window), WM_CLOSE, WPARAM(0), LPARAM(0))
                .expect("close fixture Explorer window");
            wait_for_live_close(folder_pidl.as_ptr());
            explorer_launcher
                .wait()
                .expect("wait for Explorer launcher process");
            drop(folder_pidl);
            OleUninitialize();
        }

        fs::remove_dir_all(root).expect("remove fixture folder");
    }

    #[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
    enum SortValue {
        Time(SystemTime),
        Size(u64),
    }

    pub(super) fn test_directory(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "towavue-shell-{label}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .expect("clock is after Unix epoch")
                .as_nanos()
        ))
    }

    fn create_timed_file(path: &Path, size: usize, created_days: u64, modified_days: u64) {
        fs::write(path, vec![0_u8; size]).expect("create fixture file");
        let file = OpenOptions::new()
            .write(true)
            .open(path)
            .expect("open fixture file");
        let created = filetime(created_days);
        let modified = filetime(modified_days);
        // SAFETY: the borrowed std file handle remains valid for this call.
        unsafe {
            SetFileTime(
                HANDLE(file.as_raw_handle()),
                Some(&created),
                None,
                Some(&modified),
            )
            .expect("set fixture timestamps");
        }
    }

    fn filetime(days: u64) -> FILETIME {
        let ticks = ((20_000 + days) * 24 * 60 * 60 + 11_644_473_600) * 10_000_000;
        FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        }
    }

    unsafe fn wait_for_live_view(folder_pidl: *const ITEMIDLIST) -> (IFolderView2, HWND) {
        unsafe {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                pump_messages();
                if let Some(found) = matching_live_view(folder_pidl, None, &|| true) {
                    return found;
                }
                assert!(
                    Instant::now() < deadline,
                    "Explorer window discovery timed out"
                );
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    unsafe fn wait_for_live_close(folder_pidl: *const ITEMIDLIST) {
        unsafe {
            let deadline = Instant::now() + Duration::from_secs(5);
            while matching_live_view(folder_pidl, None, &|| true).is_some() {
                pump_messages();
                assert!(
                    Instant::now() < deadline,
                    "Explorer fixture window did not close"
                );
                thread::sleep(Duration::from_millis(50));
            }
        }
    }

    fn native_column(property: PROPERTYKEY, direction: SORTDIRECTION) -> SORTCOLUMN {
        SORTCOLUMN {
            propkey: property,
            direction,
        }
    }

    unsafe fn set_sort_and_capture(
        view: &IFolderView2,
        folder: &Path,
        folder_pidl: &OwnedPidl,
        columns: &[SORTCOLUMN],
    ) -> FolderSnapshot {
        unsafe { set_sort_and_capture_count(view, folder, folder_pidl, columns, 4) }
    }

    unsafe fn set_sort_and_capture_count(
        view: &IFolderView2,
        folder: &Path,
        folder_pidl: &OwnedPidl,
        columns: &[SORTCOLUMN],
        expected_count: usize,
    ) -> FolderSnapshot {
        unsafe {
            view.SetSortColumns(columns)
                .expect("set Shell sort columns");
            view.cast::<IShellView>()
                .expect("query Shell view")
                .Refresh()
                .expect("refresh Shell view");
            let settle = Instant::now() + Duration::from_millis(150);
            while Instant::now() < settle {
                pump_messages();
                thread::sleep(Duration::from_millis(10));
            }
            let expected = columns
                .iter()
                .copied()
                .map(sort_column)
                .collect::<Option<Vec<_>>>()
                .expect("valid test columns");
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                pump_messages();
                if let Some(snapshot) = capture_view(
                    view,
                    folder,
                    folder_pidl,
                    FolderSnapshotSource::PersistedShellView,
                    1,
                    &|| true,
                ) && snapshot.items.len() == expected_count
                    && snapshot.sort_columns == expected
                {
                    return snapshot;
                }
                assert!(Instant::now() < deadline, "Shell sort update timed out");
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    fn order_by_modified(path: &Path) -> SortValue {
        SortValue::Time(
            fs::metadata(path)
                .expect("read fixture metadata")
                .modified()
                .expect("read modified time"),
        )
    }

    fn order_by_created(path: &Path) -> SortValue {
        SortValue::Time(
            fs::metadata(path)
                .expect("read fixture metadata")
                .created()
                .expect("read creation time"),
        )
    }

    fn order_by_size(path: &Path) -> SortValue {
        SortValue::Size(fs::metadata(path).expect("read fixture metadata").len())
    }

    fn assert_monotonic(
        snapshot: &FolderSnapshot,
        value: fn(&Path) -> SortValue,
        descending: bool,
    ) {
        for pair in snapshot.items.windows(2) {
            let ordering = value(&pair[0].path).cmp(&value(&pair[1].path));
            if descending {
                assert!(
                    ordering != Ordering::Less,
                    "{} ({:?}) precedes {} ({:?}) in descending order",
                    pair[0].path.display(),
                    value(&pair[0].path),
                    pair[1].path.display(),
                    value(&pair[1].path)
                );
            } else {
                assert!(
                    ordering != Ordering::Greater,
                    "{} ({:?}) precedes {} ({:?}) in ascending order",
                    pair[0].path.display(),
                    value(&pair[0].path),
                    pair[1].path.display(),
                    value(&pair[1].path)
                );
            }
        }
    }

    fn extension_groups(snapshot: &FolderSnapshot) -> Vec<OsString> {
        let mut groups = Vec::new();
        for item in &snapshot.items {
            let extension = item
                .path
                .extension()
                .expect("fixture has an extension")
                .to_os_string();
            if groups.last() != Some(&extension) {
                assert!(!groups.contains(&extension), "type group is not contiguous");
                groups.push(extension);
            }
        }
        groups
    }
}
