//! The stock Go Live chooser's source-bearing button submits the selected
//! source String through one function from two direct call sites. Observe
//! that submission for a chooser openCaptureSourcePicker opened. The source
//! is read before the stock call consumes it. Submission is not replacement.

mod tiles;

use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use crate::patches::instant_screenshare::{self, SubmittedSource};
use crate::patches::locate::{functions_referencing, x86_body, x86_has_immediate};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

/// The stock String, or the owning option's `u64::MAX` capacity niche.
const NONE: u64 = u64::MAX;
const SOURCE_LIMIT: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Submit {
    pub(super) target: usize,
    /// The borrowed click's call, then the owned click's call.
    pub(super) sites: [usize; 2],
    /// The stock close's upgrade of `ModalState`'s weak GoLivePicker, and
    /// the drop it applies to that upgraded entity.
    pub(super) picker: usize,
    pub(super) release: usize,
}

fn direct(ins: &Instruction) -> Option<usize> {
    ins.is_call_near().then(|| ins.near_branch_target() as usize)
}

fn mem(ins: &Instruction, index: u32, reg: Register, displacement: u64) -> bool {
    ins.op_kind(index) == OpKind::Memory
        && ins.memory_base() == reg
        && ins.memory_index() == Register::None
        && ins.memory_displacement64() == displacement
}

fn store(ins: &Instruction, base: Register, displacement: u64, value: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov && mem(ins, 0, base, displacement) && ins.op1_register() == value
}

fn load(ins: &Instruction, value: Register, base: Register, displacement: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == value && mem(ins, 1, base, displacement)
}

fn literal(image: &Image, ins: &Instruction, name: &[u8]) -> bool {
    ins.mnemonic() == Mnemonic::Lea
        && ins.is_ip_rel_memory_operand()
        && image.read(ins.ip_rel_memory_address() as usize, name.len()) == Some(name)
}

fn unique<T>(mut found: Vec<T>, label: &str) -> Result<T, String> {
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(format!("{label} not found")),
        _ => Err(format!("{label} not unique")),
    }
}

/// Follow the modal renderer's `go-live-stream` button to its click table,
/// then both click slots to the shared submission. The witness in
/// `app_picker_tests.rs` checks the submission's fresh selection compare.
pub(super) fn locate(image: &Image) -> Result<Submit, String> {
    use Register::{EDX, R8D, R9, R14, RAX, RBX, RCX, RDI, RDX, RSI, RSP};

    let normal = functions_referencing(image, b"go-live-stream");
    let native = functions_referencing(image, b"go-live-native-select");
    let cta = functions_referencing(image, b"GoLiveModal.GO_LIVE_MODAL_STREAM_CTA");
    let renderer = unique(
        normal
            .intersection(&native)
            .copied()
            .filter(|at| cta.contains(at))
            .collect(),
        "Go Live modal renderer",
    )?;
    let (_, code) = x86_body(image, renderer).ok_or("Go Live modal renderer has no body")?;
    let mut tables: Vec<usize> = code
        .iter()
        .enumerate()
        .filter(|(_, ins)| literal(image, ins, b"go-live-stream"))
        .filter_map(|(index, _)| {
            code[index..].iter().take(45).find_map(|call| {
                let (_, attach) = x86_body(image, direct(call)?)?;
                attach.windows(3).find_map(|w| {
                    (store(&w[0], RDX, 0x2e8, RAX)
                        && w[1].mnemonic() == Mnemonic::Lea
                        && w[1].op0_register() == RAX
                        && w[1].is_ip_rel_memory_operand()
                        && store(&w[2], RDX, 0x2f0, RAX))
                    .then(|| w[1].ip_rel_memory_address() as usize)
                })
            })
        })
        .collect();
    tables.dedup();
    let table = unique(tables, "go-live-stream click table")?;
    if image.read_uint(table + 8, 8) != Some(0x20) || image.read_uint(table + 16, 8) != Some(8) {
        return Err("go-live-stream click capture layout changed".into());
    }
    let (Some(consume), Some(borrow)) = (image.read_uint(table + 24, 8), image.read_uint(table + 32, 8)) else {
        return Err("go-live-stream click slots unreadable".into());
    };
    if image.read_uint(table + 40, 8) != Some(borrow) {
        return Err("go-live-stream borrowed click slot changed".into());
    }

    let (_, borrowed) = x86_body(image, borrow).ok_or("borrowed click has no body")?;
    let (clone, invoke, target) = unique(
        borrowed
            .windows(7)
            .filter_map(|w| {
                (load(&w[1], EDX, RBX, 0x18)
                    && load(&w[2], R8D, RBX, 0x1c)
                    && store(&w[3], RSP, 0x20, RDI)
                    && w[4].mnemonic() == Mnemonic::Mov
                    && w[4].op0_register() == RCX
                    && w[4].op1_register() == R14
                    && w[5].mnemonic() == Mnemonic::Mov
                    && w[5].op0_register() == R9
                    && w[5].op1_register() == RSI)
                    .then_some((direct(&w[0])?, w[6].ip() as usize, direct(&w[6])?))
            })
            .collect(),
        "borrowed click forwarding the selected String",
    )?;

    let (_, consumed) = x86_body(image, consume).ok_or("owned click has no body")?;
    let calls: Vec<_> = consumed
        .iter()
        .filter_map(|ins| Some((ins.ip() as usize, direct(ins)?)))
        .collect();
    let &[(_, cloned), (consumed_site, submitted), ..] = calls.as_slice() else {
        return Err("owned click no longer clones and submits".into());
    };
    if cloned != clone || submitted != target {
        return Err("owned click submits elsewhere".into());
    }
    let (picker, release) = picker_access(image, target)?;
    Ok(Submit {
        target,
        sites: [invoke, consumed_site],
        picker,
        release,
    })
}

