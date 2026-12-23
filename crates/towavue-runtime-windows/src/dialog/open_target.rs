use windows::Win32::Foundation::S_FALSE;
use windows::Win32::UI::Shell::{
    CDCS_ENABLEDVISIBLE, CDCS_VISIBLE, FDE_OVERWRITE_RESPONSE, FDE_SHAREVIOLATION_RESPONSE,
    FDEOR_DEFAULT, FDESVR_DEFAULT, IFileDialog, IFileDialogCustomize, IFileDialogEvents,
    IFileDialogEvents_Impl, IFileOpenDialog, IShellItem,
};
use windows::core::{Interface, Ref};

pub(super) const OPEN_TARGET: u32 = 100;
pub(super) const SAME_TAB: u32 = 2;

fn set_same_tab(dialog: &IFileDialog, count: u32) -> windows_core::Result<()> {
    let state = if count > 1 {
        CDCS_VISIBLE
    } else {
        CDCS_ENABLEDVISIBLE
    };
    // SAFETY: the split button exists for the lifetime of this subscription.
    unsafe {
        dialog
            .cast::<IFileDialogCustomize>()?
            .SetControlItemState(OPEN_TARGET, SAME_TAB, state)
    }
}

// Only regular tabs subscribe. Reference accepts a batch for placement.
#[windows::core::implement(IFileDialogEvents, Agile = false)]
pub(super) struct OpenEvents;

impl IFileDialogEvents_Impl for OpenEvents_Impl {
    fn OnFileOk(&self, dialog: Ref<IFileDialog>) -> windows_core::Result<()> {
        let dialog = dialog.ok()?;
        // SAFETY: GetResults is valid during OnFileOk. Quoted filenames typed
        // into the edit box may not have generated a view selection event.
        unsafe {
            let controls = dialog.cast::<IFileDialogCustomize>()?;
            if controls.GetSelectedControlItem(OPEN_TARGET).ok() == Some(SAME_TAB)
                && dialog.cast::<IFileOpenDialog>()?.GetResults()?.GetCount()? > 1
            {
                set_same_tab(dialog, 2)?;
                return Err(windows_core::Error::from_hresult(S_FALSE));
            }
        }
        Ok(())
    }
    fn OnFolderChanging(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn OnFolderChange(&self, _: Ref<IFileDialog>) -> windows_core::Result<()> {
        Ok(())
    }
    fn OnSelectionChange(&self, dialog: Ref<IFileDialog>) -> windows_core::Result<()> {
        let dialog = dialog.ok()?;
        // SAFETY: Shell owns the active dialog on this STA. A transient empty
        // selection (including during folder navigation) permits one filename.
        let count = unsafe {
            dialog
                .cast::<IFileOpenDialog>()?
                .GetSelectedItems()
                .and_then(|items| items.GetCount())
                .unwrap_or(0)
        };
        set_same_tab(dialog, count)
    }
    fn OnTypeChange(&self, _: Ref<IFileDialog>) -> windows_core::Result<()> {
        Ok(())
    }
    fn OnShareViolation(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<FDE_SHAREVIOLATION_RESPONSE> {
        Ok(FDESVR_DEFAULT)
    }
    fn OnOverwrite(
        &self,
        _: Ref<IFileDialog>,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<FDE_OVERWRITE_RESPONSE> {
        Ok(FDEOR_DEFAULT)
    }
}
