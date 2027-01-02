// Phoenix's replacement path collapses the selection through the same editor
// method as its range actions. It adjusts protected spans and notifies the view.
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::OnceLock;

use serde_json::json;

use super::{Composer, DRAFTS, EDITOR_TYPE, EDITS, Edits, FIELDS, PANES, loaded, queue_window_edit, window_target};
use crate::patches::open_channel;
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

type Set = extern "C-unwind" fn(*mut c_void, usize, usize, *mut c_void);
static SET: OnceLock<Set> = OnceLock::new();

fn locate(image: &Image, text: usize, edits: &Edits) -> Result<usize, String> {
    let notifiers = image.functions_at_column(b"components/rich_text/state.rs", 40);
    let mut methods = image.callees(edits.replace, Callees::CALLS);
    methods.sort_unstable();
    methods.dedup();
    methods.retain(|&at| {
        let Some((start, end)) = image.function_bounds(at) else {
            return false;
        };
        let mut reads = [false; 2];
        let mut writes = [false; 2];
        flow::walk(image, start, end, |ins, state| {
            let field = |mem| loaded(state.load(mem, 0, 8), Holder::Argument(0)).map(|(at, _)| at as usize);
            match ins.op {
                Op::Load { mem, size: 8, .. } => {
                    reads[0] |= field(mem) == Some(text);
                    reads[1] |= field(mem) == Some(text + 8);
                }
                Op::Store { mem, size: 8, .. } => {
                    writes[0] |= field(mem) == Some(edits.selection);
                    writes[1] |= field(mem) == Some(edits.selection + 8);
                }
                Op::Jump(Target::Direct(to))
                    if reads == [true; 2]
                        && writes == [true; 2]
                        && state.argument(0) == Value::Argument(0)
                        && state.argument(1) == Value::Argument(3)
                        && notifiers.iter().any(|&(entry, _)| entry == to) =>
                {
                    return ControlFlow::Break(());
                }
                _ => {}
            }
            ControlFlow::Continue(())
        })
        .is_some()
    });
    let [set] = methods[..] else {
        return Err(format!("{} selection setters in the replacement path", methods.len()));
    };
    arguments::forwards(image, set, 4).map_err(|err| err.describe("set selection"))?;
    Ok(set)
}

fn byte_offset(text: &str, mut units: usize) -> Option<usize> {
    for (byte, ch) in text.char_indices() {
        if units == 0 {
            return Some(byte);
        }
        units = units.checked_sub(ch.len_utf16())?;
    }
    (units == 0).then_some(text.len())
}

fn range(text: &str, start: usize, end: usize) -> Option<[usize; 2]> {
    let length = end.checked_sub(start)?;
    let from = byte_offset(text, start)?;
    let selected = byte_offset(&text[from..], length)?;
    Some([from, from + selected])
}

fn snapshot(composer: Composer) -> Option<String> {
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    let pane = panes.get(&composer.handle[0])?;
    if pane.composer != composer || pane.marked || pane.selection.is_none() {
        return None;
    }
    let drafts = DRAFTS.lock().unwrap_or_else(|e| e.into_inner());
    Some(
        drafts
            .mounted
            .get(&composer.channel)
            .map(|draft| draft.text.clone())
            .unwrap_or_default(),
    )
}

/// # Safety
/// The editor is leased by the GPUI update for the duration of this check.
unsafe fn unchanged(state: *mut u8, text: usize, marked: usize, draft: &str) -> bool {
    // SAFETY: the native paste handler reads the marked-range tag from the same editor.
    if unsafe { state.add(marked).read() } != 0 {
        return false;
    }
    // SAFETY: the text belongs to the leased state. The snapshot bounds the read.
    let [ptr, len] = unsafe { state.add(text).cast::<[usize; 2]>().read_unaligned() };
    ptr != 0 && len == draft.len() && unsafe { std::slice::from_raw_parts(ptr as *const u8, len) } == draft.as_bytes()
}

pub(super) fn install(image: &Image, text: usize, edits: &Edits) -> Result<(), String> {
    let method = locate(image, text, edits)?;
    // SAFETY: locate checked the editor, its range stores, the forwarded Context and the argument count.
    SET.set(unsafe { std::mem::transmute::<usize, Set>(method) })
        .map_err(|_| "selection setter already installed".to_owned())?;
    natives::register_scoped("setComposerSelection", |args, scope| {
        let (Some(composer), Some(start), Some(end), Some(&set), Some(fields), Some(edits)) = (
            window_target(args),
            args[1].as_u64(),
            args[2].as_u64(),
            SET.get(),
            FIELDS.get(),
            EDITS.get(),
        ) else {
            return Ok(json!(false));
        };
        let Some(draft) = snapshot(composer) else {
            return Ok(json!(false));
        };
        let Some([from, to]) = range(&draft, start as usize, end as usize) else {
            return Ok(json!(false));
        };
        queue_window_edit(composer, scope, move |app, _| {
            open_channel::update(app, composer.handle, EDITOR_TYPE, |state, cx| {
                // SAFETY: update leases this RichTextState and its Context. The byte range
                // belongs to the same draft and cannot interrupt an IME composition.
                if unsafe { unchanged(state.cast(), fields.text, edits.marked_tag, &draft) } {
                    set(state, from, to, cx);
                }
            });
        })?;
        Ok(json!(true))
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_roundtrips_carets_and_surrogate_pairs() {
        let text = "a🦀é";
        for valid in [[0, 0], [1, 1], [1, 3], [3, 4], [4, 4], [0, 4]] {
            let bytes = range(text, valid[0], valid[1]).unwrap();
            assert_eq!(super::super::selection_offsets(text, bytes), Some(valid));
        }
        assert_eq!(range("", 0, 0), Some([0, 0]));
        for [start, end] in [[1, 2], [2, 3], [2, 2], [4, 3], [0, 5], [0, usize::MAX]] {
            assert_eq!(range(text, start, end), None);
        }
    }

    #[test]
    fn selection_rechecks_live_text_and_marked_range() {
        let text = "abc";
        let check = |marked: u8, draft: &str| {
            let mut editor = [text.as_ptr() as usize, text.len(), marked as usize];
            // SAFETY: this test editor owns the two-word string view and a tag in the third word.
            unsafe { unchanged(editor.as_mut_ptr().cast(), 0, 2 * size_of::<usize>(), draft) }
        };
        assert!(check(0, "abc"));
        assert!(!check(1, "abc"));
        assert!(!check(0, "abd"));
        assert!(!check(0, "abcd"));
    }

    #[test]
    fn locates_native_editor_selection() {
        use crate::utils::pins::Pins;
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let fields = super::super::locate(&image).unwrap();
        let edits = super::super::locate_edits(&image, fields.text).unwrap();
        let method = locate(&image, fields.text, &edits).unwrap();
        let mut pins = Pins::open(&image, "composer_selection");
        pins.address("set", method);
    }
}
