//! Confirm a submitted capture ID on the sender's first publication frame.
//! This is deliberately separate from the stats and path-switch callers.
//! Neither ID is logged or retained by the observer.

use super::{Chooser, Live, Phase, RequestScope, SELECTIONS, SubmittedSource, state};
use crate::patches::locate::{functions_referencing, x86_body, x86_entry, x86_has_immediate};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;
use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use std::ffi::c_void;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static TARGET: OnceLock<usize> = OnceLock::new();

const DEADLINE: Duration = Duration::from_secs(5);

pub(super) struct Publication {
    pub(super) scope: RequestScope,
    pub(super) voice: state::VoiceConnection,
    pub(super) armed: Instant,
    pub(super) applied: bool,
}

impl Publication {
    pub(super) fn current(&self, live: &Live) -> bool {
        self.scope.active() && live.own_stream && live.voice == Some(self.voice)
    }
}

/// A different stock submission supersedes the previous source, including
/// one whose first frame is still in flight.
pub(super) fn invalidate() {
    for selection in SELECTIONS.lock().unwrap_or_else(|e| e.into_inner()).values_mut() {
        selection.preview = None;
    }
}

pub(super) fn arm(chooser: &Chooser) -> Publication {
    Publication {
        scope: chooser.scope.clone(),
        voice: chooser.voice,
        armed: Instant::now(),
        applied: false,
    }
}

fn first_frame(bytes: &[u8], started: Instant) {
    // Never read voice state while holding the selection lock. A new
    // submission during the native call or state read cannot claim this frame.
    let (owner, key) = {
        let selections = SELECTIONS.lock().unwrap_or_else(|e| e.into_inner());
        let Some((owner, selection)) = selections
            .iter()
            .find(|(_, s)| s.preview.as_ref().is_some_and(|p| !p.applied))
        else {
            return;
        };
        (owner.clone(), selection.key.clone())
    };
    let live = Live::read(Some(&key));
    let mut selections = SELECTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = selections.get_mut(&owner).filter(|s| s.key == key) else {
        return;
    };
    let Some(p) = s.preview.as_mut().filter(|p| !p.applied && p.armed < started) else {
        return;
    };
    if s.account == live.account
        && p.current(&live)
        && p.armed.elapsed() <= DEADLINE
        && matches!(&s.phase, Phase::Submitted(SubmittedSource::Id(id)) if !id.is_empty() && id.as_bytes() == bytes)
    {
        p.applied = true;
    } else {
        // Never let a later frame rescue a different or stale publication.
        s.preview = None;
    }
}

fn load(i: &Instruction, dst: Register, base: Register, offset: u64) -> bool {
    i.mnemonic() == Mnemonic::Mov
        && i.op0_register() == dst
        && i.op1_kind() == OpKind::Memory
        && i.memory_base() == base
        && i.memory_index() == Register::None
        && i.memory_displacement64() == offset
}

fn moved(i: &Instruction, dst: Register, src: Register) -> bool {
    i.mnemonic() == Mnemonic::Mov && i.op0_register() == dst && i.op1_register() == src
}

fn locate(image: &Image) -> Result<(usize, usize), String> {
    use Register::{R8, R9, R13, R14, R15, RBP, RCX, RDI, RDX, RSI};
    let callers = functions_referencing(
        image,
        b"go live: self-preview attached on the publication's first frame",
    );
    let targets = functions_referencing(image, b"go live: self-preview source switched");
    let mut sites = Vec::new();
    for caller in callers {
        let Some((_, body)) = x86_body(image, caller) else {
            continue;
        };
        // The event's byte length and contents must equal the pending
        // publication String. The matching branch takes it out of the slot.
        let Some(matched) = body.windows(8).find_map(|w| {
            (w[0].mnemonic() == Mnemonic::Cmp
                && w[0].memory_base() == R13
                && w[0].memory_displacement64() == 48
                && w[0].op1_register() == R14
                && w[1].mnemonic() == Mnemonic::Jne
                && load(&w[2], RCX, R13, 40)
                && moved(&w[3], RDX, R15)
                && moved(&w[4], R8, R14)
                && w[5].is_call_near()
                && w[6].mnemonic() == Mnemonic::Test
                && w[7].mnemonic() == Mnemonic::Je)
                .then(|| w[7].near_branch_target())
        }) else {
            continue;
        };
        if !body.iter().any(|i| {
            i.ip() >= matched
                && i.mnemonic() == Mnemonic::Mov
                && i.memory_base() == R13
                && i.memory_displacement64() == 32
                && x86_has_immediate(i, u64::MAX)
        }) {
            continue;
        }
        for w in body.windows(8) {
            if w[0].ip() < matched
                || !load(&w[0], R8, RBP, 32)
                || !load(&w[1], R9, RBP, 40)
                || !moved(&w[2], RCX, RDI)
                || !moved(&w[3], RDX, RSI)
                || !w[4].is_call_near()
                || w[6].mnemonic() != Mnemonic::Lea
                || w[6].op0_register() != RCX
                || w[6].memory_base() != RBP
                || w[6].memory_displacement64() != 24
                || !w[7].is_call_near()
            {
                continue;
            }
            let target = w[4].near_branch_target() as usize;
            if targets.contains(&target) {
                sites.push((w[4].ip() as usize, x86_entry(image, target, 4)?));
            }
        }
    }
    let [site] = sites.as_slice() else {
        return Err("no unique first-frame attachment".into());
    };
    Ok(*site)
}

