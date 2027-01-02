// The pane registers the inline editor's begin, cancel and save actions
// together. Cross-check the middle callback with the operation that takes
// the active editor. Never resolve a save handler as a cancellation.
use std::ffi::c_void;
use std::sync::OnceLock;

use super::lifecycle::{self, InlineEdit};
use super::{EDITS, Edit, Found, current, edited, x86_entry};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{self, Op, Target};

static CANCEL: OnceLock<usize> = OnceLock::new();

fn method(image: &Image, table: usize, index: usize) -> Option<usize> {
    let thunk = image.slot(table + index * size_of::<usize>(), Slots::InCode)?;
    let Op::Jump(Target::Direct(entry)) = ops::code(image, thunk, thunk + 16).first()?.op else {
        return None;
    };
    Some(entry)
}

pub(super) fn locate(image: &Image, found: &Found, close: usize) -> Option<usize> {
    x86_entry(image, close, 2).ok()?;
    let saves = image.functions_at_column(b"src/chat/pane_edit.rs", 40);
    let mut matches = image
        .functions_at_column(b"discord-desktop-chat/src/lib.rs", 7)
        .into_iter()
        .flat_map(|(start, end)| ops::code(image, start, end))
        .filter_map(|ins| {
            let Op::Address { target: table, .. } = ins.op else {
                return None;
            };
            if method(image, table, 2) != Some(found.begin) || method(image, table, 3) != Some(close) {
                return None;
            }
            let save = method(image, table, 4)?;
            let bounds = saves.iter().find(|&&(start, _)| start == save && save != close)?;
            (edited(image, *bounds).ok()? == found.state).then_some(close)
        });
    let entry = matches.next()?;
    matches.next().is_none().then_some(entry)
}

pub(super) fn install(image: &Image, found: &Found, close: usize) {
    if let Some(entry) = locate(image, found, close) {
        let _ = CANCEL.set(entry);
    }
}

pub(crate) fn available() -> bool {
    CANCEL.get().is_some()
}

pub(crate) struct Request(Edit);

impl Request {
    pub(crate) fn capture(channel: u64, pane: u64, message: u64, drawn: InlineEdit) -> Option<Self> {
        let InlineEdit::Active {
            message: target,
            editor,
        } = drawn
        else {
            return None;
        };
        if message != target {
            return None;
        }
        let (_, edit) = EDITS.lock().unwrap_or_else(|err| err.into_inner()).of_editor(editor)?;
        (edit.channel == channel
            && edit.pane == pane
            && edit.message == message
            && edit.account == crate::api::state::account_generation())
        .then_some(Self(edit))
    }

    fn applies(&self, pane: u64, live: Option<InlineEdit>, current: Option<Edit>) -> bool {
        self.0.pane == pane
            && current == Some(self.0)
            && live
                == Some(InlineEdit::Active {
                    message: self.0.message,
                    editor: self.0.editor,
                })
    }

    /// # Safety
    /// The caller leases the original mounted channel's pane and Context on GPUI.
    pub(crate) unsafe fn run(&self, pane: *mut c_void, cx: *mut c_void) {
        let Some(&entry) = CANCEL.get() else { return };
        // SAFETY: the Context begins with App and the pane's entity id.
        let view = unsafe { cx.cast::<u64>().add(1).read_unaligned() };
        // SAFETY: the pane stays leased while checking the edit and invoking the action.
        let live = unsafe { lifecycle::writable(pane.cast()) };
        if !self.applies(view, live, current(self.0.ticket)) {
            return;
        }
        // SAFETY: locate verifies the two-argument cancel action and its
        // exact edit state. No slot lock is held during the native callback.
        let close: extern "C-unwind" fn(*mut c_void, *mut c_void) = unsafe { std::mem::transmute(entry) };
        close(pane, cx);
        // SAFETY: the pane remains leased through the callback. Remove only
        // the ticket just closed, never a newer native edit on the same row.
        if unsafe { lifecycle::observed(pane.cast()) } == Some(InlineEdit::Idle) {
            let mut edits = EDITS.lock().unwrap_or_else(|err| err.into_inner());
            if let Some((slot, edit)) = edits.of_editor(self.0.editor)
                && edit == self.0
            {
                edits.places[slot] = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_rejects_a_stale_ticket_pane_or_reopened_inline_editor() {
        let edit = Edit {
            ticket: 1,
            account: 2,
            pane: 3,
            channel: 4,
            message: 5,
            editor: 6,
        };
        let action = Request(edit);
        let open = Some(InlineEdit::Active { message: 5, editor: 6 });
        assert!(action.applies(3, open, Some(edit)));
        assert!(!action.applies(3, open, None));
        assert!(!action.applies(4, open, Some(edit)));
        assert!(!action.applies(3, open, Some(Edit { ticket: 2, ..edit })));
        assert!(!action.applies(3, open, Some(Edit { account: 3, ..edit })));
        assert!(!action.applies(3, open, Some(Edit { channel: 5, ..edit })));
        for stale in [
            None,
            Some(InlineEdit::Idle),
            Some(InlineEdit::Active { message: 5, editor: 7 }),
            Some(InlineEdit::Active { message: 6, editor: 6 }),
        ] {
            assert!(!action.applies(3, stale, Some(edit)));
        }
    }
}
