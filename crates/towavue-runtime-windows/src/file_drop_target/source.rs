use super::*;
use windows::{
    Win32::{
        Foundation::{DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK},
        System::{
            Ole::{DoDragDrop, IDropSource, IDropSource_Impl},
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

#[implement(IDropSource, Agile = false)]
struct Source(IDataObject);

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
        if effect == DROPEFFECT_COPY && description::refresh_drag_window(&self.0) {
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
