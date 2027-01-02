// The preview queries a single pending sticker for this channel. Borrow its
// original result during draw and retain just the ID. A deferred submit must
// query again because the selection can change before the next draw.
use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::ops::ControlFlow;
use std::sync::OnceLock;

use serde_json::{Value as Json, json};

use super::{Access, DRAW, Removal};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::composer::loaded;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::plugin_api::composer) enum Sticker {
    Unknown,
    Empty,
    Selected(u64),
}

impl Sticker {
    pub(in crate::plugin_api::composer) fn describe(self) -> Json {
        match self {
            Self::Unknown => Json::Null,
            Self::Empty => json!([]),
            Self::Selected(id) => json!([id.to_string()]),
        }
    }
}

// String, ID and format. The absent variant initializes only the first word.
type Record = [u64; 5];
type Query = extern "C-unwind" fn(*mut Record, *mut c_void, u64) -> *mut Record;
type DropName = extern "C-unwind" fn(*mut Record);

struct Preview {
    site: usize,
    getter: usize,
    release: usize,
    id: usize,
}

static PREVIEW: OnceLock<Preview> = OnceLock::new();

impl Preview {
    /// # Safety
    /// This is a live result from this preview's channel query.
    unsafe fn read(&self, out: *const Record) -> Option<Sticker> {
        // SAFETY: the submit validator tests this word before using any other field.
        if unsafe { out.cast::<u64>().read() } == u64::MAX {
            return Some(Sticker::Empty);
        }
        // SAFETY: locate checks both the query's ID store and preview's ID load.
        let id = unsafe { out.cast::<u8>().add(self.id).cast::<u64>().read_unaligned() };
        (id != 0).then_some(Sticker::Selected(id))
    }
}

extern "C-unwind" fn observe(out: *mut Record, client: *mut c_void, channel: u64) -> *mut Record {
    let preview = PREVIEW.get().expect("registered before the draw is redirected");
    // SAFETY: locate validates the query signature at the preview and validator.
    let query: Query = unsafe { std::mem::transmute(preview.getter) };
    let result = query(out, client, channel);
    if result == out {
        DRAW.with_borrow_mut(|frame| {
            if let Some(frame) = frame.as_mut().filter(|frame| frame.channel == channel) {
                // SAFETY: Phoenix retains ownership of the result and drops it after preview.
                frame.sticker = unsafe { preview.read(out) }.unwrap_or(Sticker::Unknown);
            }
        });
    }
    result
}

impl Removal {
    /// # Safety
    /// The pane and Context are leased by the submit action on the app thread.
    pub(in crate::plugin_api::composer) unsafe fn sticker(
        &self,
        pane: *mut c_void,
        cx: *mut c_void,
        channel: u64,
    ) -> Option<Sticker> {
        let Some(preview) = PREVIEW.get() else {
            return Some(Sticker::Unknown);
        };
        // SAFETY: the same channel variant gates the attachment query.
        if unsafe { self.channel(pane.cast()) } != Some(channel) {
            return None;
        }
        // SAFETY: both queries use these same Context and client accessors.
        let context: Access = unsafe { std::mem::transmute(self.context) };
        let client: Access = unsafe { std::mem::transmute(self.client) };
        let query: Query = unsafe { std::mem::transmute(preview.getter) };
        let release: DropName = unsafe { std::mem::transmute(preview.release) };
        let mut out = MaybeUninit::<Record>::uninit();
        if query(out.as_mut_ptr(), client(context(cx)), channel) != out.as_mut_ptr() {
            return None;
        }
        // SAFETY: this call owns the query result. Release every present name,
        // including one with an invalid ID, exactly as the validator does.
        let sticker = unsafe { preview.read(out.as_ptr()) };
        if sticker != Some(Sticker::Empty) {
            release(out.as_mut_ptr());
        }
        sticker
    }
}

// The native preview passes the sticker's ID and adjacent format byte to its
// media renderer. Both loads must be through the same borrowed record.
fn preview_id(image: &Image, preview: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(preview)?;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(_) = ins.op
            && let Value::Loaded {
                from:
                    source @ Holder::Loaded {
                        from: Root::Argument(1),
                        ..
                    },
                offset,
                size: 8,
            } = state.argument(3)
            && offset >= 0
            && loaded(state.argument(4), source) == Some((offset + 8, 1))
        {
            return ControlFlow::Break(offset as usize);
        }
        ControlFlow::Continue(())
    })
}

// The getter looks up the third argument as a channel key. On a hit it
// clones the name and copies the ID and format from the returned entry.
fn copies_record(image: &Image, getter: usize, id: usize) -> bool {
    let Some((start, end)) = image.function_bounds(getter) else {
        return false;
    };
    let mut lookup = None;
    let mut absent = false;
    let mut copied = false;
    let mut extent = 0;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op
            && state.pointee(state.argument(1)) == Value::Argument(2)
        {
            lookup = Some(at);
        }
        if let Op::Store { mem, size, src, .. } = ins.op
            && let Some((offset, _)) = loaded(state.load(mem, 0, size), Holder::Argument(0))
        {
            extent = extent.max(offset + i64::from(size));
            let value = state.operand(src);
            absent |= offset == 0 && size == 8 && value == Value::Constant(u64::MAX);
            copied |= lookup.is_some()
                && size == 8
                && offset == id as i64
                && loaded(value, Holder::Returned(lookup)) == Some((offset, 8));
        }
        ControlFlow::<()>::Continue(())
    });
    absent && copied && extent == size_of::<Record>() as i64
}

