// High-value ARM64 macOS native Phoenix hooks for official Equicord plugins:
// - `DisableCallIdle`       (CallIdleManager::arm_idle_timer)
// - `UnlimitedAccounts`     (can_add_account < 5 gate)
// - `BypassPinPrompt`       (pin_message_shared::toggle dispatchers -> skip_confirm = true)
// - `LimitlessScreenshare`  (can_use_stream_quality predicate)
// - `StreamingCodecDisabler`(build_video_codec_offers 5-byte CodecCap slice filter)
// - `NoRPC`                 (RpcServerFuture::poll -> Poll::Ready(()))
// - `VolumeBooster`         (amplitude_to_perceptual_f32 + live 200.0f32 slider/backend clamps)
// - `BlockKrisp`            (krispGlobalInit -> error fallback to Standard noise suppression)
// - `UnlockedAvatarZoom`    (live FMOV S1, #N.0 patch on ImageCrop UI slider + set_zoom clamp)
// - `NoMosaic`              (layout_mosaic -> host-allocated 1-item full-width vertical rows)
// - `NeverPausePreviews`    (Client::set_app_visible + VideoWants::set_window_visible -> visible=1)
// - `BetterUploadButton`    (ChatPane::on_attach_click -> swap single-click / double-click)
// - `NoTypingAnimation`     (TypingDots::render + run_pulse_animation -> zero stack-local Duration)
//
// Zero hex byte patterns: every target is anchored by unique string literals,
// panic `Location`s, ADRP+ADD xrefs, vtable slots, and deterministic call-graph hops.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet, VecDeque};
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
static KRISP_INIT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NO_MOSAIC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NO_MOSAIC_ALLOC: AtomicUsize = AtomicUsize::new(0);
static NO_MOSAIC_DEALLOC: AtomicUsize = AtomicUsize::new(0);
static APP_VISIBLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static VIDEO_VISIBLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static UPLOAD_BTN_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TYPING_DOTS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PULSE_ANIM_TRAMP: AtomicUsize = AtomicUsize::new(0);

