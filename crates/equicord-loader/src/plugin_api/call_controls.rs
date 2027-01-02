//! Answer or dismiss the call ringing this account the way the incoming call card's own Join and Dismiss do.
//!
//! Phoenix registers both as app-wide voice actions, `voice::AcceptDmCall` ("The incoming call card's Join on
//! `account`") and `voice::DismissDmCall` ("The incoming call card's Dismiss on `account`"). Each has a small
//! dispatcher that looks up the registered handler and logs the action's name when there is none, and one wrapper
//! that fills the action from the channel, the account key of a client and, for Join, the video flag. The locator
//! reads the field offsets from that wrapper's stores. The account key words come from the same client getter the
//! streamer mode account key helper calls, so that helper supplies them here. See docs/re/incoming-call.md.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register};
use serde_json::Value;

use crate::api::{gateway, state};
use crate::patches::locate::functions_referencing;
use crate::plugin_api::{extensions, notifications, streamer_mode};
use crate::plugins::natives;
use crate::utils::image::{Callees, Image};

const ACCEPT: &[u8] = b"voice::AcceptDmCall";
const DISMISS: &[u8] = b"voice::DismissDmCall";
const ARGUMENTS: [Register; 4] = [Register::RCX, Register::RDX, Register::R8, Register::R9];
const MOST_RINGS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    account: usize,
    channel: usize,
    video: Option<usize>,
}

impl Layout {
    const WORDS: usize = 4;

