use super::*;
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK},
        Graphics::Gdi::HBITMAP,
        System::{
            Ole::{
                DROPEFFECT_SCROLL, DoDragDrop, IDropSource, IDropSource_Impl, IDropSourceNotify,
                IDropSourceNotify_Impl,
            },
            SystemServices::{MK_LBUTTON, MK_RBUTTON},
        },
        UI::WindowsAndMessaging::{GetCursorPos, GetMessagePos, IDC_ARROW, LoadCursorW, SetCursor},
    },
    core::{BOOL, HRESULT},
};

// Use OLE directly. SHDoDragDrop left subsequent incoming Shell images on
// this STA with only an icon, even when their description was present.
pub(super) fn drag(path: &Path, data: &IDataObject) -> Result<()> {
    let source = Source::create(path, data);
    let mut effect = DROPEFFECT_NONE;
    // SAFETY: both COM objects and the output live through the synchronous
    // nested loop on the source window's STA. Cancellation is a success code.
    unsafe { DoDragDrop(data, &source, DROPEFFECT_COPY, &mut effect).ok() }
}

/// A cold Shell cache still needs an image to host the target's description.
/// The stock document icon does not inspect the dragged file.
pub(super) fn stock_document_bitmap() -> Result<HBITMAP> {
    use windows::Win32::UI::{
        Shell::{SHGSI_ICON, SHGetStockIconInfo, SHSTOCKICONINFO, SIID_DOCNOASSOC},
        WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO},
    };
    let mut stock = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    let mut info = ICONINFO::default();
    // SAFETY: SHGSI_ICON returns an owned icon. GetIconInfo makes independent
    // copies of its bitmaps. Only the color bitmap passes to the drag helper.
    unsafe {
        SHGetStockIconInfo(SIID_DOCNOASSOC, SHGSI_ICON, &mut stock)?;
        let result = GetIconInfo(stock.hIcon, &mut info);
        let _ = DestroyIcon(stock.hIcon);
        result?;
        let _ = DeleteObject(info.hbmMask.into());
    }
    if info.hbmColor.is_invalid() {
        Err(E_HANDLE.into())
    } else {
        Ok(info.hbmColor)
    }
}

fn cursor_position() -> POINT {
    let mut point = POINT::default();
    // SAFETY: both calls return screen coordinates. If the desktop is no
    // longer active, use the last message position on this window thread.
    unsafe {
        if GetCursorPos(&mut point).is_err() {
            let packed = GetMessagePos();
            point.x = packed as i16 as i32;
            point.y = (packed >> 16) as i16 as i32;
        }
    }
    point
}

#[implement(IDropSource, IDropSourceNotify, Agile = false)]
struct Source {
    transfer: IDataObject,
    image: Option<image::Feedback>,
    external_target: std::cell::Cell<bool>,
}

impl Source {
    fn create(path: &Path, data: &IDataObject) -> IDropSource {
        Self {
            transfer: data.clone(),
            image: image::Feedback::start(path),
            external_target: Default::default(),
        }
        .into()
    }
}

#[allow(non_snake_case)]
impl IDropSourceNotify_Impl for Source_Impl {
    fn DragEnterTarget(&self, target: HWND) -> Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        let mut pid = 0;
        // SAFETY: OLE supplies the registered target window for this callback.
        // Store no handle, and keep local rejection and empty space on OLE cursors.
        unsafe { GetWindowThreadProcessId(target, Some(&mut pid)) };
        self.external_target
            .set(pid != 0 && pid != std::process::id());
        Ok(())
    }

    fn DragLeaveTarget(&self) -> Result<()> {
        self.external_target.set(false);
        // A target can leave its message behind. Never show it over a
        // subsequent target that accepts copies without supplying text.
        description::write_description(&self.transfer, description::payload(None));
        Ok(())
    }
}

