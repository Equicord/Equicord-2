// High-value ARM64 macOS native Phoenix hooks for official Equicord plugins:
// - `DisableCallIdle`       (CallIdleManager::arm_idle_timer)
// - `UnlimitedAccounts`     (can_add_account < 5 gate)
// - `BypassPinPrompt`       (pin_message_shared::toggle dispatchers -> skip_confirm = true)
// - `LimitlessScreenshare`  (can_use_stream_quality predicate)
// - `StreamingCodecDisabler`(build_video_codec_offers 5-byte CodecCap slice filter)
// - `NoRPC`                 (RpcServerFuture::poll -> Poll::Ready(()))
// - `VolumeBooster`         (amplitude_to_perceptual_f32 + live 200.0f32 slider/backend clamps)
//
// Zero hex byte patterns: every target is anchored by unique string literals,
// ADRP+ADD xrefs, vtable slots, and deterministic call-graph hops.

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static CALL_IDLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static UNLIMITED_ACC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PIN_A_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PIN_B_TRAMP: AtomicUsize = AtomicUsize::new(0);
static SCREENSHARE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CODEC_OFFERS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NO_RPC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static AMP_TO_PERC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static AMP_TO_PERC_INNER: AtomicUsize = AtomicUsize::new(0);

// Live-patchable `mov w8, #0x43480000` (200.0f32) addresses for VolumeBooster.
static VOL_CLAMP_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn read_u32(image: &Image, addr: usize) -> Option<u32> {
    Some(u32::from_le_bytes(image.read(addr, 4)?.try_into().ok()?))
}

fn read_vtable_fn(image: &Image, slot_addr: usize) -> Option<usize> {
    let raw = u64::from_le_bytes(image.read(slot_addr, 8)?.try_into().ok()?);
    let cand = raw as usize;
    if cand >= image.base && cand < image.base + image.size {
        return Some(cand);
    }
    if (raw >> 63) == 0 {
        let rva = (raw & 0x000f_ffff_ffff) as usize;
        if rva > 0 && rva < image.size {
            return Some(image.base + rva);
        }
    }
    None
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Find every `ADRP + ADD` materialized address inside `[start, end)`.
fn adrp_add_targets(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pc = start;
    while pc + 8 <= end {
        if let (Some(w0), Some(w1)) = (read_u32(image, pc), read_u32(image, pc + 4)) {
            if let (Ins::Adrp { rd, page }, Ins::Add { rn, imm, .. }) =
                (arm64::decode(w0, pc), arm64::decode(w1, pc + 4))
            {
                if rd == rn && imm >= 0 {
                    out.push((pc, page.wrapping_add(imm as usize)));
                }
            }
        }
        pc += 4;
    }
    out
}

/// Follow up to 3 unconditional tail-jump (`B target`) thunks.
fn follow_tail_branches(image: &Image, mut func: usize) -> usize {
    for _ in 0..3 {
        let Some((start, end)) = image.function_bounds(func) else {
            break;
        };
        let mut last_b = None;
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        last_b = Some(target);
                    }
                }
            }
            pc += 4;
        }
        // Only follow pure thunk functions (very small body ending in `B`).
        if end - start <= 0x20 {
            if let Some(next) = last_b {
                func = next;
                continue;
            }
        }
        break;
    }
    func
}

/// Find `mov w8, #0x43480000` (200.0f32: `0x52a86908`) inside `[start, end)`.
fn find_mov_w8_200f(image: &Image, start: usize, end: usize) -> Option<usize> {
    const MOV_W8_200F: u32 = 0x52a8_6908; // movz w8, #0x4348, lsl #16
    let mut pc = start;
    while pc + 4 <= end {
        if read_u32(image, pc) == Some(MOV_W8_200F) {
            return Some(pc);
        }
        pc += 4;
    }
    None
}

// ---------------------------------------------------------------------------
// 1. DisableCallIdle — `CallIdleManager::arm_idle_timer`
// ---------------------------------------------------------------------------

