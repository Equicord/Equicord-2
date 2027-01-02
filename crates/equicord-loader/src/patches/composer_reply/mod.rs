// The reply bar reads the pending reply into its own stack. Observe that one
// read and use the same fields its jump and mention buttons consume.

mod actions;

pub(crate) use actions::{Action, controls};

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::Mnemonic;

use super::locate::{functions_referencing, unique_caller_of, x86_code, x86_entry, x86_has_immediate};
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use crate::utils::ops::{self, Op, Operand, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub message: u64,
    pub mention: bool,
    pub can_mention: Option<bool>,
}

impl Reply {
    pub(crate) fn describe(self) -> serde_json::Value {
        serde_json::json!({
            "messageId": self.message.to_string(),
            "mention": self.mention,
            "canMention": self.can_mention,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Layout {
    message: usize,
    mention: usize,
}

struct Found {
    site: usize,
    getter: usize,
    layout: Layout,
    copied: usize,
    callbacks: Vec<usize>,
    jump: usize,
    toggle: usize,
}

static GETTER: AtomicUsize = AtomicUsize::new(0);
static LAYOUT: OnceLock<Layout> = OnceLock::new();

// Missing means the bar did not read this pane or returned invalid data.
// A witnessed empty variant must still invalidate a previous reply target.
type Observation = (usize, usize, Option<Reply>);

thread_local! {
    static OBSERVED: Cell<Option<Observation>> = const { Cell::new(None) };
}

pub(crate) struct Draw(Option<Observation>);

pub(crate) fn begin_draw() -> Draw {
    Draw(OBSERVED.take())
}

impl Drop for Draw {
    fn drop(&mut self) {
        OBSERVED.set(self.0);
    }
}

pub(crate) fn observed(pane: usize, cx: usize) -> Option<Option<Reply>> {
    let (source, context, reply) = OBSERVED.get()?;
    (source == pane && context == cx).then_some(reply)
}

type Get = extern "C-unwind" fn(*mut u8, usize, usize) -> *mut u8;

extern "C-unwind" fn observe(out: *mut u8, pane: usize, cx: usize) -> *mut u8 {
    // SAFETY: install publishes the checked three-argument getter before redirecting its caller.
    let get: Get = unsafe { std::mem::transmute(GETTER.load(Ordering::Acquire)) };
    let result = get(out, pane, cx);
    OBSERVED.set(None);
    if result != out {
        return result;
    }
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: the bar tests the first word before using this result. Both
        // field reads are checked against the bar's own copies by locate.
        let reply = unsafe {
            LAYOUT
                .get()
                .and_then(|layout| layout.read(out, controls().map(|actions| actions.can_mention)))
        };
        OBSERVED.set(reply.map(|reply| (pane, cx, reply)));
    });
    result
}

impl Layout {
    unsafe fn read(&self, out: *const u8, permission: Option<usize>) -> Option<Option<Reply>> {
        // SAFETY: the caller has the bar's initialized getter result. None initializes only its tag.
        unsafe {
            if out.cast::<u64>().read_unaligned() == u64::MAX {
                return Some(None);
            }
            let message = out.add(self.message).cast::<u64>().read_unaligned();
            let mention = out.add(self.mention).read();
            // The controls locator independently verifies the permission
            // flag. Older read-only layouts can still report the reply.
            let can_mention = match permission.map(|offset| out.add(offset).read()) {
                None => None,
                Some(flag @ 0..=1) => Some(flag == 1),
                _ => return None,
            };
            (extensions::is_snowflake(message) && mention <= 1).then_some(Some(Reply {
                message,
                mention: mention == 1,
                can_mention,
            }))
        }
    }
}

enum Field {
    Message(usize),
    Mention(usize),
}

fn field(image: &Image, callback: usize, getter: usize) -> Option<Field> {
    let (start, end) = image.function_bounds(callback)?;
    let mut result = None;
    let mut present = false;
    flow::walk(image, start, end, |ins, state| {
        match ins.op {
            Op::Call(Target::Direct(at))
                if at == getter
                    && state.argument(1) == Value::Argument(0)
                    && state.argument(2) == Value::Argument(1)
                    && let Value::Stack(out) = state.argument(0) =>
            {
                result = Some(out);
            }
            Op::Compare {
                lhs,
                rhs: Operand::Imm(-1),
            } if let Value::Loaded {
                from: Holder::Stack,
                offset,
                ..
            } = state.operand(lhs)
                && Some(offset) == result =>
            {
                present = true;
            }
            Op::Load { mem, dst, size, .. }
                if present
                    && let Some(out) = result
                    && let Value::Stack(offset) = state.address(mem, 0)
                    && offset > out =>
            {
                let field = (offset - out) as usize;
                if size == 1
                    && x86_code(image, ins.at, end).iter().any(|i| {
                        i.mnemonic() == Mnemonic::Xor
                            && i.op0_register().is_gpr8()
                            && ops::x86_reg(i.op0_register()) == Some(dst)
                            && x86_has_immediate(i, 1)
                    })
                {
                    return ControlFlow::Break(Field::Mention(field));
                }
            }
            Op::Call(_) if present => {
                if let Some(out) = result
                    && state.argument(0) == Value::Argument(0)
                    && let Value::Loaded {
                        from: Holder::Stack,
                        offset,
                        size: 8,
                    } = state.argument(2)
                    && offset > out
                    && state.argument(3) == Value::Argument(1)
                {
                    return ControlFlow::Break(Field::Message((offset - out) as usize));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
}

fn locate(image: &Image, composer: usize) -> Result<Found, String> {
    let buttons = functions_referencing(image, b"reply-bar-jump");
    let [buttons] = buttons.into_iter().collect::<Vec<_>>()[..] else {
        return Err("reply-bar-jump renderer not unique".into());
    };
    let bar = unique_caller_of(image, buttons, "reply bar")?;
    if unique_caller_of(image, bar, "reply bar composer")? != composer {
        return Err("reply bar is outside the composer".into());
    }
    let (_, end) = image.function_bounds(bar).ok_or("reply bar has no bounds")?;
    let mut get = None;
    let mut present = false;
    let mut copies = Vec::new();
    let mut fields = Vec::new();
    let mut callbacks = Vec::new();
    flow::walk::<()>(image, bar, end, |ins, state| {
        match ins.op {
            Op::Call(Target::Direct(target))
                if get.is_none()
                    && let Value::Stack(result) = state.argument(0)
                    && state.argument(1) == Value::Argument(1)
                    && state.argument(2) == Value::Argument(2) =>
            {
                get = Some((ins.at, target, result));
            }
            Op::Compare {
                lhs,
                rhs: Operand::Imm(-1),
            } if let Value::Loaded {
                from: Holder::Stack,
                offset,
                size: 8,
            } = state.operand(lhs)
                && get.is_some_and(|(_, _, result)| result == offset) =>
            {
                present = true;
            }
            Op::Load { mem, size, .. }
                if present
                    && let Some((_, _, result)) = get
                    && let Value::Stack(at) = state.address(mem, 0)
                    && at > result =>
            {
                copies.push((at - result) as usize..(at - result) as usize + size as usize);
            }
            Op::Call(_) => present = false,
            Op::Address { target, .. }
                if image.function_start(target) == Some(target)
                    && let Some((_, getter, _)) = get =>
            {
                callbacks.push(target);
                if let Some(found) = field(image, target, getter) {
                    fields.push((target, found));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    let (site, getter, _) = get.ok_or("reply getter unavailable")?;
    let [(jump, Field::Message(message)), (toggle, Field::Mention(mention))] = fields[..] else {
        return Err("reply bar actions unavailable or ambiguous".into());
    };
    if !copies
        .iter()
        .any(|range| range.contains(&message) && range.contains(&(message + 7)))
        || !copies.iter().any(|range| range.contains(&mention))
    {
        return Err("reply fields do not match the renderer".into());
    }
    Ok(Found {
        site,
        getter: x86_entry(image, getter, 3)?,
        layout: Layout { message, mention },
        copied: copies.iter().map(|range| range.end).max().unwrap_or_default(),
        callbacks,
        jump,
        toggle,
    })
}

pub(crate) fn install(image: &Image, composer: usize, editor: usize) -> Result<(), String> {
    let found = locate(image, composer)?;
    replace_direct_call(image, found.site, found.getter, observe as *const () as usize, || {
        LAYOUT.set(found.layout).map_err(|_| "reply hook already installed")?;
        GETTER.store(found.getter, Ordering::Release);
        Ok(())
    })?;
    if let Err(error) = actions::install(image, &found, editor) {
        crate::log(&format!("composer: reply controls unavailable, {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn reply_capture_is_scoped_to_one_draw_of_one_pane() {
        let reply = Reply {
            message: 100_000_000_000_000_001,
            mention: false,
            can_mention: Some(true),
        };
        let outer = begin_draw();
        OBSERVED.set(Some((1, 2, Some(reply))));
        assert_eq!(observed(1, 2), Some(Some(reply)));
        assert_eq!(observed(1, 3), None);
        assert_eq!(observed(3, 2), None);
        {
            let _inner = begin_draw();
            assert_eq!(observed(1, 2), None);
            let side = Reply {
                message: reply.message + 1,
                can_mention: Some(false),
                ..reply
            };
            OBSERVED.set(Some((3, 4, Some(side))));
            assert_eq!(observed(3, 4), Some(Some(side)));
            OBSERVED.set(Some((3, 4, None)));
            assert_eq!(observed(3, 4), Some(None));
            assert_eq!(observed(1, 2), None);
        }
        assert_eq!(observed(1, 2), Some(Some(reply)));
        drop(outer);
        assert_eq!(observed(1, 2), None);
    }

    #[test]
    fn only_a_present_reply_can_supply_an_id_and_mention() {
        let layout = Layout {
            message: 8,
            mention: 16,
        };
        let mut data = [0, 100_000_000_000_000_001u64, 1];
        // SAFETY: the test buffer contains all three fields at the offsets above.
        let read = |data: &[u64; 3]| unsafe { layout.read(data.as_ptr().cast(), Some(17)) };
        assert_eq!(
            read(&data),
            Some(Some(Reply {
                message: data[1],
                mention: true,
                can_mention: Some(false),
            }))
        );
        data[2] = 0x100;
        assert_eq!(read(&data).flatten().unwrap().can_mention, Some(true));
        data[2] = 0x200;
        assert_eq!(read(&data), None);
        // SAFETY: no permission is read when controls have not been located.
        let unobserved = unsafe { layout.read(data.as_ptr().cast(), None) }.flatten().unwrap();
        assert_eq!(unobserved.can_mention, None);
        data[2] = 2;
        assert_eq!(read(&data), None);
        data[2] = 0;
        data[0] = u64::MAX;
        assert_eq!(read(&data), Some(None));
    }

    #[test]
    fn locates_the_reply_bar_and_its_two_fields() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let composer = crate::plugin_api::chat_buttons::composer_renderer(&image).unwrap();
        let found = locate(&image, composer).unwrap();
        let mut pins = Pins::open(&image, "composer_reply");
        pins.address("site", found.site);
        pins.address("getter", found.getter);
        pins.pin("message_offset", Offset(found.layout.message));
        pins.pin("mention_offset", Offset(found.layout.mention));
    }
}
