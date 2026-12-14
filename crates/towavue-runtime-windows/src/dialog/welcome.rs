use super::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::Controls::{
    TASKDIALOG_NOTIFICATIONS, TDF_CALLBACK_TIMER, TDM_CLICK_BUTTON, TDM_ENABLE_BUTTON,
    TDM_NAVIGATE_PAGE, TDN_BUTTON_CLICKED, TDN_CREATED, TDN_NAVIGATED, TDN_TIMER,
};
use windows::Win32::UI::WindowsAndMessaging::SendMessageW;
use windows::core::HRESULT;

const BACK: i32 = 101;
const NEXT: i32 = 102;
const LAST: usize = 3;

/// Navigation and all native pointers stay on the dialog STA. An external
/// launch can dismiss the guide without sending cross-thread window messages.
pub fn show_welcome(
    language: Language,
    owner: Arc<impl HasWindowHandle + Send + Sync + 'static>,
    pages: [(String, String); 4],
    dismiss: Arc<AtomicBool>,
    notify: impl FnOnce(Result<(), DialogError>) + Send + 'static,
) -> Result<(), DialogError> {
    let parent = dialog_owner(owner.as_ref())?;
    start_dialog_worker(
        move || {
            let _owner = owner;
            // SAFETY: this worker owns the apartment until the modal returns.
            unsafe { OleInitialize(None) }?;
            let _apartment = DialogApartment;
            let labels = button_labels(
                language,
                [
                    (IDCANCEL.0, Text::GuideClose),
                    (BACK, Text::GuideBack),
                    (NEXT, Text::GuideNext),
                    (IDOK.0, Text::GuideFinish),
                ],
            );
            let [close, back, next, finish] = labels.each_ref().map(button_view);
            let guide = Guide {
                parent: HWND(parent as *mut _),
                title: wide(Text::CommandWelcome.in_language(language)),
                pages: pages.map(|(heading, content)| (wide(&heading), wide(&content))),
                buttons: [[close, back, next], [close, back, finish]],
                page: Cell::new(0),
                dismiss,
            };
            // SAFETY: the guide, buffers and retained owner live through every
            // navigation and callback in this synchronous TaskDialogIndirect.
            unsafe { TaskDialogIndirect(&guide.config(), None, None, None) }?;
            Ok(())
        },
        notify,
    )
}

struct Guide {
    parent: HWND,
    title: Vec<u16>,
    pages: [(Vec<u16>, Vec<u16>); 4],
    buttons: [[TASKDIALOG_BUTTON; 3]; 2],
    page: Cell<usize>,
    dismiss: Arc<AtomicBool>,
}

impl Guide {
    fn config(&self) -> TASKDIALOGCONFIG {
        let index = self.page.get();
        let (heading, body) = &self.pages[index];
        let last = index == LAST;
        let buttons = &self.buttons[usize::from(last)];
        TASKDIALOGCONFIG {
            cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
            hwndParent: self.parent,
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW
                | TDF_CALLBACK_TIMER,
            pszWindowTitle: PCWSTR(self.title.as_ptr()),
            pszMainInstruction: PCWSTR(heading.as_ptr()),
            pszContent: PCWSTR(body.as_ptr()),
            cButtons: buttons.len() as u32,
            pButtons: buttons.as_ptr(),
            nDefaultButton: if last { IDOK.0 } else { NEXT },
            pfCallback: Some(callback),
            lpCallbackData: self as *const Self as isize,
            ..Default::default()
        }
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    notification: TASKDIALOG_NOTIFICATIONS,
    button: WPARAM,
    _: LPARAM,
    context: isize,
) -> HRESULT {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: the guide is borrowed only on the owning STA. SendMessageW
        // can reenter this callback, so never hold a mutable borrow across it.
        let guide = unsafe { &*(context as *const Guide) };
        let page = guide.page.get();
        if notification == TDN_CREATED || notification == TDN_NAVIGATED {
            unsafe {
                SendMessageW(
                    hwnd,
                    TDM_ENABLE_BUTTON.0 as u32,
                    Some(WPARAM(BACK as usize)),
                    Some(LPARAM(isize::from(page != 0))),
                )
            };
        } else if notification == TDN_TIMER && guide.dismiss.load(Ordering::Acquire) {
            unsafe {
                SendMessageW(
                    hwnd,
                    TDM_CLICK_BUTTON.0 as u32,
                    Some(WPARAM(IDCANCEL.0 as usize)),
                    None,
                )
            };
        } else if notification == TDN_BUTTON_CLICKED {
            let destination = match button.0 as i32 {
                BACK => page.saturating_sub(1),
                NEXT => (page + 1).min(LAST),
                _ => return HRESULT(0),
            };
            guide.page.set(destination);
            let config = guide.config();
            // SAFETY: the message copies the config synchronously. Its referenced
            // strings, button arrays and callback data remain owned by the guide.
            unsafe {
                SendMessageW(
                    hwnd,
                    TDM_NAVIGATE_PAGE.0 as u32,
                    None,
                    Some(LPARAM(&config as *const _ as isize)),
                )
            };
            return HRESULT(1); // S_FALSE keeps this modal open.
        }
        HRESULT(0)
    }))
    .unwrap_or(HRESULT(0))
}
