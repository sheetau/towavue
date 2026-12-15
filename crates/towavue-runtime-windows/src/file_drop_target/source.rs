use super::*;
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK},
        Graphics::Gdi::HBITMAP,
        System::{
            Ole::{DROPEFFECT_SCROLL, DoDragDrop, IDropSource, IDropSource_Impl},
            SystemServices::{MK_LBUTTON, MK_RBUTTON},
        },
        UI::WindowsAndMessaging::{IDC_ARROW, LoadCursorW, SetCursor},
    },
    core::{BOOL, HRESULT},
};

// Use OLE directly. SHDoDragDrop left subsequent incoming Shell images on
// this STA with only an icon, even when their description was present.
pub(super) fn drag(data: &IDataObject) -> Result<()> {
    let source: IDropSource = Source(data.clone()).into();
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

#[implement(IDropSource, Agile = false)]
struct Source(IDataObject);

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
        // A new target or description can retain the same COPY effect. Let
        // the Shell paint its own copy badge and the target-supplied text.
        if copy_feedback(effect) && description::refresh_drag_window(&self.0) {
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

    #[test]
    fn cold_drag_has_an_independent_stock_bitmap() -> Result<()> {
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
        let source: IDropSource = Source(file_data(&std::env::current_exe()?)?).into();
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