// Live-patchable `mov w8, #0x43480000` (200.0f32) addresses for VolumeBooster.
static VOL_CLAMP_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
// Live-patchable `fmov s1, #2.0` (`0x1e201001`) addresses for UnlockedAvatarZoom.
static ZOOM_CLAMP_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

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
        }
    }

    // Layer 3: direct 1-hop anchors to `set_local_volume` and `set_stream_volume` backend clamps.
    for anchor in [
        b"discord_desktop_voice::voice::user_volume::slider_for::{{closure}}::{{closure}}".as_slice(),
        b"discord_desktop_voice::voice::stream_volume::send_pending::{{closure}}".as_slice(),
    ] {
        for ctor in functions_referencing(image, anchor) {
            let Some((cs, ce)) = image.function_bounds(ctor) else {
                continue;
            };
            for (_, vt) in adrp_add_targets(image, cs, ce) {
                for off in [24usize, 32] {
                    let Some(poll_fn) = read_vtable_fn(image, vt + off) else {
                        continue;
                    };
                    let Some((ps, pe)) = image.function_bounds(poll_fn) else {
                        continue;
                    };
                    for (_, set_vol) in image.calls_in(ps, pe) {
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

    clamp_sites.sort_unstable();
    clamp_sites.dedup();
    let (Some(amp_to_perceptual_f32), Some(amp_to_perceptual_inner)) = (amp_f32, amp_inner) else {
        return Err("amplitude_to_perceptual_f32 not found from USER_VOLUME".to_owned());
    };
    if clamp_sites.len() < 3 {
        return Err(format!(
            "expected >=3 VolumeBooster 200.0f32 clamp sites (UI + local + stream), found {}",
            clamp_sites.len()
        ));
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
// 8. BlockKrisp — `krispGlobalInit(working_dir, log_cb, log_level) -> i32`
// ---------------------------------------------------------------------------

pub fn locate_block_krisp(image: &Image) -> Result<usize, String> {
    let fns: Vec<usize> = functions_referencing(image, b"krispGlobalInit: Null input argument")
        .into_iter()
        .collect();
    match fns[..] {
        [target] => Ok(target),
        _ => Err(format!("krispGlobalInit not unique ({} matches)", fns.len())),
    }
}

extern "C" fn krisp_init_detour(working_dir: *const c_void, log_cb: *const c_void, log_level: i32) -> i32 {
    if settings_model::get_or("plugins.BlockKrisp.enabled", false) {
        return 1;
    }
    let orig = KRISP_INIT_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const c_void, i32) -> i32 = unsafe { std::mem::transmute(orig) };
    f(working_dir, log_cb, log_level)
}

// ---------------------------------------------------------------------------
// 9. UnlockedAvatarZoom — live FMOV S1, #N.0 on ImageCrop UI slider & set_zoom
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct UnlockedAvatarZoomTargets {
    pub slider_max_site: usize,
    pub set_zoom_max_site: usize,
}

const FMOV_S0_1_0: u32 = 0x1e2e_1000;
const FMOV_S1_1_0: u32 = 0x1e2e_1001;
const FMOV_S1_2_0: u32 = 0x1e20_1001;

// Exact ARM64 FMOV S1, #imm8 encodings for integer zoom multipliers 2..=16.
const FMOV_S1_INT_IMM8: [u8; 15] = [
    0x00, // 2.0
    0x08, // 3.0
    0x10, // 4.0
    0x14, // 5.0
    0x18, // 6.0
    0x1c, // 7.0
    0x20, // 8.0
    0x22, // 9.0
    0x24, // 10.0
    0x26, // 11.0
    0x28, // 12.0
    0x2a, // 13.0
    0x2c, // 14.0
    0x2e, // 15.0
    0x30, // 16.0
];

fn encode_fmov_s1_zoom(mult: usize) -> u32 {
    let clamped = mult.clamp(2, 16);
    let imm8 = u32::from(FMOV_S1_INT_IMM8[clamped - 2]);
    0x1e20_1001u32 | (imm8 << 13)
}

pub fn locate_unlocked_avatar_zoom(image: &Image) -> Result<UnlockedAvatarZoomTargets, String> {
    let mut crop_fns: Vec<usize> = image
        .functions_at_column(b"discord-desktop-profile/src/nav/settings/image_crop.rs", 25)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    crop_fns.sort_unstable();
    crop_fns.dedup();
    if crop_fns.is_empty() {
        return Err("ImageCrop::new not found via image_crop.rs col 25".to_owned());
    }

    // Site 1: direct callee of an image_crop.rs col 25 function containing `fmov s0, #1.0; fmov s1, #2.0`.
    let mut slider_sites = Vec::new();
    let mut crop_new_candidates = Vec::new();
    for &cand in &crop_fns {
        let Some((c_start, c_end)) = image.function_bounds(cand) else {
            continue;
        };
        let mut found_here = false;
        for (_, callee) in image.calls_in(c_start, c_end) {
            let Some((cs, ce)) = image.function_bounds(callee) else {
                continue;
            };
            let mut pc = cs;
            while pc + 8 <= ce {
                if read_u32(image, pc) == Some(FMOV_S0_1_0) && read_u32(image, pc + 4) == Some(FMOV_S1_2_0) {
                    slider_sites.push(pc + 4);
                    found_here = true;
                }
                pc += 4;
            }
        }
        if found_here {
            crop_new_candidates.push(cand);
        }
    }
    slider_sites.sort_unstable();
    slider_sites.dedup();
    let ([slider_max_site], [crop_new]) = (slider_sites.as_slice(), crop_new_candidates.as_slice()) else {
        return Err(format!(
            "UnlockedAvatarZoom slider max site not unique (sites={}, roots={})",
            slider_sites.len(),
            crop_new_candidates.len()
        ));
    };
    let slider_max_site = *slider_max_site;
    let crop_new = *crop_new;

    // Site 2: Bounded BFS (max 2500 nodes, depth <= 6, handler size <= 0x2000)
    // from `crop_new` across calls + vtables (+0x20) + tail branches to find `ImageCropState::set_zoom`
    // (`<= 0x100` bytes, `fmov s1, #1.0` followed within 16B by `fmov s1, #2.0`).
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((crop_new, 0usize));
    let mut set_zoom_sites = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 6 || visited.len() > 2500 || !visited.insert(func) {
            continue;
        }
        let Some((fs, fe)) = image.function_bounds(func) else {
            continue;
        };
        let fsize = fe - fs;
        if fsize <= 0x100 {
            let mut pc = fs;
            while pc + 16 <= fe {
                if read_u32(image, pc) == Some(FMOV_S1_1_0) {
                    for off in [4usize, 8, 12, 16] {
                        if pc + off + 4 <= fe && read_u32(image, pc + off) == Some(FMOV_S1_2_0) {
                            set_zoom_sites.push(pc + off);
                        }
                    }
                }
                pc += 4;
            }
        }
        if depth < 6 && fsize <= 0x2000 {
            for (_, raw_callee) in image.calls_in(fs, fe) {
                let target = follow_tail_branches(image, raw_callee);
                if !visited.contains(&target) && image.function_bounds(target).is_some_and(|(s, e)| e - s <= 0x2000) {
                    queue.push_back((target, depth + 1));
                }
            }
            for (_, vt) in adrp_add_targets(image, fs, fe) {
                if let Some(vf) = read_vtable_fn(image, vt + 0x20) {
                    let target = follow_tail_branches(image, vf);
                    if !visited.contains(&target) && image.function_bounds(target).is_some_and(|(s, e)| e - s <= 0x2000)
                    {
                        queue.push_back((target, depth + 1));
                    }
                }
            }
        }
    }
    set_zoom_sites.sort_unstable();
    set_zoom_sites.dedup();
    let [set_zoom_max_site] = set_zoom_sites[..] else {
        return Err(format!(
            "UnlockedAvatarZoom set_zoom max site not unique ({} matches)",
            set_zoom_sites.len()
        ));
    };

    Ok(UnlockedAvatarZoomTargets {
        slider_max_site,
        set_zoom_max_site,
    })
}

fn avatar_zoom_multiplier() -> usize {
    if !settings_model::get_or("plugins.UnlockedAvatarZoom.enabled", false) {
        return 2;
    }
    settings_model::value("plugins.UnlockedAvatarZoom.zoomMultiplier")
        .and_then(|v| v.as_f64())
        .map(|n| n.round() as usize)
        .unwrap_or(4)
        .clamp(2, 16)
}

fn apply_avatar_zoom() {
    let insn = encode_fmov_s1_zoom(avatar_zoom_multiplier());
    let bytes = insn.to_le_bytes();
    let sites = ZOOM_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for addr in sites {
        // SAFETY: each site is a verified `fmov s1, #imm8` instruction in host __TEXT.
        let _ = unsafe { crate::utils::sys::write_code(addr, &bytes) };
    }
}

fn on_avatar_zoom_setting_change(key: &str) {
    if key == "plugins.UnlockedAvatarZoom.enabled" || key == "plugins.UnlockedAvatarZoom.zoomMultiplier" {
        apply_avatar_zoom();
    }
}

// ---------------------------------------------------------------------------
// 10. NoMosaic — `layout_mosaic(ratios, len, max_width: s0, sret x8)`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct NoMosaicTargets {
    pub layout_mosaic: usize,
    pub host_alloc: usize,
    pub host_dealloc: usize,
}

#[repr(C)]
struct RawVec<T> {
    cap: usize,
    ptr: *mut T,
    len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MosaicCol {
    idx_cap: usize,
    idx_ptr: *mut usize,
    idx_len: usize,
    width: f32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MosaicRow {
    cols_cap: usize,
    cols_ptr: *mut MosaicCol,
    cols_len: usize,
    height: f32,
    flag: u8,
    _pad: [u8; 3],
}

pub fn locate_no_mosaic(image: &Image) -> Result<NoMosaicTargets, String> {
    let notice_fns: Vec<usize> = functions_referencing(image, b"mosaicclip-message-notice")
        .into_iter()
        .collect();
    if notice_fns.len() < 2 {
        return Err(format!("mosaicclip-message-notice callers < 2 ({})", notice_fns.len()));
    }

    // Collect depth-1 and depth-2 callees per notice function, then intersect and filter for `cmp x1, #4`.
    let mut sets: Vec<BTreeSet<usize>> = Vec::with_capacity(notice_fns.len());
    for &f in &notice_fns {
        let mut reachable = BTreeSet::new();
        if let Some((s, e)) = image.function_bounds(f) {
            for (_, c1) in image.calls_in(s, e) {
                reachable.insert(c1);
                if let Some((s2, e2)) = image.function_bounds(c1) {
                    for (_, c2) in image.calls_in(s2, e2) {
                        reachable.insert(c2);
                    }
                }
            }
        }
        sets.push(reachable);
    }

    let mut common = sets[0].clone();
    for s in &sets[1..] {
        common.retain(|x| s.contains(x));
    }

    // `cmp x1, #4` = `subs xzr, x1, #4` = `0xf100_103f`.
    const CMP_X1_4: u32 = 0xf100_103f;
    let mut candidates = Vec::new();
    for f in common {
        let Some((s, e)) = image.function_bounds(f) else {
            continue;
        };
        let mut pc = s;
        while pc + 4 <= e {
            if read_u32(image, pc) == Some(CMP_X1_4) {
                candidates.push(f);
                break;
            }
            pc += 4;
        }
    }
    let [layout_mosaic] = candidates[..] else {
        return Err(format!("layout_mosaic not unique ({} matches)", candidates.len()));
    };

    // Locate host_alloc (via tiny 8-byte `mov w0, #0x20; b host_alloc` thunk called by layout_mosaic)
    // and host_dealloc (`mov w1, #0x40; bl host_dealloc` inside layout_mosaic).
    let Some((ms, me)) = image.function_bounds(layout_mosaic) else {
        return Err("layout_mosaic missing bounds".to_owned());
    };
    const MOV_W0_0X20: u32 = 0x5280_0400; // movz w0, #0x20
    const MOV_W1_0X40: u32 = 0x5280_0801; // movz w1, #0x40

    let mut allocs = Vec::new();
    let mut deallocs = Vec::new();
    for (call_site, callee) in image.calls_in(ms, me) {
        if let Some((ts, te)) = image.function_bounds(callee) {
            if te - ts == 8 && read_u32(image, ts) == Some(MOV_W0_0X20) {
                if let Some(w1) = read_u32(image, ts + 4) {
                    if let Ins::B(dest) = arm64::decode(w1, ts + 4) {
                        allocs.push(dest);
                    }
                }
            }
        }
        if call_site >= ms + 4 && read_u32(image, call_site - 4) == Some(MOV_W1_0X40) {
            if let Some((ds, de)) = image.function_bounds(callee) {
                if de - ds <= 0x10 {
                    deallocs.push(callee);
                }
            }
        }
    }
    allocs.sort_unstable();
    allocs.dedup();
    deallocs.sort_unstable();
    deallocs.dedup();
    let ([host_alloc], [host_dealloc]) = (allocs.as_slice(), deallocs.as_slice()) else {
        return Err(format!(
            "NoMosaic host allocators not unique (alloc={}, dealloc={})",
            allocs.len(),
            deallocs.len()
        ));
    };

    Ok(NoMosaicTargets {
        layout_mosaic,
        host_alloc: *host_alloc,
        host_dealloc: *host_dealloc,
    })
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_no_mosaic_entry",
    ".p2align 2",
    "_eq_no_mosaic_entry:",
    "    mov x2, x8",
    "    b _eq_no_mosaic_detour",
    ".globl _eq_call_no_mosaic_tramp",
    ".p2align 2",
    "_eq_call_no_mosaic_tramp:",
    "    mov x16, x0",
    "    mov x8, x1",
    "    mov x0, x2",
    "    mov x1, x3",
    "    br x16",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_no_mosaic_entry();
    fn eq_call_no_mosaic_tramp(
        tramp: usize,
        sret: *mut RawVec<MosaicRow>,
        ratios: *const f32,
        len: usize,
        max_width: f32,
    );
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_no_mosaic_detour(ratios: *const f32, len: usize, sret: *mut RawVec<MosaicRow>, max_width: f32) {
    let tramp = NO_MOSAIC_TRAMP.load(Ordering::Acquire);
    let alloc_addr = NO_MOSAIC_ALLOC.load(Ordering::Relaxed);
    let dealloc_addr = NO_MOSAIC_DEALLOC.load(Ordering::Relaxed);
    if !settings_model::get_or("plugins.NoMosaic.enabled", false)
        || ratios.is_null()
        || sret.is_null()
        || len <= 1
        || len > 128
        || alloc_addr == 0
        || dealloc_addr == 0
    {
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    let host_alloc: extern "C" fn(usize) -> *mut u8 = unsafe { std::mem::transmute(alloc_addr) };
    let host_dealloc: extern "C" fn(*mut u8, usize) = unsafe { std::mem::transmute(dealloc_addr) };
    let out_bytes = len * core::mem::size_of::<MosaicRow>();
    let out_ptr = host_alloc(out_bytes) as *mut MosaicRow;
    if out_ptr.is_null() {
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    let mut built = 0usize;
    for i in 0..len {
        let mut tmp = RawVec::<MosaicRow> {
            cap: 0,
            ptr: core::ptr::null_mut(),
            len: 0,
        };
        unsafe { eq_call_no_mosaic_tramp(tramp, &mut tmp, ratios.add(i), 1, max_width) };
        if tmp.len == 1 && !tmp.ptr.is_null() {
            unsafe {
                let row = *tmp.ptr;
                if row.cols_len >= 1 && !row.cols_ptr.is_null() {
                    let col = &*row.cols_ptr;
                    if col.idx_len >= 1 && !col.idx_ptr.is_null() {
                        *col.idx_ptr = i;
                    }
                }
                *out_ptr.add(built) = row;
                built += 1;
                if tmp.cap > 0 {
                    host_dealloc(tmp.ptr as *mut u8, tmp.cap * core::mem::size_of::<MosaicRow>());
                }
            }
        } else if !tmp.ptr.is_null() && tmp.cap > 0 {
            host_dealloc(tmp.ptr as *mut u8, tmp.cap * core::mem::size_of::<MosaicRow>());
        }
    }

    if built == 0 {
        host_dealloc(out_ptr as *mut u8, out_bytes);
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    unsafe {
        *sret = RawVec {
            cap: len,
            ptr: out_ptr,
            len: built,
        };
    }
}

// ---------------------------------------------------------------------------
// 11. NeverPausePreviews — `Client::set_app_visible` + `VideoWants::set_window_visible`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct NeverPausePreviewsTargets {
    pub set_app_visible: usize,
    pub set_window_visible: usize,
}

pub fn locate_never_pause_previews(image: &Image) -> Result<NeverPausePreviewsTargets, String> {
    // Target A: `Client::set_app_visible` via `"set_app_visible"` command table entry.
    let mut app_visible_candidates = Vec::new();
    for str_addr in image.find(b"set_app_visible") {
        for entry_addr in image.pointer_refs(str_addr) {
            let Some(len_bytes) = image.read(entry_addr + 8, 8) else {
                continue;
            };
            let name_len = u64::from_le_bytes(len_bytes.try_into().unwrap());
            if name_len != 15 {
                continue;
            }
            let Some(handler_fn) = read_vtable_fn(image, entry_addr + 16) else {
                continue;
            };
            let Some((hs, he)) = image.function_bounds(handler_fn) else {
                continue;
            };
            for (_, vt) in adrp_add_targets(image, hs, he) {
                let Some(poll_fn) = read_vtable_fn(image, vt + 24) else {
                    continue;
                };
                let Some((ps, pe)) = image.function_bounds(poll_fn) else {
                    continue;
                };
                for (_, callee) in image.calls_in(ps, pe) {
                    let Some((cs, ce)) = image.function_bounds(callee) else {
                        continue;
                    };
                    // `Client::set_app_visible` stores `w19` at `[x21, #0x62]` and has body size 0x180..=0x600.
                    if ce - cs >= 0x180 && ce - cs <= 0x600 {
                        let mut pc = cs;
                        while pc + 4 <= ce {
                            if let Some(w) = read_u32(image, pc) {
                                if matches!(
                                    arm64::decode(w, pc),
                                    Ins::Store { offset: 0x62, size: 1, .. }
                                ) {
                                    app_visible_candidates.push(callee);
                                    break;
                                }
                            }
                            pc += 4;
                        }
                    }
                }
            }
        }
    }
    app_visible_candidates.sort_unstable();
    app_visible_candidates.dedup();
    let [set_app_visible] = app_visible_candidates[..] else {
        return Err(format!(
            "Client::set_app_visible not unique ({} matches)",
            app_visible_candidates.len()
        ));
    };

    // Target B: `VideoWants::set_window_visible` via `"video: picture in picture reported"`
    // -> last `bl` (`set_video_pip_open`) -> `SetPipOpen` (`mov w8, #0x34`) -> next fn (`mov w8, #0x33`).
    const MOV_W8_0X34: u32 = 0x5280_0688; // movz w8, #0x34
    const MOV_W8_0X33: u32 = 0x5280_0668; // movz w8, #0x33

    let pip_fns: Vec<usize> = functions_referencing(image, b"video: picture in picture reported")
        .into_iter()
        .collect();
    let [pip_fn] = pip_fns[..] else {
        return Err(format!("video pip anchor not unique ({} matches)", pip_fns.len()));
    };
    let Some((ps, pe)) = image.function_bounds(pip_fn) else {
        return Err("video pip anchor missing bounds".to_owned());
    };
    let mut win_vis_candidates = Vec::new();
    for (_, callee) in image.calls_in(ps, pe) {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, sub) in image.calls_in(cs, ce) {
            let Some((ss, se)) = image.function_bounds(sub) else {
                continue;
            };
            let has_34 = (ss..se).step_by(4).any(|pc| read_u32(image, pc) == Some(MOV_W8_0X34));
            if has_34 {
                // Next function immediately after `SetPipOpen` contains `mov w8, #0x33`.
                let mut probe = se;
                for _ in 0..4 {
                    let Some((ns, ne)) = image.function_bounds(probe) else {
                        break;
                    };
                    if (ns..ne).step_by(4).any(|pc| read_u32(image, pc) == Some(MOV_W8_0X33)) {
                        win_vis_candidates.push(ns);
                        break;
                    }
                    probe = ne;
                }
            }
        }
    }
    win_vis_candidates.sort_unstable();
    win_vis_candidates.dedup();
    let [set_window_visible] = win_vis_candidates[..] else {
        return Err(format!(
            "VideoWants::set_window_visible not unique ({} matches)",
            win_vis_candidates.len()
        ));
    };

    Ok(NeverPausePreviewsTargets {
        set_app_visible,
        set_window_visible,
    })
}

extern "C" fn app_visible_detour(client: *const c_void, visible: u8) {
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        1
    } else {
        visible
    };
    let orig = APP_VISIBLE_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
    f(client, effective);
}

extern "C" fn video_visible_detour(actor: *const c_void, visible: u8) {
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        1
    } else {
        visible
    };
    let orig = VIDEO_VISIBLE_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
    f(actor, effective);
}

// ---------------------------------------------------------------------------
// 12. BetterUploadButton — `ChatPane::on_attach_click(pane, click_count, win, cx)`
// ---------------------------------------------------------------------------

pub fn locate_better_upload_button(image: &Image) -> Result<usize, String> {
    let sites: Vec<usize> = image
        .find(b"CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    if sites.is_empty() {
        return Err("CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL not found".to_owned());
    }

    // `cmp x22, #2` = `subs xzr, x22, #2` = `0xf100_0adf`.
    const CMP_X22_2: u32 = 0xf100_0adf;

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for site in sites {
        if let Some((_, fe)) = image.function_bounds(site) {
            let end = (site + 0x2a0).min(fe);
            for (_, callee) in image.calls_in(site, end) {
                queue.push_back((follow_tail_branches(image, callee), 0usize));
            }
        }
    }

    let mut matches = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 5 || visited.len() > 2500 || !visited.insert(func) {
            continue;
        }
        let Some((fs, fe)) = image.function_bounds(func) else {
            continue;
        };
        let fsize = fe - fs;
        if fsize <= 0x100 {
            let cmp_count = (fs..fe)
                .step_by(4)
                .filter(|&pc| read_u32(image, pc) == Some(CMP_X22_2))
                .count();
            if cmp_count >= 2 {
                matches.push(func);
                continue;
            }
        }
        if depth < 5 && fsize <= 0x2000 {
            for (_, raw_callee) in image.calls_in(fs, fe) {
                let next = follow_tail_branches(image, raw_callee);
                if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                    queue.push_back((next, depth + 1));
                }
            }
            for (_, vt) in adrp_add_targets(image, fs, fe) {
                if let Some(vf) = read_vtable_fn(image, vt + 0x20) {
                    let next = follow_tail_branches(image, vf);
                    if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    match matches[..] {
        [target] => Ok(target),
        _ => Err(format!("ChatPane::on_attach_click not unique ({} matches)", matches.len())),
    }
}

extern "C" fn upload_button_detour(pane: *mut c_void, click_count: usize, window: *mut c_void, cx: *mut c_void) {
    let effective = if settings_model::get_or("plugins.BetterUploadButton.enabled", false) {
        match click_count {
            1 => 2,
            2 => 1,
            other => other,
        }
    } else {
        click_count
    };
    let orig = UPLOAD_BTN_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, usize, *mut c_void, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(pane, effective, window, cx);
}

// ---------------------------------------------------------------------------
// 13. NoTypingAnimation — `TypingDots::render` + `run_pulse_animation`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct NoTypingAnimationTargets {
    pub typing_dots_render: usize,
    pub run_pulse_animation: usize,
}

pub fn locate_no_typing_animation(image: &Image) -> Result<NoTypingAnimationTargets, String> {
    let mut render_fns: Vec<usize> = image
        .functions_at_column(b"leyline/src/typing_dots_native.rs", 9)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    render_fns.sort_unstable();
    render_fns.dedup();
    let [typing_dots_render] = render_fns[..] else {
        return Err(format!("TypingDots::render not unique ({} matches)", render_fns.len()));
    };
    let Some((rs, re)) = image.function_bounds(typing_dots_render) else {
        return Err("TypingDots::render missing bounds".to_owned());
    };
    // Unique `bl` returning `(bool, f32)` in `(w0, s0)` — immediately followed
    // (within 4..=12 bytes) by both storing `s0` (`str s0, [...]`) and loading
    // `fmov s0, #1.0` (`0x1e2e1000`) for the resting opacity.
    let mut anim_fns = Vec::new();
    for (site, callee) in image.calls_in(rs, re) {
        let has_store_s0 = (4usize..=12)
            .step_by(4)
            .any(|off| site + off + 4 <= re && read_u32(image, site + off).is_some_and(|w| (w & 0xffc0_001f) == 0xbd00_0000));
        let has_fmov_1 = (4usize..=12)
            .step_by(4)
            .any(|off| site + off + 4 <= re && read_u32(image, site + off) == Some(FMOV_S0_1_0));
        if has_store_s0 && has_fmov_1 {
            anim_fns.push(callee);
        }
    }
    anim_fns.sort_unstable();
    anim_fns.dedup();
    let [run_pulse_animation] = anim_fns[..] else {
        return Err(format!(
            "run_pulse_animation not unique ({} matches)",
            anim_fns.len()
        ));
    };
    Ok(NoTypingAnimationTargets {
        typing_dots_render,
        run_pulse_animation,
    })
}

thread_local! {
    static IN_TYPING_DOTS: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_arch = "aarch64")]
struct TypingDotsGuard(bool);

#[cfg(target_arch = "aarch64")]
impl Drop for TypingDotsGuard {
    fn drop(&mut self) {
        IN_TYPING_DOTS.with(|c| c.set(self.0));
    }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_typing_dots_detour(self_ptr: usize, window: usize, cx: usize, sret_out: *mut u8) {
    let prev = IN_TYPING_DOTS.with(|c| c.get());
    let suppress = settings_model::get_or("plugins.NoTypingAnimation.enabled", false);
    IN_TYPING_DOTS.with(|c| c.set(suppress));
    let _guard = TypingDotsGuard(prev);
    let tramp = TYPING_DOTS_TRAMP.load(Ordering::Acquire);
    unsafe {
        arm64::call_sret(tramp, sret_out, [self_ptr, window, cx, 0, 0, 0, 0, 0]);
    }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_should_suppress_typing_anim() -> u32 {
    u32::from(IN_TYPING_DOTS.with(|c| c.get()))
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_typing_dots_entry",
    ".p2align 2",
    "_eq_typing_dots_entry:",
    "    mov x3, x8",
    "    b _eq_typing_dots_detour",
    ".globl _eq_pulse_anim_entry",
    ".p2align 2",
    "_eq_pulse_anim_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    bl _eq_should_suppress_typing_anim",
    "    cbz w0, 1f",
    "    ldr x1, [sp, #24]",
    "    cbz x1, 1f",
    "    stp xzr, xzr, [x1]",
    "    stp xzr, xzr, [x1, #16]",
    "1:",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    adrp x16, {pulse_tramp}@PAGE",
    "    ldr x16, [x16, {pulse_tramp}@PAGEOFF]",
    "    br x16",
    pulse_tramp = sym PULSE_ANIM_TRAMP,
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_typing_dots_entry();
    fn eq_pulse_anim_entry();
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

    match locate_block_krisp(image) {
        Ok(target) => match unsafe { Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("BlockKrisp: hooked krispGlobalInit at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("BlockKrisp: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BlockKrisp: {e}")),
    }

    match locate_unlocked_avatar_zoom(image) {
        Ok(targets) => {
            *ZOOM_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()) =
                vec![targets.slider_max_site, targets.set_zoom_max_site];
            apply_avatar_zoom();
            settings_model::on_change(on_avatar_zoom_setting_change);
            lines.push(format!(
                "UnlockedAvatarZoom: patched slider at {:#x} and set_zoom at {:#x}",
                targets.slider_max_site - image.base,
                targets.set_zoom_max_site - image.base,
            ));
        }
        Err(e) => lines.push(format!("UnlockedAvatarZoom: {e}")),
    }

    match locate_no_mosaic(image) {
        Ok(targets) => {
            NO_MOSAIC_ALLOC.store(targets.host_alloc, Ordering::Relaxed);
            NO_MOSAIC_DEALLOC.store(targets.host_dealloc, Ordering::Relaxed);
            match unsafe { Hook::install(targets.layout_mosaic, eq_no_mosaic_entry as *const () as usize, &NO_MOSAIC_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "NoMosaic: hooked layout_mosaic at {:#x}",
                        targets.layout_mosaic - image.base
                    ));
                }
                Err(e) => lines.push(format!("NoMosaic: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("NoMosaic: {e}")),
    }

    match locate_never_pause_previews(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.set_app_visible,
                    app_visible_detour as *const () as usize,
                    &APP_VISIBLE_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.set_window_visible,
                    video_visible_detour as *const () as usize,
                    &VIDEO_VISIBLE_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "NeverPausePreviews: hooked set_app_visible at {:#x} and set_window_visible at {:#x}",
                        targets.set_app_visible - image.base,
                        targets.set_window_visible - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "NeverPausePreviews: hook failed (app={:?}, video={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("NeverPausePreviews: {e}")),
    }

    match locate_better_upload_button(image) {
        Ok(target) => match unsafe {
            Hook::install(target, upload_button_detour as *const () as usize, &UPLOAD_BTN_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "BetterUploadButton: hooked on_attach_click at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("BetterUploadButton: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BetterUploadButton: {e}")),
    }

    match locate_no_typing_animation(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.typing_dots_render,
                    eq_typing_dots_entry as *const () as usize,
                    &TYPING_DOTS_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.run_pulse_animation,
                    eq_pulse_anim_entry as *const () as usize,
                    &PULSE_ANIM_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "NoTypingAnimation: hooked TypingDots::render at {:#x} and run_pulse_animation at {:#x}",
                        targets.typing_dots_render - image.base,
                        targets.run_pulse_animation - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "NoTypingAnimation: hook failed (render={:?}, pulse={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("NoTypingAnimation: {e}")),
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
        let krisp = locate_block_krisp(&image).expect("BlockKrisp");
        let zoom = locate_unlocked_avatar_zoom(&image).expect("UnlockedAvatarZoom");
        let mosaic = locate_no_mosaic(&image).expect("NoMosaic");
        let preview = locate_never_pause_previews(&image).expect("NeverPausePreviews");
        let upload = locate_better_upload_button(&image).expect("BetterUploadButton");
        let typing = locate_no_typing_animation(&image).expect("NoTypingAnimation");

        assert!(idle > image.base);
        assert!(acc > image.base);
        assert!(pin_a > image.base && pin_b > image.base && pin_a != pin_b);
        assert!(screen > image.base);
        assert!(codec > image.base);
        assert!(rpc > image.base);
        assert!(vol.amp_to_perceptual_f32 > image.base);
        assert!(vol.amp_to_perceptual_inner > image.base);
        assert!(vol.clamp_mov_sites.len() >= 3);
        assert!(krisp > image.base);
        assert!(zoom.slider_max_site > image.base && zoom.set_zoom_max_site > image.base);
        assert_ne!(zoom.slider_max_site, zoom.set_zoom_max_site);
        assert!(mosaic.layout_mosaic > image.base);
        assert!(mosaic.host_alloc > image.base && mosaic.host_dealloc > image.base);
        assert!(preview.set_app_visible > image.base && preview.set_window_visible > image.base);
        assert!(upload > image.base);
        assert!(typing.typing_dots_render > image.base && typing.run_pulse_animation > image.base);
    }

    #[test]
    fn encodes_fmov_s1_zoom_multipliers() {
        assert_eq!(encode_fmov_s1_zoom(2), FMOV_S1_2_0);
        assert_eq!(encode_fmov_s1_zoom(3), 0x1e21_1001);
        assert_eq!(encode_fmov_s1_zoom(4), 0x1e22_1001);
        assert_eq!(encode_fmov_s1_zoom(8), 0x1e24_1001);
        assert_eq!(encode_fmov_s1_zoom(16), 0x1e26_1001);
        assert_eq!(encode_fmov_s1_zoom(99), 0x1e26_1001);
    }
}