pub fn locate_disable_call_idle(image: &Image) -> Result<usize, String> {
    let f1 = functions_referencing(image, b"CallIdleManager");
    let f2 = functions_referencing(image, b"2026-10-camp-in-dm");
    let mut tail_targets = Vec::new();
    for wrapper in f1.intersection(&f2).copied() {
        let Some((start, end)) = image.function_bounds(wrapper) else {
            continue;
        };
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        // Verify target arms the 180s (`0xb4`) idle disconnect timer.
                        if let Some((ts, te)) = image.function_bounds(target) {
                            let mut tpc = ts;
                            while tpc + 4 <= te {
                                if let Some(tw) = read_u32(image, tpc) {
                                    if matches!(arm64::decode(tw, tpc), Ins::Mov { rd: 1, imm: 180 }) {
                                        tail_targets.push(target);
                                        break;
                                    }
                                }
                                tpc += 4;
                            }
                        }
                    }
                }
            }
            pc += 4;
        }
    }
    tail_targets.sort_unstable();
    tail_targets.dedup();
    match tail_targets[..] {
        [arm_timer] => Ok(arm_timer),
        _ => Err(format!(
            "CallIdleManager::arm_idle_timer not unique ({})",
            tail_targets.len()
        )),
    }
}

extern "C" fn call_idle_detour(app: *const c_void, force_reset: u8) {
    if settings_model::get_or("plugins.DisableCallIdle.enabled", false) {
        return;
    }
    let orig = CALL_IDLE_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
        f(app, force_reset);
    }
}

// ---------------------------------------------------------------------------
// 2. UnlimitedAccounts — `can_add_account(&mut NoticeState, count: usize) -> bool`
// ---------------------------------------------------------------------------