type Attach = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *const u8, usize);

unsafe extern "C-unwind" fn observe(preview: *mut c_void, engine: *mut c_void, ptr: *const u8, len: usize) {
    let target = *TARGET.get().expect("set before redirect");
    let started = Instant::now();
    // SAFETY: the original call gets all four arguments unchanged.
    unsafe { std::mem::transmute::<usize, Attach>(target)(preview, engine, ptr, len) };
    // SAFETY: the caller owns the pending String and only drops it after
    // this call returns. Invalid IDs invalidate the pending observation.
    let bytes = if !ptr.is_null() && (1..=512).contains(&len) {
        unsafe { std::slice::from_raw_parts(ptr, len) }
    } else {
        &[]
    };
    first_frame(bytes, started);
}

pub(super) fn install(image: &Image) {
    let result = locate(image).and_then(|(site, target)| {
        TARGET.set(target).map_err(|_| "preview already installed")?;
        replace_direct_call(image, site, target, observe as *const () as usize, || Ok(()))
    });
    if let Err(error) = result {
        crate::log(&format!("Go Live first-frame confirmation unavailable: {error}"));
    }
}

#[test]
fn locates_only_publication_first_frame_attachment() {
    if let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") {
        locate(&image).unwrap();
    }
}

#[test]
fn applied_requires_a_fresh_exact_sender_frame_on_the_original_share() {
    use super::{PICKER, chooser_submitted, chooser_submitting, open_bound, selection};
    use std::sync::Arc;

    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    let key = "call:848339671629299742:100";
    let share = |sharing: bool| {
        let voice = serde_json::json!({
            "user_id":"100", "channel_id":"848339671629299742", "session_id":"first", "self_stream":sharing
        });
        state::ingest("VOICE_STATE_UPDATE", &voice.to_string());
    };
    share(true);
    let submit = |scope, age| {
        assert!(open_bound("Owner", key, scope, state::account_generation()));
        let claim = chooser_submitting(|| (Some(PICKER), SubmittedSource::Id("window:A".into()))).unwrap();
        chooser_submitted(claim);
        let mut selections = SELECTIONS.lock().unwrap();
        let p = selections.get_mut("Owner").unwrap().preview.as_mut().unwrap();
        p.armed = Instant::now() - age;
    };
    let applied = || selection("Owner", key)["applied"].as_bool().unwrap();
    let fresh = Duration::from_millis(10);
    let frame = || first_frame(b"window:A", Instant::now());

    submit(RequestScope::account(), fresh);
    assert!(!applied());
    first_frame(b"window:A", Instant::now() - Duration::from_secs(1));
    assert!(!applied());
    first_frame(b"window:B", Instant::now());
    frame();
    assert!(!applied());

    submit(RequestScope::account(), DEADLINE + fresh);
    frame();
    assert!(!applied());

    let plugin = Arc::new(());
    submit(RequestScope::plugin(&plugin), fresh);
    drop(plugin);
    frame();
    assert!(!applied());

    submit(RequestScope::account(), fresh);
    share(false);
    share(true);
    frame();
    assert!(!applied());

    submit(RequestScope::account(), fresh);
    frame();
    assert!(applied());
    assert!(selection("Other", key).is_null());
    share(false);
    share(true);
    assert!(!applied());
    state::reset();
}