// The submit validator uses the query only to test presence. Its first
// conditional drop must release that same local, using the preview's drop.
fn validates_presence(image: &Image, getter: usize, release: usize, caller: usize) -> bool {
    let Some((start, end)) = image.function_bounds(caller) else {
        return false;
    };
    let mut output = None;
    let mut tested = false;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(at)) = ins.op {
            if at == getter
                && let Value::Stack(out) = state.argument(0)
                && state.argument(1) == Value::Argument(1)
                && state.argument(2) == Value::Argument(2)
            {
                output = Some(out);
            } else {
                return ControlFlow::Break(
                    tested && at == release && output.map(Value::Stack) == Some(state.argument(0)),
                );
            }
        }
        if let Some(out) = output
            && let Some(test) = state.test(ins)
        {
            tested |= test.rhs == Value::Constant(u64::MAX) && loaded(test.lhs, Holder::Stack) == Some((out, 8));
        }
        ControlFlow::Continue(())
    })
    .unwrap_or(false)
}

fn locate(image: &Image, composer: usize, action: &Removal) -> Result<Preview, String> {
    if !functions_referencing(image, b"chat-sticker-preview-remove").contains(&composer) {
        return Err("composer sticker preview unavailable".into());
    }
    let previews = functions_referencing(image, b"GUILD_STICKER_A11Y_REMOVE_STICKER");
    let calls = image.branches_of(composer, Callees::CALLS);
    let mut draws = calls.windows(2).filter(|pair| previews.contains(&pair[0].1));
    let draw = draws
        .next()
        .filter(|_| draws.next().is_none())
        .ok_or("sticker preview call missing or ambiguous")?;
    let release = draw[1].1;
    let id = preview_id(image, draw[0].1)
        .filter(|&id| id + 16 == size_of::<Record>())
        .ok_or("sticker preview ID or format missing")?;
    let mut queries = calls.windows(3).filter_map(|group| {
        let (site, getter) = group[2];
        (group[0].1 == action.context
            && group[1].1 == action.client
            && site < draw[0].0
            && copies_record(image, getter, id)
            && image
                .call_refs(getter)
                .into_iter()
                .any(|caller| caller != site && validates_presence(image, getter, release, caller)))
        .then_some((site, getter))
    });
    let (site, getter) = queries
        .next()
        .filter(|_| queries.next().is_none())
        .ok_or("sticker query or release missing or ambiguous")?;
    for (entry, count) in [(getter, 3), (release, 1)] {
        arguments::forwards(image, entry, count).map_err(|err| err.describe("pending sticker"))?;
    }
    Ok(Preview {
        site,
        getter,
        release,
        id,
    })
}

pub(super) fn install(image: &Image, composer: usize, action: &Removal) -> Result<(), String> {
    let preview = locate(image, composer, action)?;
    replace_direct_call(
        image,
        preview.site,
        preview.getter,
        observe as *const () as usize,
        || PREVIEW.set(preview).map_err(|_| "sticker query already registered"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_the_selected_sticker_id_or_the_absent_sentinel() {
        let preview = Preview {
            site: 0,
            getter: 0,
            release: 0,
            id: 24,
        };
        let mut out = MaybeUninit::<Record>::uninit();
        // SAFETY: initialize only the absent sentinel. The reader may not touch the ID.
        unsafe {
            out.as_mut_ptr().cast::<u64>().write(u64::MAX);
            assert_eq!(preview.read(out.as_ptr()), Some(Sticker::Empty));
        }
        let id = 123_456_789_012_345_678;
        // SAFETY: synthetic records have the selected layout, including a nonzero format.
        unsafe {
            assert_eq!(preview.read(&[0, 1, 0, id, 4]), Some(Sticker::Selected(id)));
            assert_eq!(preview.read(&[0, 1, 0, 0, 4]), None);
        }
    }

    #[test]
    fn locates_pending_sticker_query_and_validation_drop() {
        use crate::utils::pins::{Offset, Pins, Size};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let tray = super::super::locate::tray(&image, composer).unwrap();
        let action = super::super::locate::removal(&image, composer, &tray).unwrap();
        let preview = locate(&image, composer, &action).unwrap();
        let mut pins = Pins::open(&image, "composer_stickers");
        pins.address("site", preview.site);
        pins.address("getter", preview.getter);
        pins.address("release", preview.release);
        pins.pin("id_offset", Offset(preview.id));
        pins.pin("result_size", Size(size_of::<Record>()));
    }
}