// Explorer can request scrolling alongside COPY, even over empty space.
// SCROLL alone does not signal acceptance.
fn copy_feedback(effect: DROPEFFECT) -> bool {
    effect & !DROPEFFECT_SCROLL == DROPEFFECT_COPY
}

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() || keys.contains(MK_RBUTTON) {
            DRAGDROP_S_CANCEL
        } else if keys.contains(MK_LBUTTON) {
            S_OK
        } else {
            DRAGDROP_S_DROP
        }
    }

    fn GiveFeedback(&self, effect: DROPEFFECT) -> HRESULT {
        // Only the image changes. DoDragDrop still offers COPY exclusively.
        if self.image.as_ref().is_some_and(|image| {
            image.update(
                &self.transfer,
                copy_feedback(effect),
                self.external_target.get(),
                cursor_position(),
            )
        }) {
            // SAFETY: the system owns this shared cursor. OLE controls the
            // pointer for the lifetime of this callback.
            unsafe {
                if let Ok(cursor) = LoadCursorW(None, IDC_ARROW) {
                    SetCursor(Some(cursor));
                    return S_OK;
                }
            }
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Shell::SHCreateDataObject;

    #[test]
    fn cold_drag_has_an_independent_stock_bitmap() -> Result<()> {
        let _fixture = SHELL_IMAGE_FIXTURE.lock().expect("Shell image fixture");
        // SAFETY: the test owns this bitmap and releases it on the same STA.
        unsafe {
            OleInitialize(None)?;
            let _apartment = Apartment;
            let bitmap = stock_document_bitmap()?;
            let mut info = BITMAP::default();
            let read = GetObjectW(
                bitmap.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut info).cast()),
            );
            assert!(DeleteObject(bitmap.into()).as_bool());
            assert!(read > 0 && info.bmWidth > 0 && info.bmHeight > 0);
        }
        Ok(())
    }

    #[test]
    fn leaving_a_target_forgets_its_folder_even_when_it_did_not_clear_it() -> Result<()> {
        // SAFETY: all interfaces stay on the test STA.
        unsafe { OleInitialize(None)? };
        let _apartment = Apartment;
        let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
        let source: IDropSource = Source {
            transfer: data.clone(),
            image: None,
            external_target: Default::default(),
        }
        .into();
        let notify: IDropSourceNotify = source.cast()?;
        let mut value = description::payload(Some("Copy to %1"));
        value.szInsert = description::payload(Some("Pictures")).szMessage;
        description::write_description(&data, value);
        assert_eq!(
            {
                description::read_description(&data)
                    .ok_or(E_INVALIDARG)?
                    .szInsert
            },
            { value.szInsert }
        );
        unsafe {
            notify.DragLeaveTarget()?;
        }
        let reset = description::read_description(&data).ok_or(E_INVALIDARG)?;
        assert_eq!({ reset.szMessage }, [0; 260]);
        assert_eq!({ reset.szInsert }, [0; 260]);
        Ok(())
    }

    #[test]
    fn shell_scrolling_preserves_the_target_copy_description() {
        use windows::Win32::System::Ole::{DROPEFFECT_LINK, DROPEFFECT_MOVE};
        for scroll in [DROPEFFECT_NONE, DROPEFFECT_SCROLL] {
            assert!(copy_feedback(DROPEFFECT_COPY | scroll));
            assert!(!copy_feedback(scroll));
            assert!(!copy_feedback(DROPEFFECT_LINK | scroll));
            assert!(!copy_feedback(DROPEFFECT_MOVE | scroll));
        }
    }

    #[test]
    fn source_releases_only_on_primary_up_and_allows_cancellation()
    -> std::result::Result<(), Box<dyn std::error::Error>> {
        // SAFETY: scope all COM references inside the fixture STA.
        unsafe { OleInitialize(None)? };
        let _apartment = Apartment;
        let source: IDropSource = Source {
            transfer: file_data(&std::env::current_exe()?)?,
            image: None,
            external_target: Default::default(),
        }
        .into();
        unsafe {
            assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
            assert_eq!(
                source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS::default()),
                DRAGDROP_S_DROP
            );
            assert_eq!(
                source.QueryContinueDrag(true, MK_LBUTTON),
                DRAGDROP_S_CANCEL
            );
            assert_eq!(
                source.QueryContinueDrag(false, MK_RBUTTON),
                DRAGDROP_S_CANCEL
            );
            assert_eq!(
                source.GiveFeedback(DROPEFFECT_NONE),
                DRAGDROP_S_USEDEFAULTCURSORS
            );
            assert_eq!(
                source.GiveFeedback(DROPEFFECT_COPY),
                DRAGDROP_S_USEDEFAULTCURSORS
            );
        }
        Ok(())
    }
}