    // The action is at most four words: two account words, the channel and the flag byte.
    fn build(&self, (first, second): (u64, u64), channel: u64, video: bool) -> [u64; Self::WORDS] {
        let mut words = [0u64; Self::WORDS];
        words[self.account / 8] = first;
        words[self.account / 8 + 1] = second;
        words[self.channel / 8] = channel;
        if let Some(at) = self.video {
            words[at / 8] |= u64::from(video) << (at % 8 * 8);
        }
        words
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Action {
    dispatch: usize,
    wrapper: usize,
    layout: Layout,
}

#[derive(Debug)]
struct Found {
    accept: Action,
    dismiss: Action,
    account: usize,
}

static FOUND: OnceLock<Found> = OnceLock::new();
static RINGING: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

fn decode(image: &Image, function: usize) -> Option<Vec<Instruction>> {
    let (start, end) = image.function_bounds(function)?;
    let bytes = image.read(start, end.checked_sub(start)?)?;
    Some(
        Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    )
}

fn moves(i: &Instruction, to: Register, from: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov
        && i.op_kind(0) == OpKind::Register
        && i.op_kind(1) == OpKind::Register
        && i.op0_register().full_register() == to
        && i.op1_register().full_register() == from
}

// The dispatcher moves the app into RCX for the handler lookup, tail calls the handler through a
// pointer and otherwise passes the action's name and length to the missing handler log.
fn is_dispatcher(image: &Image, function: usize, name: &[u8]) -> bool {
    let Some(code) = decode(image, function) else {
        return false;
    };
    let Some(first) = code.iter().position(Instruction::is_call_near) else {
        return false;
    };
    let names = code.windows(2).any(|w| {
        w[0].mnemonic() == Mnemonic::Lea
            && w[0].op0_register() == Register::RCX
            && w[0].is_ip_rel_memory_operand()
            && image.read(w[0].ip_rel_memory_address() as usize, name.len()) == Some(name)
            && w[1].mnemonic() == Mnemonic::Mov
            && w[1].op0_register() == Register::EDX
            && w[1].op_kind(1) == OpKind::Immediate32
            && w[1].immediate32() as usize == name.len()
    });
    names
        && code[..first].iter().any(|i| moves(i, Register::RCX, Register::RDX))
        && code
            .iter()
            .any(|i| i.flow_control() == FlowControl::IndirectBranch && i.op_kind(0) == OpKind::Memory)
}

// Follow the wrapper from its arguments: it saves the channel (and the Join flag), asks the
// client for its account key, stores both into a stack action and passes it with the app.
fn wrapper_layout(
    image: &Image,
    wrapper: usize,
    dispatch: usize,
    account: usize,
    flagged: bool,
) -> Result<Layout, String> {
    let code = decode(image, wrapper).ok_or("incoming call wrapper has no body")?;
    let (channel_arg, client_arg, app_arg) = if flagged { (0, 2, 3) } else { (0, 1, 2) };
    let key = code
        .iter()
        .position(|i| i.is_call_near() && i.near_branch_target() as usize == account)
        .ok_or("incoming call wrapper does not ask the client for its account key")?;
    let call = code
        .iter()
        .position(|i| i.is_call_near() && i.near_branch_target() as usize == dispatch)
        .filter(|&call| call > key)
        .ok_or("incoming call wrapper does not dispatch after the account key")?;
    if code[key + 1..call].iter().any(Instruction::is_call_near) {
        return Err("incoming call wrapper calls something else before dispatching".into());
    }
    let mut origin: Vec<(Register, usize)> = Vec::new();
    for i in &code[..key] {
        if let Some(arg) = ARGUMENTS
            .iter()
            .position(|&r| i.op_kind(1) == OpKind::Register && i.op1_register().full_register() == r)
            .filter(|_| i.mnemonic() == Mnemonic::Mov && i.op_kind(0) == OpKind::Register)
        {
            origin.push((i.op0_register().full_register(), arg));
        }
    }
    let from = |reg: Register| origin.iter().rev().find(|(r, _)| *r == reg).map(|&(_, arg)| arg);
    if from(Register::RCX) != Some(client_arg) {
        return Err("incoming call wrapper does not pass its client to the account key".into());
    }
    let buffer = code[key + 1..call]
        .iter()
        .find(|i| {
            i.mnemonic() == Mnemonic::Lea && i.memory_base() == Register::RSP && i.op0_register() == Register::RCX
        })
        .map(Instruction::op0_register)
        .ok_or("incoming call wrapper builds no stack action")?;
    let (mut first, mut second, mut channel, mut video) = (None, None, None, None);
    for i in &code[key + 1..call] {
        if i.mnemonic() != Mnemonic::Mov
            || i.op_kind(0) != OpKind::Memory
            || i.memory_base() != buffer
            || i.memory_index() != Register::None
            || i.op_kind(1) != OpKind::Register
        {
            continue;
        }
        let at = i.memory_displacement64() as usize;
        let source = i.op1_register();
        match (source.full_register(), source.size()) {
            (Register::RAX, 8) => first = Some(at),
            (Register::RDX, 8) => second = Some(at),
            (reg, 8) if from(reg) == Some(channel_arg) => channel = Some(at),
            (reg, 1) if flagged && from(reg) == Some(1) => video = Some(at),
            _ => return Err(format!("incoming call wrapper stores an unknown field at {at:#x}")),
        }
    }
    let (Some(first), Some(second), Some(channel)) = (first, second, channel) else {
        return Err("incoming call wrapper does not store the account and channel".into());
    };
    if second != first + 8 || first % 8 != 0 || channel % 8 != 0 || flagged != video.is_some() {
        return Err("incoming call action fields are not where expected".into());
    }
    let words = 8 * Layout::WORDS;
    if first + 16 > words || channel + 8 > words || video.is_some_and(|v| v >= words) {
        return Err("incoming call action is larger than expected".into());
    }
    let passes_app = code[key + 1..call]
        .iter()
        .rev()
        .find(|i| i.op_kind(0) == OpKind::Register && i.op0_register().full_register() == Register::RDX)
        .is_some_and(|i| i.op_kind(1) == OpKind::Register && from(i.op1_register().full_register()) == Some(app_arg));
    if !passes_app {
        return Err("incoming call wrapper does not pass the app".into());
    }
    Ok(Layout {
        account: first,
        channel,
        video,
    })
}

fn action(image: &Image, name: &[u8], helper: usize, flagged: bool) -> Result<(Action, usize), String> {
    let label = String::from_utf8_lossy(name);
    let dispatchers: Vec<_> = functions_referencing(image, name)
        .into_iter()
        .filter(|&function| is_dispatcher(image, function, name))
        .collect();
    let [dispatch] = dispatchers[..] else {
        return Err(format!("{label} dispatcher not unique ({})", dispatchers.len()));
    };
    let wrappers: BTreeSet<_> = image
        .callers(dispatch)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let [wrapper] = wrappers.into_iter().collect::<Vec<_>>()[..] else {
        return Err(format!("{label} wrapper not unique"));
    };
    // The account key helper reads the signed in client and returns this same getter's two words.
    let helper_callees = image.callees(helper, Callees::CALLS);
    let key = image
        .callees(wrapper, Callees::CALLS)
        .into_iter()
        .find(|callee| *callee != dispatch && helper_callees.contains(callee))
        .ok_or_else(|| format!("{label} wrapper does not share the account key getter"))?;
    let layout = wrapper_layout(image, wrapper, dispatch, key, flagged).map_err(|e| format!("{label}: {e}"))?;
    Ok((
        Action {
            dispatch,
            wrapper,
            layout,
        },
        key,
    ))
}

fn locate(image: &Image, helper: usize) -> Result<Found, String> {
    let (accept, account) = action(image, ACCEPT, helper, true)?;
    let (dismiss, other) = action(image, DISMISS, helper, false)?;
    if account != other {
        return Err("incoming call Join and Dismiss read different account keys".into());
    }
    Ok(Found {
        accept,
        dismiss,
        account,
    })
}

fn me() -> Option<u64> {
    state::query("me", "", "")["id"].as_str()?.parse().ok()
}

fn channel_of(data: &Value) -> Option<u64> {
    data["channel_id"].as_str()?.parse().ok()
}

// A call rings this account while its id is in `ringing`. An update without the list keeps the last state.
fn observe(event: &str, data: &Value, me: Option<u64>) {
    let mut ringing = RINGING.lock().unwrap_or_else(|e| e.into_inner());
    if event == "READY" {
        ringing.clear();
        return;
    }
    let Some(channel) = channel_of(data) else { return };
    if event == "CALL_DELETE" {
        ringing.remove(&channel);
        return;
    }
    let Some(list) = data["ringing"].as_array() else { return };
    let me = me.map(|id| id.to_string());
    if me.is_some_and(|me| list.iter().any(|id| id.as_str() == Some(&me))) {
        if ringing.len() < MOST_RINGS || ringing.contains(&channel) {
            ringing.insert(channel);
        }
    } else {
        ringing.remove(&channel);
    }
}

pub(crate) fn clear_account() {
    RINGING.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn ringing() -> Vec<u64> {
    RINGING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .copied()
        .collect()
}

fn channel_argument(args: &Value) -> Result<u64, String> {
    let text = args[0].as_str().ok_or("Expected a call channel ID")?;
    text.parse()
        .ok()
        .filter(|&id| extensions::is_snowflake(id) && id.to_string() == text)
        .ok_or_else(|| "Expected a call channel ID".into())
}

// Queue the native action for the next app turn. Recheck the ring there, since the call may
// have been answered elsewhere or the account switched while the task waited.
fn queue(args: &Value, accept: bool) -> Result<Value, String> {
    let channel = channel_argument(args)?;
    let Some(found) = FOUND.get() else {
        return Ok(false.into());
    };
    if !RINGING.lock().unwrap_or_else(|e| e.into_inner()).contains(&channel) {
        return Ok(false.into());
    }
    let action = if accept { found.accept } else { found.dismiss };
    let queued = notifications::run_on_app(move |app| {
        if !RINGING.lock().unwrap_or_else(|e| e.into_inner()).contains(&channel) {
            return;
        }
        let Some(key) = streamer_mode::account(app) else {
            return crate::log("incoming call: no signed in account");
        };
        let words = action.layout.build(key, channel, false);
        type Dispatch = unsafe extern "C-unwind" fn(*const u64, *mut c_void);
        // SAFETY: the dispatcher takes the action by reference and the app, finds the handler Phoenix registered
        // and logs when there is none. The words hold the account key the same getter returns, the channel and a
        // false video flag at the offsets the native wrapper writes. The handler only reads them.
        unsafe {
            let dispatch: Dispatch = std::mem::transmute(action.dispatch);
            dispatch(words.as_ptr(), app);
        }
    });
    Ok(queued.into())
}

pub fn install(image: &Image) -> String {
    let Some(helper) = streamer_mode::account_key_helper() else {
        return "incoming call: needs the account key helper".into();
    };
    let found = match locate(image, helper) {
        Ok(found) => found,
        Err(error) => return format!("incoming call: {error}"),
    };
    let status = format!(
        "incoming call: Join at {:#x}, Dismiss at {:#x}, account key at {:#x}",
        found.accept.dispatch - image.base,
        found.dismiss.dispatch - image.base,
        found.account - image.base
    );
    let _ = FOUND.set(found);
    for event in ["READY", "CALL_CREATE", "CALL_UPDATE", "CALL_DELETE"] {
        gateway::after(gateway::Owner::new(), event, move |_, data| {
            let Ok(data) = serde_json::from_str::<Value>(data) else {
                return;
            };
            observe(event, &data, me());
        });
    }
    natives::register("incomingCalls", |_| {
        Ok(ringing().into_iter().map(|id| Value::String(id.to_string())).collect())
    });
    natives::register("acceptIncomingCall", |args| queue(args, true));
    natives::register("dismissIncomingCall", |args| queue(args, false));
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn incoming_call_actions_build_the_native_layout() {
        let dismiss = Layout {
            account: 0,
            channel: 0x10,
            video: None,
        };
        assert_eq!(dismiss.build((7, 8), 9, true), [7, 8, 9, 0]);
        let accept = Layout {
            account: 8,
            channel: 0,
            video: Some(0x18),
        };
        assert_eq!(accept.build((7, 8), 9, false), [9, 7, 8, 0]);
        assert_eq!(accept.build((7, 8), 9, true), [9, 7, 8, 1]);
    }

    #[test]
    fn incoming_call_rings_follow_call_events() {
        let me = Some(100);
        observe("READY", &json!({}), me);
        let channel = "848339671629299742";
        observe("CALL_CREATE", &json!({"channel_id": channel, "ringing": ["200"]}), me);
        assert!(ringing().is_empty());
        observe(
            "CALL_UPDATE",
            &json!({"channel_id": channel, "ringing": ["200", "100"]}),
            me,
        );
        assert_eq!(ringing(), [848339671629299742]);
        observe("CALL_UPDATE", &json!({"channel_id": channel}), me);
        assert_eq!(ringing(), [848339671629299742]);
        assert!(channel_argument(&json!([channel])).is_ok());
        assert!(channel_argument(&json!(["12"])).is_err());
        assert!(channel_argument(&json!([" 848339671629299742"])).is_err());
        observe("CALL_UPDATE", &json!({"channel_id": channel, "ringing": []}), me);
        assert!(ringing().is_empty());
        observe("CALL_CREATE", &json!({"channel_id": channel, "ringing": ["100"]}), None);
        assert!(ringing().is_empty());
        observe("CALL_CREATE", &json!({"channel_id": channel, "ringing": ["100"]}), me);
        observe("CALL_DELETE", &json!({"channel_id": channel}), me);
        assert!(ringing().is_empty());
        observe("CALL_CREATE", &json!({"channel_id": channel, "ringing": ["100"]}), me);
        observe("READY", &json!({}), me);
        assert!(ringing().is_empty());
    }

    #[test]
    fn incoming_call_locates_the_card_join_and_dismiss_actions() {
        use crate::utils::pins::{Offset, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let helper = streamer_mode::locate_account_key(&image).unwrap();
        let found = locate(&image, helper).unwrap();
        let mut pins = Pins::open(&image, "call_controls");
        pins.address("account", found.account);
        for (name, action) in [("accept", found.accept), ("dismiss", found.dismiss)] {
            pins.address(&format!("{name}.dispatch"), action.dispatch);
            pins.address(&format!("{name}.wrapper"), action.wrapper);
            pins.pin(&format!("{name}.account_offset"), Offset(action.layout.account));
            pins.pin(&format!("{name}.channel_offset"), Offset(action.layout.channel));
        }
        pins.pin("accept.video_offset", Offset(found.accept.layout.video.unwrap()));
    }
}