fn type_id(image: &Image, function: usize) -> Option<usize> {
    let (_, code) = x86_body(image, function)?;
    code.iter()
        .find(|ins| ins.is_ip_rel_memory_operand() && ins.op0_register().is_xmm())
        .map(|ins| ins.ip_rel_memory_address() as usize)
}

/// The submission first looks up the `go_live::ModalState` global, whose
/// panicking accessor names the type, and later closes the chooser. The
/// close upgrades the state's weak GoLivePicker (`+0xB0`), then releases it.
fn picker_access(image: &Image, submit: usize) -> Result<(usize, usize), String> {
    const NAME: &[u8] = b"discord_desktop_voice::voice::go_live::ModalState";
    const PICKER_NAME: &[u8] = b"discord_desktop_voice::voice::go_live::GoLivePicker";
    let (_, code) = x86_body(image, submit).ok_or("submission has no body")?;
    let mut calls: Vec<usize> = code.iter().filter_map(direct).collect();
    let lookup = *calls.first().ok_or("submission makes no calls")?;
    let state = type_id(image, lookup).ok_or("ModalState lookup has no type ID")?;
    calls.sort_unstable();
    calls.dedup();
    let named = calls.iter().any(|&accessor| {
        accessor != lookup
            && type_id(image, accessor) == Some(state)
            && x86_body(image, accessor).is_some_and(|(_, body)| body.iter().any(|ins| literal(image, ins, NAME)))
    });
    if !named {
        return Err("submission lookup is not go_live::ModalState".into());
    }
    let mut found: Vec<(usize, usize)> = calls
        .iter()
        .filter_map(|&close| {
            let (_, body) = x86_body(image, close)?;
            let inner: Vec<usize> = body.iter().filter_map(direct).collect();
            let [current, update, release, ..] = inner[..] else {
                return None;
            };
            // The close updates the GoLivePicker entity it upgraded.
            let (_, update) = x86_body(image, update)?;
            if !update.iter().any(|ins| literal(image, ins, PICKER_NAME)) {
                return None;
            }
            let (_, upgrade) = x86_body(image, current)?;
            let weak = upgrade.windows(5).any(|w| {
                direct(&w[0]) == Some(lookup)
                    && w.iter().any(|ins| {
                        ins.mnemonic() == Mnemonic::Add
                            && ins.op0_register() == Register::RAX
                            && x86_has_immediate(ins, 0xb0)
                    })
            });
            weak.then_some((current, release))
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    unique(found, "chooser close upgrading the GoLivePicker")
}

static PICKER: OnceLock<(usize, usize)> = OnceLock::new();

/// The live GoLivePicker's entity ID. GPUI entity IDs carry a slot version,
/// so a closed chooser's ID is not reused by a later one.
///
/// # Safety
/// `app` is the live GPUI App borrowed on its owning thread.
pub(super) unsafe fn current_picker(app: *mut c_void) -> Option<u64> {
    let &(current, release) = PICKER.get()?;
    if app.is_null() {
        return None;
    }
    type Current = unsafe extern "C-unwind" fn(*mut [u64; 4], *mut c_void) -> *mut [u64; 4];
    type Release = unsafe extern "C-unwind" fn(*mut [u64; 4]);
    let mut entity = [0u64; 4];
    // SAFETY: the stock close calls this with a 0x20-byte out slot and the
    // App. A zero slot version (the first dword) is none.
    unsafe { std::mem::transmute::<usize, Current>(current)(&mut entity, app) };
    if entity[0] as u32 == 0 {
        return None;
    }
    // SAFETY: release the strong reference exactly as the stock close does.
    unsafe { std::mem::transmute::<usize, Release>(release)(&mut entity) };
    Some(entity[0])
}

static TARGET: OnceLock<usize> = OnceLock::new();

type Submission = unsafe extern "C-unwind" fn(*mut u64, u32, u32, *mut c_void, *mut c_void);

/// # Safety
/// `source` is null or points at the stock owned option String that the
/// submission consumes, still live and unmoved.
unsafe fn source_id(source: *const u64) -> SubmittedSource {
    if source.is_null() {
        return SubmittedSource::Absent;
    }
    // SAFETY: the two validated callers pass a live three-word option String.
    let [capacity, ptr, len] = unsafe { [source.read(), source.add(1).read(), source.add(2).read()] };
    if capacity == NONE {
        return SubmittedSource::Absent;
    }
    if ptr == 0 || len == 0 || len as usize > SOURCE_LIMIT || len > capacity {
        return SubmittedSource::Unreadable;
    }
    // SAFETY: the String owns `len` initialized bytes at `ptr` until the
    // stock submission consumes it.
    let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
    std::str::from_utf8(bytes).map_or(SubmittedSource::Unreadable, |id| SubmittedSource::Id(id.to_owned()))
}

unsafe extern "C-unwind" fn observe(source: *mut u64, first: u32, second: u32, window: *mut c_void, app: *mut c_void) {
    let Some(&target) = TARGET.get() else { return };
    // SAFETY: identify the chooser and copy the source only for an open
    // request, on this click's App and before the stock call owns the String.
    let claim = instant_screenshare::chooser_submitting(|| unsafe { (current_picker(app), source_id(source)) });
    // SAFETY: forward the untouched arguments to the stock submission.
    unsafe { std::mem::transmute::<usize, Submission>(target)(source, first, second, window, app) };
    if let Some(claim) = claim {
        instant_screenshare::chooser_submitted(claim);
    }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let found = locate(image)?;
    PICKER
        .set((found.picker, found.release))
        .map_err(|_| "chooser identity already installed".to_owned())?;
    TARGET
        .set(found.target)
        .map_err(|_| "source submission already installed".to_owned())?;
    for site in found.sites {
        replace_direct_call(image, site, found.target, observe as *const () as usize, || Ok(()))?;
    }
    if let Err(error) = tiles::install(image) {
        crate::log(&format!("Go Live source IDs unavailable: {error}"));
    }
    Ok(())
}