pub fn locate_unlimited_accounts(image: &Image) -> Result<usize, String> {
    let refs: Vec<usize> = image
        .find(b"accounts-add")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = refs[..] else {
        return Err(format!("accounts-add ref not unique ({})", refs.len()));
    };
    let (_, render_end) = image
        .function_bounds(site)
        .ok_or_else(|| "MultiAccountsList::render bounds missing".to_owned())?;

    // Inspect callees shortly after `"accounts-add"` to find the on_click closure chain
    // that reaches a callee containing `cmp x1, #5` (`SUBS xzr, x1, #5`).
    let has_cmp_x1_5 = |fn_start: usize| -> bool {
        let Some((s, e)) = image.function_bounds(fn_start) else {
            return false;
        };
        if e - s > 0x100 {
            return false;
        }
        let mut pc = s;
        while pc + 4 <= e {
            if let Some(w) = read_u32(image, pc) {
                if matches!(arm64::decode(w, pc), Ins::Add { rd: 31, rn: 1, imm: -5, flags: true }) {
                    return true;
                }
            }
            pc += 4;
        }
        false
    };

    let mut hits = Vec::new();
    for &(call_pc, reg_fn) in &image.calls_in(site, (site + 0x120).min(render_end)) {
        let _ = call_pc;
        let Some((rs, re)) = image.function_bounds(reg_fn) else {
            continue;
        };
        for (_, vt1) in adrp_add_targets(image, rs, re) {
            let Some(cb1) = read_vtable_fn(image, vt1 + 32) else {
                continue;
            };
            let Some((c1s, c1e)) = image.function_bounds(cb1) else {
                continue;
            };
            for (_, vt2) in adrp_add_targets(image, c1s, c1e) {
                let Some(cb2) = read_vtable_fn(image, vt2 + 32) else {
                    continue;
                };
                let on_add = follow_tail_branches(image, cb2);
                let Some((os, oe)) = image.function_bounds(on_add) else {
                    continue;
                };
                for (_, callee) in image.calls_in(os, oe) {
                    if has_cmp_x1_5(callee) {
                        hits.push(callee);
                    }
                }
                // Also follow a single non-thunk tail `B` inside `cb2`.
                let Some((c2s, c2e)) = image.function_bounds(cb2) else {
                    continue;
                };
                let mut pc = c2s;
                while pc + 4 <= c2e {
                    if let Some(w) = read_u32(image, pc) {
                        if let Ins::B(target) = arm64::decode(w, pc) {
                            if target < c2s || target >= c2e {
                                let dest = follow_tail_branches(image, target);
                                if let Some((ds, de)) = image.function_bounds(dest) {
                                    for (_, callee) in image.calls_in(ds, de) {
                                        if has_cmp_x1_5(callee) {
                                            hits.push(callee);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    pc += 4;
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("can_add_account not unique ({})", hits.len())),
    }
}

extern "C" fn can_add_account_detour(notice_state: *mut c_void, count: usize) -> u8 {
    if settings_model::get_or("plugins.UnlimitedAccounts.enabled", false) {
        return 1;
    }
    let orig = UNLIMITED_ACC_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C" fn(*mut c_void, usize) -> u8 = unsafe { std::mem::transmute(orig) };
        f(notice_state, count)
    } else {
        1
    }
}

// ---------------------------------------------------------------------------
// 3. BypassPinPrompt — both `pin_message_shared::toggle` dispatchers (`w2 = 1`)
// ---------------------------------------------------------------------------

pub fn locate_bypass_pin_prompt(image: &Image) -> Result<(usize, usize), String> {
    let closure_fns: Vec<usize> = functions_referencing(
        image,
        b"discord_desktop_chat::chat::dialogs::pin_message_shared::toggle::{{closure}}",
    )
    .into_iter()
    .collect();
    let [hop0] = closure_fns[..] else {
        return Err(format!("pin closure not unique ({})", closure_fns.len()));
    };
    let mut hop1s: Vec<usize> = image
        .call_refs(hop0)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    hop1s.sort_unstable();
    hop1s.dedup();
    let [hop1] = hop1s[..] else {
        return Err(format!("pin hop1 not unique ({})", hop1s.len()));
    };
    let mut toggles: Vec<usize> = image
        .call_refs(hop1)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    toggles.sort_unstable();
    toggles.dedup();
    let [toggle] = toggles[..] else {
        return Err(format!("pin toggle fn not unique ({})", toggles.len()));
    };
    let mut dispatchers: Vec<usize> = image
        .call_refs(toggle)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    dispatchers.sort_unstable();
    dispatchers.dedup();
    match dispatchers[..] {
        [a, b] => Ok((a, b)),
        _ => Err(format!("pin dispatchers expected 2, found {}", dispatchers.len())),
    }
}

extern "C" fn pin_a_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_A_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

extern "C" fn pin_b_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_B_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

// ---------------------------------------------------------------------------
// 4. LimitlessScreenshare — `can_use_stream_quality(...) -> bool`
// ---------------------------------------------------------------------------

pub fn locate_limitless_screenshare(image: &Image) -> Result<usize, String> {
    let f1 = functions_referencing(image, b"2026-05-frontier-tuning");
    let f2 = functions_referencing(image, b"useStreamSettingsItems");
    let owners: Vec<usize> = f1.intersection(&f2).copied().collect();
    let [owner] = owners[..] else {
        return Err(format!(
            "stream settings owner not unique ({} matches)",
            owners.len()
        ));
    };
    let (os, oe) = image
        .function_bounds(owner)
        .ok_or_else(|| "stream settings owner bounds missing".to_owned())?;

    // Find callee that itself invokes `can_use_stream_quality` right after `mov w5, #60` (`0x3c`).
    let mut hits = Vec::new();
    for (_, callee) in image.calls_in(os, oe) {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (call_pc, target) in image.calls_in(cs, ce) {
            if call_pc >= cs + 4 {
                if let Some(prev) = read_u32(image, call_pc - 4) {
                    if matches!(arm64::decode(prev, call_pc - 4), Ins::Mov { rd: 5, imm: 60 }) {
                        hits.push(target);
                    }
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [pred] => Ok(pred),
        _ => Err(format!("can_use_stream_quality not unique ({})", hits.len())),
    }
}

extern "C" fn screenshare_quality_detour(
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
) -> u8 {
    if settings_model::get_or("plugins.LimitlessScreenshare.enabled", false) {
        return 1;
    }
    let orig = SCREENSHARE_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(usize, usize, usize, usize, usize, usize) -> u8 = unsafe { std::mem::transmute(orig) };
    f(a0, a1, a2, a3, a4, a5)
}

// ---------------------------------------------------------------------------
// 5. StreamingCodecDisabler — `build_video_codec_offers(caps, len, sret x8)`
// ---------------------------------------------------------------------------

pub fn locate_streaming_codec_disabler(image: &Image) -> Result<usize, String> {
    let mut hop0s = BTreeSet::new();
    for at in image.find(b"AV1H265H264VP8VP9") {
        // Intersect functions referencing `"AV1"` (+0), `"H265"` (+3), and `"H264"` (+7).
        let refs_at = |off: usize| -> BTreeSet<usize> {
            image
                .lea_refs(at + off)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect()
        };
        let av1 = refs_at(0);
        let h265 = refs_at(3);
        let h264 = refs_at(7);
        for f in h265.intersection(&av1).copied() {
            if h264.contains(&f) {
                hop0s.insert(f);
            }
        }
    }
    let mut valid_builders = Vec::new();
    for hop0 in hop0s {
        let mut hop1s: Vec<usize> = image
            .call_refs(hop0)
            .into_iter()
            .filter_map(|s| image.function_start(s))
            .collect();
        hop1s.sort_unstable();
        hop1s.dedup();
        let [hop1] = hop1s[..] else {
            continue;
        };
        let mut builders: Vec<usize> = image
            .call_refs(hop1)
            .into_iter()
            .filter_map(|s| image.function_start(s))
            .collect();
        builders.sort_unstable();
        builders.dedup();
        if let [builder] = builders[..] {
            valid_builders.push(builder);
        }
    }
    valid_builders.sort_unstable();
    valid_builders.dedup();
    match valid_builders[..] {
        [builder] => Ok(builder),
        _ => Err(format!(
            "build_video_codec_offers not unique ({})",
            valid_builders.len()
        )),
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn codec_offers_detour(caps_ptr: *const [u8; 5], caps_len: usize, sret_out: *mut u8) {
    let tramp = CODEC_OFFERS_TRAMP.load(Ordering::Acquire);
    if !settings_model::get_or("plugins.StreamingCodecDisabler.enabled", false)
        || caps_ptr.is_null()
        || caps_len == 0
        || caps_len > 64
    {
        unsafe {
            arm64::call_sret(tramp, sret_out, [caps_ptr as usize, caps_len, 0, 0, 0, 0, 0, 0]);
        }
        return;
    }

    let dis_av1 = settings_model::get_or("plugins.StreamingCodecDisabler.disableAv1Codec", false);
    let dis_h265 = settings_model::get_or("plugins.StreamingCodecDisabler.disableH265Codec", false);
    let dis_h264 = settings_model::get_or("plugins.StreamingCodecDisabler.disableH264Codec", false);
    let dis_vp8 = settings_model::get_or("plugins.StreamingCodecDisabler.disableVP8Codec", false);
    let dis_vp9 = settings_model::get_or("plugins.StreamingCodecDisabler.disableVP9Codec", false);
    if !(dis_av1 || dis_h265 || dis_h264 || dis_vp8 || dis_vp9) {
        unsafe {
            arm64::call_sret(tramp, sret_out, [caps_ptr as usize, caps_len, 0, 0, 0, 0, 0, 0]);
        }
        return;
    }

    // SAFETY: `caps_ptr` points to `caps_len` valid 5-byte `CodecCap` entries.
    let slice = unsafe { std::slice::from_raw_parts(caps_ptr, caps_len) };
    let mut filtered = Vec::with_capacity(caps_len);
    for &entry in slice {
        let disabled = match entry[4] {
            0 => dis_av1,
            1 => dis_h265,
            2 => dis_h264,
            3 => dis_vp8,
            4 => dis_vp9,
            _ => false,
        };
        if !disabled {
            filtered.push(entry);
        }
    }
    // Never leave the offer list completely empty; fall back to VP8 (3) or original slice.
    if filtered.is_empty() {
        for &entry in slice {
            if entry[4] == 3 {
                filtered.push(entry);
            }
        }
    }
    let (ptr, len) = if filtered.is_empty() {
        (caps_ptr, caps_len)
    } else {
        (filtered.as_ptr(), filtered.len())
    };
    unsafe {
        arm64::call_sret(tramp, sret_out, [ptr as usize, len, 0, 0, 0, 0, 0, 0]);
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_codec_offers_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_codec_offers_entry",
    ".p2align 2",
    "_eq_codec_offers_entry:",
    "    mov x2, x8",
    "    b {detour}",
    detour = sym codec_offers_detour,
);

// ---------------------------------------------------------------------------
// 6. NoRPC — `RpcServerFuture::poll` -> `Poll::Ready(())` (`0`)
// ---------------------------------------------------------------------------

pub fn locate_no_rpc(image: &Image) -> Result<usize, String> {
    let fns: Vec<usize> = functions_referencing(
        image,
        b"rpc: every discord-ipc slot and RPC port is taken; this account has no local RPC",
    )
    .into_iter()
    .collect();
    match fns[..] {
        [poll_fn] => Ok(poll_fn),
        _ => Err(format!("RpcServerFuture::poll not unique ({})", fns.len())),
    }
}

extern "C" fn no_rpc_poll_detour(fut: *mut c_void, cx: *mut c_void) -> u8 {
    if settings_model::get_or("plugins.NoRPC.enabled", false) {
        // Leave generator state at 0 (Unresumed) so `drop_in_place` frees all fields cleanly.
        return 0;
    }
    let orig = NO_RPC_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, *mut c_void) -> u8 = unsafe { std::mem::transmute(orig) };
    f(fut, cx)
}

// ---------------------------------------------------------------------------
// 7. VolumeBooster — perceptual clamp hook + live 200.0f32 immediate patches
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct VolumeBoosterTargets {
    pub amp_to_perceptual_f32: usize,
    pub amp_to_perceptual_inner: usize,
    pub clamp_mov_sites: Vec<usize>,
}

pub fn locate_volume_booster(image: &Image) -> Result<VolumeBoosterTargets, String> {
    let f1 = functions_referencing(image, b"USER_VOLUME");
    let f2 = functions_referencing(image, b"user-volume");
    let slider_fns: Vec<usize> = f1.intersection(&f2).copied().collect();
    if slider_fns.is_empty() {
        return Err("USER_VOLUME slider_for not found".to_owned());
    }

    let mut amp_f32 = None;
    let mut amp_inner = None;
    let mut clamp_sites = Vec::new();

    for slider_for in slider_fns {
        let Some((s_start, s_end)) = image.function_bounds(slider_for) else {
            continue;
        };
        // Also check direct `mov w8, #0x43480000` (200.0f32) inside the popover/slider itself.
        if let Some(mov_pc) = find_mov_w8_200f(image, s_start, s_end) {
            clamp_sites.push(mov_pc);
        }
        for (_, callee) in image.calls_in(s_start, s_end) {
            let Some((cs, ce)) = image.function_bounds(callee) else {
                continue;
            };
            // Layer 1: UI slider builder containing `mov w8, #0x43480000` (200.0f32).
            if let Some(mov_pc) = find_mov_w8_200f(image, cs, ce) {
                clamp_sites.push(mov_pc);
            }
            // Layer 2: `amplitude_to_perceptual_f32` (tiny 9-insn wrapper with `mov x8, #0x4069000000000000` + 1 `bl`).
            if ce - cs <= 0x30 {
                let inner_calls = image.calls_in(cs, ce);
                if inner_calls.len() == 1 {
                    let mut has_200f64 = false;
                    let mut pc = cs;
                    while pc + 4 <= ce {
                        if let Some(w) = read_u32(image, pc) {
                            if w == 0xd2e8_0d28 {
                                // movz x8, #0x4069, lsl #48 (200.0f64)
                                has_200f64 = true;
                            }
                        }
                        pc += 4;
                    }
                    if has_200f64 {
                        amp_f32 = Some(callee);
                        amp_inner = Some(inner_calls[0].1);
                    }
                }
            }
            // Layer 3: walk on_change registrar -> vtable (slot 3 or 4) -> set_local_volume / set_stream_volume.
            if ce - cs <= 0x800 {
                let mut seen = BTreeSet::new();
                for (_, vt1) in adrp_add_targets(image, cs, ce) {
                    for off1 in [24usize, 32] {
                        let Some(on_change) = read_vtable_fn(image, vt1 + off1) else {
                            continue;
                        };
                        if !seen.insert(on_change) {
                            continue;
                        }
                        let Some((ocs, oce)) = image.function_bounds(on_change).filter(|(a, b)| b - a <= 0x800) else {
                            continue;
                        };
                        for (_, c1) in image.calls_in(ocs, oce) {
                            if !seen.insert(c1) {
                                continue;
                            }
                            let Some((c1s, c1e)) = image.function_bounds(c1).filter(|(a, b)| b - a <= 0x1000) else {
                                continue;
                            };
                            for (_, c2) in image.calls_in(c1s, c1e) {
                                if !seen.insert(c2) {
                                    continue;
                                }
                                let Some((c2s, c2e)) = image.function_bounds(c2).filter(|(a, b)| b - a <= 0x600) else {
                                    continue;
                                };
                                for (_, vt2) in adrp_add_targets(image, c2s, c2e) {
                                    for off2 in [24usize, 32] {
                                        let Some(cb) = read_vtable_fn(image, vt2 + off2) else {
                                            continue;
                                        };
                                        if !seen.insert(cb) {
                                            continue;
                                        }
                                        let Some((cbs, cbe)) = image.function_bounds(cb).filter(|(a, b)| b - a <= 0x300)
                                        else {
                                            continue;
                                        };
                                        for (_, set_vol) in image.calls_in(cbs, cbe) {
                                            if !seen.insert(set_vol) {
                                                continue;
                                            }
                                            if let Some((vs, ve)) = image.function_bounds(set_vol) {
                                                if let Some(mov_pc) = find_mov_w8_200f(image, vs, ve) {
                                                    clamp_sites.push(mov_pc);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    clamp_sites.sort_unstable();
    clamp_sites.dedup();
    let (Some(amp_to_perceptual_f32), Some(amp_to_perceptual_inner)) = (amp_f32, amp_inner) else {
        return Err("amplitude_to_perceptual_f32 not found from USER_VOLUME".to_owned());
    };
    if clamp_sites.is_empty() {
        return Err("no 200.0f32 volume clamp sites found from USER_VOLUME".to_owned());
    }
    Ok(VolumeBoosterTargets {
        amp_to_perceptual_f32,
        amp_to_perceptual_inner,
        clamp_mov_sites: clamp_sites,
    })
}

fn volume_boost_max_percent() -> f32 {
    if !settings_model::get_or("plugins.VolumeBooster.enabled", false) {
        return 200.0;
    }
    let mult = settings_model::value("plugins.VolumeBooster.multiplier")
        .and_then(|v| v.as_f64())
        .unwrap_or(2.0)
        .clamp(1.0, 5.0);
    // Snap to 100% steps (200..1000) so IEEE-754 f32 low 16 bits are guaranteed zero
    // for single-instruction `movz w8, #hi16, lsl #16` encoding.
    ((200.0 * mult / 100.0).round() as f32 * 100.0).clamp(200.0, 1000.0)
}

extern "C" fn amp_to_perceptual_detour(amp: f32) -> f32 {
    let inner = AMP_TO_PERC_INNER.load(Ordering::Relaxed);
    if inner != 0 && settings_model::get_or("plugins.VolumeBooster.enabled", false) {
        let max_pct = f64::from(volume_boost_max_percent());
        let f: extern "C" fn(f64, f64) -> f64 = unsafe { std::mem::transmute(inner) };
        return f(f64::from(amp), max_pct) as f32;
    }
    let orig = AMP_TO_PERC_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(f32) -> f32 = unsafe { std::mem::transmute(orig) };
    f(amp)
}

fn apply_volume_clamps() {
    let max_f32 = volume_boost_max_percent();
    let hi16 = (max_f32.to_bits() >> 16) as u32;
    let insn = 0x52a0_0008u32 | (hi16 << 5); // movz w8, #hi16, lsl #16
    let bytes = insn.to_le_bytes();
    let sites = VOL_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for addr in sites {
        // SAFETY: each site is a verified `movz w8, #hi16, lsl #16` immediate load in host __TEXT.
        let _ = unsafe { crate::utils::sys::write_code(addr, &bytes) };
    }
}

fn on_volume_setting_change(key: &str) {
    if key == "plugins.VolumeBooster.enabled" || key == "plugins.VolumeBooster.multiplier" {
        apply_volume_clamps();
    }
}

// ---------------------------------------------------------------------------
// Unified ARM64 installer
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> Vec<String> {
    let mut lines = Vec::new();

    match locate_disable_call_idle(image) {
        Ok(target) => match unsafe { Hook::install(target, call_idle_detour as *const () as usize, &CALL_IDLE_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("DisableCallIdle: hooked arm_idle_timer at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("DisableCallIdle: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("DisableCallIdle: {e}")),
    }

    match locate_unlimited_accounts(image) {
        Ok(target) => match unsafe {
            Hook::install(target, can_add_account_detour as *const () as usize, &UNLIMITED_ACC_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("UnlimitedAccounts: hooked can_add_account at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("UnlimitedAccounts: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("UnlimitedAccounts: {e}")),
    }

    match locate_bypass_pin_prompt(image) {
        Ok((a, b)) => {
            let ha = unsafe { Hook::install(a, pin_a_detour as *const () as usize, &PIN_A_TRAMP) };
            let hb = unsafe { Hook::install(b, pin_b_detour as *const () as usize, &PIN_B_TRAMP) };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "BypassPinPrompt: hooked dispatchers at {:#x} and {:#x}",
                        a - image.base,
                        b - image.base
                    ));
                }
                (ra, rb) => lines.push(format!("BypassPinPrompt: hook failed (a={:?}, b={:?})", ra.err(), rb.err())),
            }
        }
        Err(e) => lines.push(format!("BypassPinPrompt: {e}")),
    }

    match locate_limitless_screenshare(image) {
        Ok(target) => match unsafe {
            Hook::install(target, screenshare_quality_detour as *const () as usize, &SCREENSHARE_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "LimitlessScreenshare: hooked can_use_stream_quality at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("LimitlessScreenshare: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("LimitlessScreenshare: {e}")),
    }

    match locate_streaming_codec_disabler(image) {
        Ok(target) => match unsafe {
            Hook::install(target, eq_codec_offers_entry as *const () as usize, &CODEC_OFFERS_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "StreamingCodecDisabler: hooked build_video_codec_offers at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("StreamingCodecDisabler: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("StreamingCodecDisabler: {e}")),
    }

    match locate_no_rpc(image) {
        Ok(target) => match unsafe { Hook::install(target, no_rpc_poll_detour as *const () as usize, &NO_RPC_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("NoRPC: hooked RpcServerFuture::poll at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("NoRPC: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("NoRPC: {e}")),
    }

    match locate_volume_booster(image) {
        Ok(targets) => {
            AMP_TO_PERC_INNER.store(targets.amp_to_perceptual_inner, Ordering::Relaxed);
            match unsafe {
                Hook::install(
                    targets.amp_to_perceptual_f32,
                    amp_to_perceptual_detour as *const () as usize,
                    &AMP_TO_PERC_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    *VOL_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()) = targets.clamp_mov_sites.clone();
                    apply_volume_clamps();
                    settings_model::on_change(on_volume_setting_change);
                    lines.push(format!(
                        "VolumeBooster: hooked amp_to_perceptual at {:#x} ({} clamp sites)",
                        targets.amp_to_perceptual_f32 - image.base,
                        targets.clamp_mov_sites.len(),
                    ));
                }
                Err(e) => lines.push(format!("VolumeBooster: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("VolumeBooster: {e}")),
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_all_arm64_native_plugin_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let idle = locate_disable_call_idle(&image).expect("DisableCallIdle");
        let acc = locate_unlimited_accounts(&image).expect("UnlimitedAccounts");
        let (pin_a, pin_b) = locate_bypass_pin_prompt(&image).expect("BypassPinPrompt");
        let screen = locate_limitless_screenshare(&image).expect("LimitlessScreenshare");
        let codec = locate_streaming_codec_disabler(&image).expect("StreamingCodecDisabler");
        let rpc = locate_no_rpc(&image).expect("NoRPC");
        let vol = locate_volume_booster(&image).expect("VolumeBooster");

        assert!(idle > image.base);
        assert!(acc > image.base);
        assert!(pin_a > image.base && pin_b > image.base && pin_a != pin_b);
        assert!(screen > image.base);
        assert!(codec > image.base);
        assert!(rpc > image.base);
        assert!(vol.amp_to_perceptual_f32 > image.base);
        assert!(vol.amp_to_perceptual_inner > image.base);
        assert!(!vol.clamp_mov_sites.is_empty());
    }
}
