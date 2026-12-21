//! Keep the visual on its own message-pumping STA. A Shell target which
//! previously hosted a drag can clip text to the raw bitmap bounds. A helper
//! inside the source OLE loop can also retain an earlier target's caption.
use super::*;
use crate::shell::{ShellWake, pump_messages, spawn_worker};
use std::sync::Mutex;
use windows::Win32::UI::{
    Shell::{DROPDESCRIPTION, DROPIMAGE_NONE, SHCreateDataObject},
    WindowsAndMessaging::GetDesktopWindow,
};

#[derive(Clone, Copy)]
struct Frame {
    point: POINT,
    copy: bool,
    text: DROPDESCRIPTION,
}

impl Frame {
    fn bare_rejection(&self) -> bool {
        !self.copy && { self.text.r#type } == DROPIMAGE_NONE && { self.text.szMessage }[0] == 0
    }

    fn description(&self) -> DROPDESCRIPTION {
        // Even an empty DROPIMAGE_NONE description creates a white caption.
        // Clear it before entering the helper for a badge-only rejection.
        if self.bare_rejection() {
            description::payload(None)
        } else {
            self.text
        }
    }

    fn same_label(&self, other: &Self) -> bool {
        // DROPDESCRIPTION is packed. Copy the fields before comparing them.
        let fields = |d: DROPDESCRIPTION| (d.r#type, d.szMessage, d.szInsert);
        self.copy == other.copy && fields(self.text) == fields(other.text)
    }
}

#[derive(Default)]
struct State {
    pending: Option<Frame>,
    closed: bool,
    failed: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: ShellWake,
}

pub(super) struct Feedback(Arc<Shared>);

impl Feedback {
    pub(super) fn start(path: &Path) -> Option<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: ShellWake::new().ok()?,
        });
        let worker = Arc::clone(&shared);
        let path = path.to_path_buf();
        spawn_worker("towavue-drag-image", move || {
            if run(&path, &worker).is_err() {
                worker.state.lock().expect("drag image state").failed = true;
            }
        })
        .ok()?;
        Some(Self(shared))
    }

    pub(super) fn update(
        &self,
        transfer: &IDataObject,
        copy: bool,
        external: bool,
        point: POINT,
    ) -> bool {
        // GetData can reenter the source. Only owned coordinates, flags and
        // two bounded UTF-16 buffers cross the apartment boundary.
        let mut text = description::payload(None);
        if copy {
            if let Some(value) = description::read_description(transfer)
                && { value.r#type } != DROPIMAGE_NONE
            {
                text = value;
            }
        } else {
            // A rejected destination can supply a reason and an insertion
            // string. Never replay a previous folder's copy label on rejection.
            if external {
                text.r#type = DROPIMAGE_NONE;
            }
            if let Some(value) = description::read_description(transfer)
                && { value.r#type } == DROPIMAGE_NONE
            {
                text = value;
            }
        }
        {
            let mut state = self.0.state.lock().expect("drag image state");
            if state.failed {
                return false;
            }
            state.pending = Some(Frame { point, copy, text });
        }
        self.0.wake.signal();
        copy || external || { text.szMessage }[0] != 0
    }
}

impl Drop for Feedback {
    fn drop(&mut self) {
        // Never join a Shell extension from the UI thread. The Shell worker
        // registry retains the thread until its COM cleanup completes.
        self.0.state.lock().expect("drag image state").closed = true;
        self.0.wake.signal();
    }
}

fn run(path: &Path, shared: &Shared) -> Result<()> {
    // SAFETY: this thread creates, pumps and releases all image-side COM
    // objects. The file object is never sent here or used as image storage.
    unsafe { OleInitialize(None)? };
    let _apartment = Apartment;
    let item = file_item(path)?;
    let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
    attach_drag_image(&item, &data)?;
    let helper: IDropTargetHelper =
        unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)? };
    let mut shown: Option<Frame> = None;
    loop {
        shared.wake.wait();
        // SAFETY: dispatch this STA's Shell messages without holding a lock.
        unsafe { pump_messages() };
        let frame = {
            let mut state = shared.state.lock().expect("drag image state");
            if state.closed {
                break;
            }
            state.pending.take()
        };
        let Some(frame) = frame else {
            continue;
        };
        let effect = if frame.copy {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        // SAFETY: private Shell image only. Never issue a real drop from
        // this STA. OLE on the source thread owns file transfer and capture.
        unsafe {
            if shown.as_ref().is_none_or(|old| !old.same_label(&frame)) {
                if shown.is_some() {
                    helper.DragLeave()?;
                }
                if !description::write_description(&data, frame.description()) {
                    return Err(E_HANDLE.into());
                }
                // Shell coalesces repeated positions even on re-entry. Give
                // the image an initial movement without moving the pointer.
                let start = POINT {
                    x: frame.point.x.saturating_sub(1),
                    y: frame.point.y,
                };
                helper.DragEnter(GetDesktopWindow(), &data, &start, effect)?;
            }
            shown = Some(frame);
            if let Err(error) = helper.DragOver(&frame.point, effect) {
                let _ = helper.DragLeave();
                return Err(error);
            }
            let refreshed = if frame.bare_rejection() {
                description::show_rejection_badge(&data)
            } else {
                description::refresh_drag_window(&data)
            };
            if !refreshed {
                let _ = helper.DragLeave();
                return Err(E_HANDLE.into());
            }
        }
    }
    if shown.is_some() {
        // SAFETY: end the last successful visual entry on its owning STA.
        unsafe {
            helper.DragLeave()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_motion_can_reuse_an_unchanged_shell_label() {
        let mut frame = Frame {
            point: POINT::default(),
            copy: true,
            text: description::payload(Some("Copy to %1")),
        };
        frame.text.szInsert = description::payload(Some("Pictures")).szMessage;
        let mut next = frame;
        next.point.x = -30;
        assert!(frame.same_label(&next));
        next.text.szInsert = description::payload(Some("Desktop")).szMessage;
        assert!(!frame.same_label(&next));
        next = frame;
        next.copy = false;
        assert!(!frame.same_label(&next));
        next = frame;
        next.text = description::payload(Some("Open in a new tab"));
        assert!(!frame.same_label(&next));
    }

    #[test]
    fn pending_feedback_is_bounded_and_close_wakes_the_image_sta() -> Result<()> {
        // SAFETY: this fixture only inspects the source-side slot. No visual
        // is opened and the file object stays on the creating thread.
        unsafe { OleInitialize(None)? };
        let _apartment = Apartment;
        let transfer: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: ShellWake::new().expect("Shell event"),
        });
        let feedback = Feedback(shared.clone());
        description::publish(&transfer, Some("Open in a new tab"));
        assert!(feedback.update(&transfer, true, false, POINT::default()));
        assert!(!feedback.update(&transfer, false, false, POINT { x: 20, y: 15 }));
        let frame = shared
            .state
            .lock()
            .expect("slot")
            .pending
            .take()
            .expect("last motion");
        assert_eq!(frame.point.x, 20);
        assert!(!frame.copy);
        assert!(!frame.bare_rejection());
        assert_eq!({ frame.text.szMessage }, [0; 260]);
        assert!(feedback.update(&transfer, false, true, POINT::default()));
        let blocked = shared.state.lock().expect("slot").pending.expect("blocked");
        assert_eq!({ blocked.text.r#type }, DROPIMAGE_NONE);
        assert_eq!({ blocked.text.szMessage }, [0; 260]);
        assert!(blocked.bare_rejection());
        assert_eq!(
            { blocked.description().r#type },
            windows::Win32::UI::Shell::DROPIMAGE_INVALID
        );
        assert!(description::write_description(&transfer, blocked.text));
        assert!(feedback.update(&transfer, false, true, POINT::default()));
        assert!(
            shared
                .state
                .lock()
                .expect("slot")
                .pending
                .expect("explicit empty rejection")
                .bare_rejection()
        );
        let mut reason = description::payload(Some("Pin to %1"));
        reason.r#type = DROPIMAGE_NONE;
        reason.szInsert = description::payload(Some("Quick access")).szMessage;
        assert!(description::write_description(&transfer, reason));
        assert!(feedback.update(&transfer, false, true, POINT::default()));
        assert!(feedback.update(&transfer, false, false, POINT::default()));
        let rejected = shared
            .state
            .lock()
            .expect("slot")
            .pending
            .expect("rejected");
        assert!(!rejected.copy);
        assert!(!rejected.bare_rejection());
        assert!(!blocked.same_label(&rejected));
        assert_eq!({ rejected.description().r#type }, DROPIMAGE_NONE);
        assert_eq!({ rejected.text.szMessage }, { reason.szMessage });
        assert_eq!({ rejected.text.szInsert }, { reason.szInsert });
        assert!(feedback.update(&transfer, true, true, POINT::default()));
        let accepted = shared
            .state
            .lock()
            .expect("slot")
            .pending
            .expect("accepted");
        assert_eq!({ accepted.text.szMessage }, [0; 260]);
        shared.state.lock().expect("slot").failed = true;
        assert!(!feedback.update(&transfer, true, false, POINT::default()));
        drop(feedback);
        assert!(shared.state.lock().expect("slot").closed);
        Ok(())
    }
}
