// The inline editor and the ordinary composer are separate GPUI entities.
// Read the same option Phoenix takes on close, including its empty variant.
// Only the target message id may leave Rust.
use std::ops::ControlFlow;
use std::sync::OnceLock;

use super::{Found, State, cancel};
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::Image;
use crate::utils::ops::{Op, Operand};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InlineEdit {
    Idle,
    Active { message: u64, editor: u64 },
}

struct Layout {
    close: usize,
    pane: usize,
    borrow: usize,
    message: usize,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();

// Cross-check the save layout independently against the operation that
// borrows the pane state exclusively, takes the message and editor together
// and clears just the low editor word. Stale message bytes survive a close.
fn locate(image: &Image, fields: &State) -> Option<Layout> {
    let source = Holder::Loaded {
        from: Root::Argument(0),
        offset: fields.pane as i64,
    };
    let message = fields.message as i64;
    let mut found = image
        .functions_at_column(b"src/chat/pane_edit.rs", 35)
        .into_iter()
        .filter_map(|(start, end)| {
            let mut borrow = None;
            let mut target = false;
            let mut editor = false;
            flow::walk(image, start, end, |ins, state| {
                let field = |mem, size| match state.load(mem, 0, size) {
                    Value::Loaded { from, offset, .. } if from == source => Some(offset),
                    _ => None,
                };
                match ins.op {
                    Op::Store {
                        src: Operand::Imm(-1),
                        mem,
                        size: 8,
                        ..
                    } => {
                        borrow = field(mem, 8).filter(|offset| (0..message).contains(offset));
                    }
                    Op::Load { mem, size: 8, .. } if borrow.is_some() => target |= field(mem, 8) == Some(message),
                    Op::Load { mem, size: 4, .. } if target => editor |= field(mem, 4) == Some(message + 8),
                    Op::Store {
                        src: Operand::Imm(0),
                        mem,
                        size: 4,
                        ..
                    } if editor && field(mem, 4) == Some(message + 8) => {
                        return ControlFlow::Break(borrow);
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            })?
            .map(|borrow| (start, borrow as usize))
        });
    let (close, borrow) = found.next()?;
    found.next().is_none().then_some(Layout {
        close,
        pane: fields.pane,
        borrow,
        message: fields.message,
    })
}

pub(super) fn install(image: &Image, found: &Found) -> bool {
    let Some(layout) = locate(image, &found.state) else {
        return false;
    };
    cancel::install(image, found, layout.close);
    LAYOUT.set(layout).is_ok()
}

/// # Safety
/// The caller borrows this channel's live ChatPaneView on the app thread.
pub(crate) unsafe fn observed(pane: *const u8) -> Option<InlineEdit> {
    // SAFETY: the caller leases the live pane on GPUI.
    unsafe { inspect(pane, false) }
}

/// # Safety
/// The caller leases this channel's live ChatPaneView on the app thread.
pub(crate) unsafe fn writable(pane: *const u8) -> Option<InlineEdit> {
    // SAFETY: native begin and cancel require a fresh exclusive borrow.
    unsafe { inspect(pane, true) }
}

unsafe fn inspect(pane: *const u8, editing: bool) -> Option<InlineEdit> {
    let layout = LAYOUT.get()?;
    // SAFETY: the pane owns the state pointer located in both the save and close paths.
    let state = unsafe { pane.add(layout.pane).cast::<*const u8>().read_unaligned() };
    if state.is_null() {
        return None;
    }
    // SAFETY: the state remains alive until the pane borrow ends.
    unsafe { layout.read(state, editing) }
}

impl Layout {
    unsafe fn read(&self, state: *const u8, editing: bool) -> Option<InlineEdit> {
        // SAFETY: both paths use the same RefCell. The app thread cannot
        // re-enter while these scalar fields are read.
        unsafe {
            let borrowed = state.add(self.borrow).cast::<isize>().read_unaligned();
            if borrowed < 0 || (editing && borrowed != 0) {
                return None;
            }
            let target = state.add(self.message).cast::<u64>();
            let editor = target.add(1);
            if editor.cast::<u32>().read_unaligned() == 0 {
                return Some(InlineEdit::Idle);
            }
            let message = target.read_unaligned();
            extensions::is_snowflake(message).then(|| InlineEdit::Active {
                message,
                editor: editor.read_unaligned(),
            })
        }
    }
}

#[cfg(test)]
pub(crate) fn tested_chat_state(image: &Image) -> (usize, usize) {
    let found = super::locate(image, 0x50).unwrap();
    let layout = locate(image, &found.state).expect("chat state shared by save and close");
    (layout.pane, layout.borrow)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_editor_distinguishes_a_close_from_an_unreadable_or_replaced_target() {
        let layout = Layout {
            close: 0,
            pane: 0,
            borrow: 0,
            message: 8,
        };
        let message = 123_456_789_012_345_678;
        let editor = (7_u64 << 32) | 8;
        let read = |words: [u64; 3]| {
            // SAFETY: three words cover the borrow, message and editor offsets above.
            unsafe { layout.read(words.as_ptr().cast(), false) }
        };
        assert_eq!(read([u64::MAX, message, editor]), None);
        assert_eq!(read([0, 0, editor]), None);
        assert_eq!(read([0, message, editor]), Some(InlineEdit::Active { message, editor }));
        assert_eq!(read([1, message, editor]), Some(InlineEdit::Active { message, editor }));
        let borrowed = [1, message, editor];
        // SAFETY: same layout, but an outstanding read now prevents mutation.
        assert_eq!(unsafe { layout.read(borrowed.as_ptr().cast(), true) }, None);
        assert_eq!(read([0, message, editor & !0xffff_ffff]), Some(InlineEdit::Idle));
        assert_ne!(read([0, message, editor]), read([0, message, editor + 1]));
    }

    #[test]
    fn native_close_clears_the_same_editor_that_save_reads() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = super::super::locate(&image, 0x50).unwrap();
        use crate::utils::pins::{Offset, Pins};
        let layout = locate(&image, &found.state).expect("missing matching editor close and borrow guard");
        let mut pins = Pins::open(&image, "composer_edit");
        pins.pin("borrow_offset", Offset(layout.borrow));
        let close = cancel::locate(&image, &found, layout.close).expect("missing native cancel method");
        pins.address("cancel", close);
        assert!(cancel::locate(&image, &found, found.begin).is_none());
        let wrong = State {
            message: found.state.message + 8,
            ..found.state
        };
        assert!(locate(&image, &wrong).is_none());
    }
}
