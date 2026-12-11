// Native Equicord settings section, prepended to the sidebar's section table.

pub mod tabs;

use core::arch::global_asm;
use core::fmt;
use core::mem::transmute;
use core::ops::RangeInclusive;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use crate::components::gpui;
use crate::utils::arguments;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::sys;

// id-hash: a map key, exact hash algorithm unknown; a distinct value works live.
const EQ_ID_HASH: u64 = 0x45717569636f7264;
const EQ_SECTION_HASH: u64 = 0x53514569636f7264;
const SECTION_ARGUMENTS: usize = 6;

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static PAGE_AT: AtomicUsize = AtomicUsize::new(0);
static SECTION_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_CTOR: AtomicUsize = AtomicUsize::new(0);
static NAV_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NORMALIZE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PARENT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PAGE_NAME_TRAMP: AtomicUsize = AtomicUsize::new(0);
static WRITE_STR: AtomicUsize = AtomicUsize::new(0);
#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
static SETTINGS_SCROLL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static OUTER_SCROLL_VALID: AtomicBool = AtomicBool::new(false);
static OUTER_SCROLL_Y: AtomicU32 = AtomicU32::new(0);
static OUTER_VIEWPORT_H: AtomicU32 = AtomicU32::new(0);
static OUTER_SCROLL_RESET: AtomicBool = AtomicBool::new(false);
static ROWS_MOUNTED: AtomicBool = AtomicBool::new(false);
static ROWS_COVER_FROM: AtomicU32 = AtomicU32::new(0);
static ROWS_COVER_UNTIL: AtomicU32 = AtomicU32::new(0);
#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
static REDRAW_ASKED: AtomicBool = AtomicBool::new(false);
#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
static REDRAW_REFUSED: AtomicBool = AtomicBool::new(false);
#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
static SETTINGS_SCROLL_LOGGED: AtomicBool = AtomicBool::new(false);
#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
static SETTINGS_SCROLL_UNREAD: AtomicU32 = AtomicU32::new(0);

const EQ_ID: &str = "DESKTOP_EQUICORD_SECTION";
const EQ_NAME: &str = "Equicord Settings";
const FIRST_PAGE: u8 = 30;
const PAGE_LABELS: [(&str, &str, &str); 8] = [
    ("Equicord", "DESKTOP_EQUICORD", "icons/Settings.svg"),
    ("Plugins", "DESKTOP_EQUICORD_PLUGINS", "icons/PuzzlePiece.svg"),
    ("Themes", "DESKTOP_EQUICORD_THEMES", "icons/PaintPalette.svg"),
    ("Updater", "DESKTOP_EQUICORD_UPDATER", "icons/Download.svg"),
    ("Changelog", "DESKTOP_EQUICORD_CHANGELOG", "icons/Paper.svg"),
    ("Cloud", "DESKTOP_EQUICORD_CLOUD", "icons/Cloud.svg"),
    (
        "Backup & Restore",
        "DESKTOP_EQUICORD_BACKUP_RESTORE",
        "icons/Refresh.svg",
    ),
    ("Startup Timings", "DESKTOP_EQUICORD_STARTUP_TIMINGS", "icons/Clock.svg"),
];
const END_PAGE: u8 = FIRST_PAGE + PAGE_LABELS.len() as u8;

static EQ_SECTION_PAGEIDS: [u8; PAGE_LABELS.len()] = {
    let mut ids = [0; PAGE_LABELS.len()];
    let mut i = 0;
    while i < ids.len() {
        ids[i] = FIRST_PAGE + i as u8;
        i += 1;
    }
    ids
};

#[cfg(target_arch = "x86_64")]
extern "C-unwind" {
    fn eq_section_detour(out: usize, view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize;
}

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_section_detour(view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize;
}

// Section render takes stack arguments, so the native path must be a tail jump.
#[cfg(target_arch = "x86_64")]
macro_rules! section_detour {
    ($view:literal) => {
        global_asm!(
            ".globl eq_section_detour",
            ".p2align 4",
            "eq_section_detour:",
            "    mov rax, qword ptr [rip + {page_at}]",
            concat!("    movzx eax, byte ptr [", $view, " + rax]"),
            "    sub eax, {first}",
            "    cmp eax, {count}",
            "    jb 2f",
            "    jmp qword ptr [rip + {tramp}]",
            "2:",
            "    jmp {render}",
            page_at = sym PAGE_AT,
            tramp = sym SECTION_TRAMP,
            render = sym eq_section_render,
            first = const FIRST_PAGE,
            count = const PAGE_LABELS.len(),
        );
    };
}
#[cfg(all(target_arch = "x86_64", windows))]
section_detour!("rdx");
#[cfg(all(target_arch = "x86_64", not(windows)))]
section_detour!("rsi");

#[cfg(target_arch = "aarch64")]
global_asm!(
    ".globl _eq_section_detour",
    ".p2align 2",
    "_eq_section_detour:",
    "    adrp x9, {page_at}@PAGE",
    "    ldr x9, [x9, {page_at}@PAGEOFF]",
    "    ldrb w10, [x0, x9]",
    "    sub w10, w10, #{first}",
    "    cmp w10, #{count}",
    "    b.lo 2f",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    br x16",
    "2:",
    "    mov x5, x8",
    "    b {render}",
    page_at = sym PAGE_AT,
    tramp = sym SECTION_TRAMP,
    render = sym eq_section_render,
    first = const FIRST_PAGE,
    count = const PAGE_LABELS.len(),
);

#[cfg(not(target_arch = "aarch64"))]
extern "C" fn eq_label_detour(sret: *mut u8, page: u8) -> *mut u8 {
    let index = page.wrapping_sub(FIRST_PAGE) as usize;
    // SAFETY: the trampoline and constructor use the host's ABI. The
    // constructor takes the same borrowed name layout as the original label function.
    unsafe {
        if let Some(&(name, id, _)) = PAGE_LABELS.get(index) {
            let text = [name.as_ptr() as usize, name.len(), 1, 0];
            let ctor: extern "C" fn(*mut u8, *const u8, usize, u64, &[usize; 4]) =
                transmute(LABEL_CTOR.load(Ordering::Relaxed));
            ctor(sret, id.as_ptr(), id.len(), EQ_ID_HASH + index as u64, &text);
            sret
        } else {
            let original: extern "C" fn(*mut u8, u8) -> *mut u8 = transmute(LABEL_TRAMP.load(Ordering::Relaxed));
            original(sret, page)
        }
    }
}

#[cfg(target_arch = "aarch64")]
global_asm!(
    ".globl _eq_label_entry",
    ".p2align 2",
    "_eq_label_entry:",
    "    mov x1, x8",
    "    b _eq_label_detour_arm64",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_label_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_label_detour_arm64(page: u8, sret: *mut u8) -> crate::utils::arm64::Pair {
    let index = page.wrapping_sub(FIRST_PAGE) as usize;
    // SAFETY: the trampoline and constructor use the host's ABI (sret in x8).
    unsafe {
        if let Some(&(name, id, _)) = PAGE_LABELS.get(index) {
            let text = [name.as_ptr() as usize, name.len(), 1, 0];
            let ctor = LABEL_CTOR.load(Ordering::Relaxed);
            crate::utils::arm64::call_sret(
                ctor,
                sret,
                [
                    id.as_ptr() as usize,
                    id.len(),
                    (EQ_ID_HASH + index as u64) as usize,
                    &text as *const [usize; 4] as usize,
                    0,
                    0,
                    0,
                    0,
                ],
            )
        } else {
            let tramp = LABEL_TRAMP.load(Ordering::Acquire);
            crate::utils::arm64::call_sret(tramp, sret, [usize::from(page), 0, 0, 0, 0, 0, 0, 0])
        }
    }
}

// Run custom pages through the original's shared dev-page arm, then restore the
// active page so each Equicord tab keeps its own identity.
extern "C-unwind" fn eq_nav_detour(view: *mut u8, context: usize) {
    // SAFETY: the trampoline runs the original nav bridge with the same ABI, and
    // the settings locator found the active-page field it reads.
    unsafe {
        let original: extern "C-unwind" fn(*mut u8, usize) = transmute(NAV_TRAMP.load(Ordering::Relaxed));
        let active = view.add(PAGE_AT.load(Ordering::Relaxed));
        let page = *active;
        if !(FIRST_PAGE..END_PAGE).contains(&page) {
            return original(view, context);
        }
        struct RestorePage {
            active: *mut u8,
            page: u8,
        }
        impl Drop for RestorePage {
            fn drop(&mut self) {
                // SAFETY: `active` remains valid for the duration of `eq_nav_detour`.
                unsafe {
                    *self.active = self.page;
                }
            }
        }
        *active = 24;
        let _restore = RestorePage { active, page };
        original(view, context);
    }
}

// Phoenix folds Account's sub-pages 4..=7 into Account with `page & 0x1c == 4`,
// which also matches our pages 36..=39. Keep our range out of both lookups.
extern "C" fn eq_normalize_detour(page: u32) -> u32 {
    if (FIRST_PAGE..END_PAGE).contains(&(page as u8)) {
        return page & 0xff;
    }
    // SAFETY: the trampoline runs the original normalizer with the same ABI.
    let original: extern "C" fn(u32) -> u32 = unsafe { transmute(NORMALIZE_TRAMP.load(Ordering::Relaxed)) };
    original(page)
}

extern "C" fn eq_parent_detour(page: u32) -> u32 {
    if (FIRST_PAGE..END_PAGE).contains(&(page as u8)) {
        return 0xff;
    }
    // SAFETY: the trampoline runs the original parent lookup with the same ABI.
    let original: extern "C" fn(u32) -> u32 = unsafe { transmute(PARENT_TRAMP.load(Ordering::Relaxed)) };
    original(page)
}

// The page's Debug impl, which the gear menu formats into each row's element id.
// Newer Rust toolchains lower fieldless-enum Debug impls to a 4-arg space-delimited
// helper `(formatter, table_ptr, table_len, offset) -> bool`; passing `0` as the 4th
// arg works for both the 4-arg helper (writes the full space-free `id`) and the older
// 3-arg `Formatter::write_str(formatter, ptr, len)` (which ignores the 4th register).
extern "C" fn eq_page_name_detour(page: *const u8, formatter: usize) -> bool {
    // SAFETY: Phoenix passes a live page and Formatter, and the trampoline and
    // write_str use the host's ABI.
    unsafe {
        if let Some(&(_, id, _)) = PAGE_LABELS.get((*page).wrapping_sub(FIRST_PAGE) as usize) {
            let write_str: extern "C" fn(usize, *const u8, usize, usize) -> bool =
                transmute(WRITE_STR.load(Ordering::Relaxed));
            return write_str(formatter, id.as_ptr(), id.len(), 0);
        }
        let original: extern "C" fn(*const u8, usize) -> bool = transmute(PAGE_NAME_TRAMP.load(Ordering::Relaxed));
        original(page, formatter)
    }
}

#[cfg(not(target_arch = "aarch64"))]
extern "C-unwind" fn eq_section_render(
    sret: *mut u8,
    view: *mut u8,
    _a: usize,
    _b: usize,
    window: *mut core::ffi::c_void,
    cx: *const *mut core::ffi::c_void,
) -> *mut u8 {
    render_section(sret, view, window, cx);
    sret
}

#[cfg(target_arch = "aarch64")]
extern "C-unwind" fn eq_section_render(
    view: *mut u8,
    _a: usize,
    _b: usize,
    window: *mut core::ffi::c_void,
    cx: *const *mut core::ffi::c_void,
    sret: *mut u8,
) {
    render_section(sret, view, window, cx);
}

fn render_section(
    sret: *mut u8,
    view: *mut u8,
    window: *mut core::ffi::c_void,
    cx: *const *mut core::ffi::c_void,
) {
    let g = gpui::Gpui::new(IMAGE_BASE.load(Ordering::Relaxed));
    // SAFETY: the settings locator found the active-page field used by the detour.
    let page = unsafe { *view.add(PAGE_AT.load(Ordering::Relaxed)) };
    // SAFETY: the section's context argument starts with the app pointer.
    let app = unsafe { *cx };
    let content = gpui::render_with_app(app, || {
        gpui::remember_workspace(view, app);
        // SAFETY: `window` is the window Phoenix renders this section in, on the main thread.
        match unsafe { gpui::remember_settings_view(window) } {
            gpui::SettingsView::Other => OUTER_SCROLL_VALID.store(false, Ordering::Release),
            gpui::SettingsView::Same | gpui::SettingsView::Unread => {}
        }
        gpui::with_window(app, window, || match PAGE_LABELS.get(page.wrapping_sub(FIRST_PAGE) as usize) {
            Some(&(name, "DESKTOP_EQUICORD", _)) => render_when_ready(&g, name, tabs::equicord::render),
            Some(&(name, "DESKTOP_EQUICORD_PLUGINS", _)) => render_when_ready(&g, name, tabs::plugins::render),
            Some(&(name, "DESKTOP_EQUICORD_THEMES", _)) => render_when_ready(&g, name, tabs::themes::render),
            Some(&(name, "DESKTOP_EQUICORD_UPDATER", _)) => render_when_ready(&g, name, tabs::updater::render),
            Some(&(name, "DESKTOP_EQUICORD_CHANGELOG", _)) => render_when_ready(&g, name, tabs::changelog::render),
            Some(&(name, "DESKTOP_EQUICORD_CLOUD", _)) => render_when_ready(&g, name, tabs::cloud::render),
            Some(&(name, "DESKTOP_EQUICORD_BACKUP_RESTORE", _)) => {
                render_when_ready(&g, name, tabs::backup_restore::render)
            }
            Some(&(name, "DESKTOP_EQUICORD_STARTUP_TIMINGS", _)) => {
                render_when_ready(&g, name, tabs::startup_timings::render)
            }
            Some(&(name, ..)) => g.text_block(
                &gpui::SharedString::new(name),
                &gpui::SharedString::new("Not available yet."),
            ),
            _ => g.div(),
        })
    });
    g.into_any(content, sret);
}

fn render_when_ready(g: &gpui::Gpui, title: &'static str, render: fn(&gpui::Gpui) -> gpui::Div) -> gpui::Div {
    match gpui::readiness() {
        Ok(()) => render(g),
        Err(message) => g.text_block(&gpui::SharedString::new(title), &gpui::SharedString::new(message)),
    }
}

/// Locate Phoenix's native `user-settings-content` outer scroll container renderer (zero hex).
/// The outer content renderer references `"user-settings-content"` without `"user-settings-content-anchor"`
/// and receives `&gpui::ScrollHandle` after the child element: `x1`, `r8` on Win64, `rdx` on SysV.
pub fn locate_settings_content_scroll(image: &Image) -> Result<usize, String> {
    let mut with_content: Vec<usize> = image
        .find(b"user-settings-content")
        .into_iter()
        .filter(|&at| image.read(at, 22) != Some(b"user-settings-content-"))
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    with_content.sort_unstable();
    with_content.dedup();

    let mut with_anchor: Vec<usize> = image
        .find(b"user-settings-content-anchor")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    with_anchor.sort_unstable();
    with_anchor.dedup();

    let hits: Vec<usize> = with_content
        .into_iter()
        .filter(|f| !with_anchor.contains(f))
        .collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "user-settings-content scroll renderer not unique ({} matches)",
            hits.len()
        )),
    }
}

const CALLS_FIRST: &str = "the content scroll renderer calls before it keeps its third argument";
const OVERWRITES: &str = "the content scroll renderer overwrites its third argument";
const DROPS: &str = "the content scroll renderer drops its third argument";
const NEVER_PASSES: &str = "the content scroll renderer never passes its third argument on";
const ONLY_X86_64: &str = "the scroll handle argument is only checked on x86_64";

const WIN64_VOLATILE: [Register; 7] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
];
const SYSV_VOLATILE: [Register; 9] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::RSI,
    Register::RDI,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
];

fn passes_on(code: &[u8], start: usize, abi: arguments::Abi) -> Result<(), &'static str> {
    let (handle, volatile): (Register, &[Register]) = match abi {
        arguments::Abi::Win64 => (Register::R8, &WIN64_VOLATILE),
        arguments::Abi::SysV => (Register::RDX, &SYSV_VOLATILE),
        arguments::Abi::Arm64 => return Err(ONLY_X86_64),
    };
    let mut info = InstructionInfoFactory::new();
    let mut kept = None;
    let mut passed = false;
    for insn in Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE) {
        let call = insn.mnemonic() == Mnemonic::Call;
        let used = info.info(&insn).used_registers();
        let writes = |register: Register| {
            (call && volatile.contains(&register))
                || used.iter().any(|operand| {
                    operand.register().full_register() == register
                        && matches!(
                            operand.access(),
                            OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                        )
                })
        };
        let moves = |from: Register| {
            (insn.mnemonic() == Mnemonic::Mov
                && insn.op0_kind() == OpKind::Register
                && insn.op1_kind() == OpKind::Register
                && insn.op1_register() == from)
                .then(|| insn.op0_register())
        };
        match kept {
            None if call => return Err(CALLS_FIRST),
            None => match moves(handle) {
                Some(register) => kept = Some(register),
                None if writes(handle) => return Err(OVERWRITES),
                None => {}
            },
            Some(_) if call && passed => return Ok(()),
            Some(register) if moves(register) == Some(handle) => passed = true,
            Some(register) if writes(register) => return Err(DROPS),
            Some(_) => passed &= !writes(handle),
        }
    }
    Err(NEVER_PASSES)
}

#[cfg_attr(
    not(all(target_arch = "x86_64", any(windows, target_os = "linux"))),
    allow(dead_code)
)]
fn scroll_handle_forwarded(image: &Image, target: usize) -> Result<(), String> {
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("the content scroll renderer"))?;
    let (start, end) = image
        .function_bounds(target)
        .filter(|&(start, _)| start == target)
        .ok_or("the content scroll renderer is not a function start")?;
    let code = image
        .read(start, end - start)
        .ok_or("the content scroll renderer is outside the image")?;
    Ok(passes_on(code, start, abi)?)
}

#[cfg_attr(not(any(target_arch = "aarch64", windows, target_os = "linux")), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unread {
    Handle,
    State,
    StateCounts,
    StateBorrowed,
    Offset,
    OffsetCounts,
    OffsetBorrowed,
    OffsetValue,
}

#[cfg_attr(not(any(target_arch = "aarch64", windows, target_os = "linux")), allow(dead_code))]
impl Unread {
    fn describe(self) -> &'static str {
        match self {
            Unread::Handle => "its third argument is not a pointer",
            Unread::State => "the handle does not point at a state",
            Unread::StateCounts => "the state does not have the reference counts of a live Rc",
            Unread::StateBorrowed => "the state is borrowed",
            Unread::Offset => "the state has no offset pointer at +0x40",
            Unread::OffsetCounts => "the offset does not have the reference counts of a live Rc",
            Unread::OffsetBorrowed => "the offset is mutably borrowed",
            Unread::OffsetValue => "the offset is not a point a page can scroll to",
        }
    }

    fn keeps_last_offset(self) -> bool {
        match self {
            Unread::StateBorrowed | Unread::OffsetBorrowed => true,
            Unread::Handle
            | Unread::State
            | Unread::StateCounts
            | Unread::Offset
            | Unread::OffsetCounts
            | Unread::OffsetValue => false,
        }
    }
}

#[cfg_attr(not(any(target_arch = "aarch64", windows, target_os = "linux")), allow(dead_code))]
#[derive(Debug, PartialEq)]
struct ScrollRead {
    point: *mut [f32; 2],
    unborrowed: bool,
    y: f32,
    height: f32,
}

const MOST_RC_COUNT: usize = 100_000;
const FARTHEST_OFFSET: f32 = 10_000_000.0;

fn points_at_user_memory(pointer: usize) -> bool {
    (0x10000..1 << 47).contains(&pointer) && pointer & 7 == 0
}

unsafe fn counts_of_a_live_rc(rc: *const usize) -> bool {
    // SAFETY: the caller passes a pointer to an Rc allocation, which starts with its two counts.
    let [strong, weak] = unsafe { rc.cast::<[usize; 2]>().read() };
    (1..=MOST_RC_COUNT).contains(&strong) && (1..=MOST_RC_COUNT).contains(&weak)
}

#[cfg_attr(not(any(target_arch = "aarch64", windows, target_os = "linux")), allow(dead_code))]
unsafe fn read_scroll_handle(handle: *const *const usize) -> Result<ScrollRead, Unread> {
    if !points_at_user_memory(handle as usize) {
        return Err(Unread::Handle);
    }
    // SAFETY: the caller passes the third argument of Phoenix's `user-settings-content` renderer while
    // that call runs on the GPUI main thread. `ScrollHandle` wraps `Rc<RefCell<ScrollHandleState>>`:
    // strong at +0x00, weak at +0x08, borrow at +0x10, offset `Rc<RefCell<Point<Pixels>>>` at +0x40
    // (borrow at +0x10, x at +0x18, y at +0x1c) and the bounds height at +0x5c. Each pointer is checked
    // to lie in user memory before it is read, which does not prove that it is mapped. Nothing is kept
    // past this call, so no count changes.
    unsafe {
        let state = *handle;
        if !points_at_user_memory(state as usize) {
            return Err(Unread::State);
        }
        if !counts_of_a_live_rc(state) {
            return Err(Unread::StateCounts);
        }
        if state.add(2).cast::<isize>().read() != 0 {
            return Err(Unread::StateBorrowed);
        }
        let offset = *state.add(8) as *mut usize;
        if !points_at_user_memory(offset as usize) {
            return Err(Unread::Offset);
        }
        if !counts_of_a_live_rc(offset) {
            return Err(Unread::OffsetCounts);
        }
        let borrow = offset.add(2).cast::<isize>().read();
        if borrow < 0 {
            return Err(Unread::OffsetBorrowed);
        }
        let point = offset.add(3).cast::<[f32; 2]>();
        let [x, y] = point.read();
        let reachable = |axis: f32| axis.is_finite() && axis.abs() <= FARTHEST_OFFSET;
        if !(reachable(x) && reachable(y)) {
            return Err(Unread::OffsetValue);
        }
        Ok(ScrollRead {
            point,
            unborrowed: borrow == 0,
            y,
            height: state.cast::<u8>().add(0x5c).cast::<f32>().read(),
        })
    }
}

#[cfg_attr(not(any(target_arch = "aarch64", windows, target_os = "linux")), allow(dead_code))]
fn asks_for_a_redraw(mounted: Option<RangeInclusive<f32>>, scroll_y: f32, asked: bool) -> bool {
    !asked && mounted.is_some_and(|offsets| !offsets.contains(&scroll_y))
}

#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
extern "C" fn eq_capture_settings_scroll(handle: *const *const usize) {
    let mounted = ROWS_MOUNTED.swap(false, Ordering::Relaxed).then(|| {
        f32::from_bits(ROWS_COVER_FROM.load(Ordering::Relaxed))
            ..=f32::from_bits(ROWS_COVER_UNTIL.load(Ordering::Relaxed))
    });
    let asked = REDRAW_ASKED.swap(false, Ordering::Relaxed);
    // SAFETY: the hook sits on the renderer whose third argument the entry passes here, on the GPUI
    // main thread and before the renderer runs.
    let read = match unsafe { read_scroll_handle(handle) } {
        Ok(read) => read,
        Err(unread) => {
            if !unread.keeps_last_offset() {
                OUTER_SCROLL_VALID.store(false, Ordering::Release);
            }
            let bit = 1 << unread as u32;
            if SETTINGS_SCROLL_UNREAD.fetch_or(bit, Ordering::Relaxed) & bit == 0 {
                crate::log(&format!(
                    "settings: outer scroll offset not read, {}",
                    unread.describe()
                ));
            }
            return;
        }
    };
    let y = if read.unborrowed && OUTER_SCROLL_RESET.swap(false, Ordering::AcqRel) {
        // SAFETY: `read_scroll_handle` found the offset's RefCell unborrowed, and nothing else runs on
        // the GPUI main thread between that read and this write.
        unsafe { read.point.write([0.0, 0.0]) };
        0.0
    } else {
        read.y
    };
    let viewport_h = if read.height.is_finite() && (240.0..=4000.0).contains(&read.height) {
        read.height
    } else {
        860.0
    };
    let scroll_y = (-y).max(0.0);
    OUTER_SCROLL_Y.store(scroll_y.to_bits(), Ordering::Relaxed);
    OUTER_VIEWPORT_H.store(viewport_h.to_bits(), Ordering::Relaxed);
    OUTER_SCROLL_VALID.store(true, Ordering::Release);
    if asks_for_a_redraw(mounted, scroll_y, asked) {
        match gpui::redraw_settings_view() {
            Ok(()) => REDRAW_ASKED.store(true, Ordering::Relaxed),
            Err(refused) => {
                if !REDRAW_REFUSED.swap(true, Ordering::Relaxed) {
                    crate::log(&format!(
                        "settings: plugin rows not drawn again after a scroll jump, {}",
                        refused.describe()
                    ));
                }
            }
        }
    }
    if !SETTINGS_SCROLL_LOGGED.swap(true, Ordering::Relaxed) {
        crate::log(&format!(
            "settings: captured live outer ScrollHandle (viewport={viewport_h:.0}px)"
        ));
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_settings_scroll_entry();
}

#[cfg(target_arch = "aarch64")]
global_asm!(
    ".globl _eq_settings_scroll_entry",
    ".p2align 2",
    "_eq_settings_scroll_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    mov x0, x1",
    "    bl {capture}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    br x16",
    capture = sym eq_capture_settings_scroll,
    tramp = sym SETTINGS_SCROLL_TRAMP,
);

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
extern "C" {
    fn eq_settings_scroll_entry();
}

#[cfg(all(target_arch = "x86_64", windows))]
global_asm!(
    ".globl eq_settings_scroll_entry",
    ".p2align 4",
    "eq_settings_scroll_entry:",
    "    push rcx",
    "    push rdx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x68",
    "    movdqu [rsp + 0x20], xmm0",
    "    movdqu [rsp + 0x30], xmm1",
    "    movdqu [rsp + 0x40], xmm2",
    "    movdqu [rsp + 0x50], xmm3",
    "    mov rcx, r8",
    "    call {capture}",
    "    movdqu xmm0, [rsp + 0x20]",
    "    movdqu xmm1, [rsp + 0x30]",
    "    movdqu xmm2, [rsp + 0x40]",
    "    movdqu xmm3, [rsp + 0x50]",
    "    add rsp, 0x68",
    "    pop r9",
    "    pop r8",
    "    pop rdx",
    "    pop rcx",
    "    jmp qword ptr [rip + {tramp}]",
    capture = sym eq_capture_settings_scroll,
    tramp = sym SETTINGS_SCROLL_TRAMP,
);

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
global_asm!(
    ".globl eq_settings_scroll_entry",
    ".p2align 4",
    "eq_settings_scroll_entry:",
    "    push rdi",
    "    push rsi",
    "    push rdx",
    "    push rcx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x88",
    "    movdqu [rsp], xmm0",
    "    movdqu [rsp + 0x10], xmm1",
    "    movdqu [rsp + 0x20], xmm2",
    "    movdqu [rsp + 0x30], xmm3",
    "    movdqu [rsp + 0x40], xmm4",
    "    movdqu [rsp + 0x50], xmm5",
    "    movdqu [rsp + 0x60], xmm6",
    "    movdqu [rsp + 0x70], xmm7",
    "    mov rdi, rdx",
    "    call {capture}",
    "    movdqu xmm0, [rsp]",
    "    movdqu xmm1, [rsp + 0x10]",
    "    movdqu xmm2, [rsp + 0x20]",
    "    movdqu xmm3, [rsp + 0x30]",
    "    movdqu xmm4, [rsp + 0x40]",
    "    movdqu xmm5, [rsp + 0x50]",
    "    movdqu xmm6, [rsp + 0x60]",
    "    movdqu xmm7, [rsp + 0x70]",
    "    add rsp, 0x88",
    "    pop r9",
    "    pop r8",
    "    pop rcx",
    "    pop rdx",
    "    pop rsi",
    "    pop rdi",
    "    jmp qword ptr [rip + {tramp}]",
    capture = sym eq_capture_settings_scroll,
    tramp = sym SETTINGS_SCROLL_TRAMP,
);

/// Returns `(scroll_y, viewport_height)` from Phoenix's native outer `user-settings-content`
/// `ScrollHandle` captured during the current Settings render pass.
pub fn outer_scroll() -> Option<(f32, f32)> {
    if !OUTER_SCROLL_VALID.load(Ordering::Acquire) {
        return None;
    }
    let y = f32::from_bits(OUTER_SCROLL_Y.load(Ordering::Relaxed));
    let h = f32::from_bits(OUTER_VIEWPORT_H.load(Ordering::Relaxed));
    Some((y, h))
}

pub fn rows_cover(offsets: RangeInclusive<f32>) {
    ROWS_COVER_FROM.store(offsets.start().to_bits(), Ordering::Relaxed);
    ROWS_COVER_UNTIL.store(offsets.end().to_bits(), Ordering::Relaxed);
    ROWS_MOUNTED.store(true, Ordering::Relaxed);
}

/// Schedules a reset of Phoenix's outer Settings scroll pane back to the top (`y = 0.0`)
/// on the next `user-settings-content` render pass.
pub fn reset_outer_scroll() {
    OUTER_SCROLL_Y.store(0.0f32.to_bits(), Ordering::Relaxed);
    OUTER_SCROLL_RESET.store(true, Ordering::Release);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    IconRead,
    TableStart,
    TableEnd,
    Bound,
    LastSectionTest,
}

impl Site {
    fn name(self) -> &'static str {
        match self {
            Site::IconRead => "icon read",
            Site::TableStart => "table start",
            Site::TableEnd => "table end",
            Site::Bound => "loop bound",
            Site::LastSectionTest => "last section test",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Write {
    site: Site,
    at: usize,
    original: Vec<u8>,
    value: Vec<u8>,
}

impl fmt::Display for Write {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {:#x}", self.site.name(), self.at)
    }
}

fn lea_write(site: Site, lea: usize, from: usize, to: usize) -> Result<Write, String> {
    let rip = (lea + 7) as i64;
    let disp = |target: usize| {
        i32::try_from(target as i64 - rip)
            .map(|disp| disp.to_le_bytes().to_vec())
            .map_err(|_| format!("{} at {lea:#x} cannot reach {target:#x}", site.name()))
    };
    Ok(Write {
        site,
        at: lea + 3,
        original: disp(from)?,
        value: disp(to)?,
    })
}

fn section_plan(s: &gpui::Sidebar, reloc: usize, icon_table: usize) -> Result<Vec<Write>, String> {
    let relocated_end = reloc + s.entry + (s.table_end - s.table);
    let mut plan = s
        .icon_sites
        .iter()
        .map(|&lea| lea_write(Site::IconRead, lea, s.icon_table, icon_table))
        .collect::<Result<Vec<_>, _>>()?;
    for read in &s.table_reads {
        plan.push(lea_write(Site::TableStart, read.start, s.table, reloc)?);
        for &lea in &read.ends {
            plan.push(lea_write(Site::TableEnd, lea, s.table_end, relocated_end)?);
        }
    }
    plan.extend(s.bounds.iter().map(|bound| Write {
        site: Site::Bound,
        at: bound.at,
        original: bound.limit.to_le_bytes().to_vec(),
        value: (bound.limit + s.entry as u32).to_le_bytes().to_vec(),
    }));
    plan.extend(s.last_section_tests.iter().map(|&at| Write {
        site: Site::LastSectionTest,
        at,
        original: vec![s.last_section],
        value: vec![s.last_section + 1],
    }));
    Ok(plan)
}

trait Code {
    fn read(&self, at: usize, len: usize) -> Option<&[u8]>;
    unsafe fn write(&mut self, at: usize, bytes: &[u8]) -> bool;
}

struct Host<'a>(&'a Image);

impl Code for Host<'_> {
    fn read(&self, at: usize, len: usize) -> Option<&[u8]> {
        self.0.read(at, len)
    }

    unsafe fn write(&mut self, at: usize, bytes: &[u8]) -> bool {
        sys::write_code(at, bytes)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Rollback {
    Done,
    Stopped { at: usize },
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    NotLocated { write: usize, found: Option<Vec<u8>> },
    Failed { write: usize, rollback: Rollback },
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

impl Refusal {
    fn describe(&self, plan: &[Write]) -> String {
        let named = |index: usize| format!("write {} of {} ({})", index + 1, plan.len(), plan[index]);
        match self {
            Refusal::NotLocated { write, found: Some(found) } => format!(
                "section table {} refused, the bytes there are {}, not the {} the locator decoded, so nothing was written",
                named(*write),
                hex(found),
                hex(&plan[*write].original)
            ),
            Refusal::NotLocated { write, found: None } => format!(
                "section table {} refused, it is outside the image, so nothing was written",
                named(*write)
            ),
            Refusal::Failed {
                write,
                rollback: Rollback::Done,
            } => format!(
                "section table {} failed, the writes before it were rolled back",
                named(*write)
            ),
            Refusal::Failed {
                write,
                rollback: Rollback::Stopped { at },
            } => format!(
                "section table {} failed and rollback stopped at {}, so these writes stay: {}",
                named(*write),
                named(*at),
                plan[..=*at].iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

unsafe fn apply(code: &mut impl Code, plan: &[Write]) -> Result<(), Refusal> {
    for (write, planned) in plan.iter().enumerate() {
        let found = code.read(planned.at, planned.original.len());
        if found != Some(&planned.original[..]) {
            return Err(Refusal::NotLocated {
                write,
                found: found.map(<[u8]>::to_vec),
            });
        }
    }
    for (write, planned) in plan.iter().enumerate() {
        if code.write(planned.at, &planned.value) {
            continue;
        }
        for (at, earlier) in plan[..write].iter().enumerate().rev() {
            if !code.write(earlier.at, &earlier.original) {
                return Err(Refusal::Failed {
                    write,
                    rollback: Rollback::Stopped { at },
                });
            }
        }
        return Err(Refusal::Failed {
            write,
            rollback: Rollback::Done,
        });
    }
    Ok(())
}

fn addresses(found: &[usize]) -> String {
    match found {
        [] => "none".to_owned(),
        _ => found.iter().map(|at| format!("{at:#x}")).collect::<Vec<_>>().join(", "),
    }
}

fn arm64_adrp_add_writes(
    image: &Image,
    site: Site,
    at: usize,
    next: usize,
) -> Result<[Write; 2], String> {
    let adrp_bytes = image.read(at, 4).ok_or("adrp site outside image")?;
    let adrp_word = u32::from_le_bytes(adrp_bytes.try_into().unwrap());
    let Ins::Adrp { rd, .. } = arm64::decode(adrp_word, at) else {
        return Err(format!("expected adrp at {at:#x}"));
    };
    let (add_site, add_word, add_rd) = (1..=4)
        .find_map(|i| {
            let pc = at + i * 4;
            let bytes = image.read(pc, 4)?;
            let word = u32::from_le_bytes(bytes.try_into().ok()?);
            match arm64::decode(word, pc) {
                Ins::Add {
                    rd: add_rd,
                    rn,
                    flags: false,
                    ..
                } if rn == rd => Some((pc, word, add_rd)),
                _ => None,
            }
        })
        .ok_or_else(|| format!("matching add after adrp at {at:#x} missing"))?;
    let new_adrp = arm64::encode_adrp(at, rd, next & !0xfff)
        .ok_or_else(|| format!("relocated table {next:#x} out of adrp range of {at:#x}"))?;
    let new_add = arm64::encode_add_imm(add_rd, rd, (next & 0xfff) as u16)
        .ok_or_else(|| format!("invalid add immediate for {next:#x}"))?;
    Ok([
        Write {
            site,
            at,
            original: adrp_word.to_le_bytes().to_vec(),
            value: new_adrp.to_le_bytes().to_vec(),
        },
        Write {
            site,
            at: add_site,
            original: add_word.to_le_bytes().to_vec(),
            value: new_add.to_le_bytes().to_vec(),
        },
    ])
}

fn arm64_section_plan(
    image: &Image,
    s: &gpui::Sidebar,
    reloc: usize,
    icon_table: usize,
) -> Result<Vec<Write>, String> {
    let mut plan = Vec::new();
    for &at in &s.icon_sites {
        plan.extend(arm64_adrp_add_writes(image, Site::IconRead, at, icon_table)?);
    }
    for &at in &s.icon_offset_sites {
        plan.extend(arm64_adrp_add_writes(image, Site::IconRead, at, icon_table + 2)?);
    }
    for read in &s.table_reads {
        plan.extend(arm64_adrp_add_writes(image, Site::TableStart, read.start, reloc)?);
    }
    for &bound in &s.bounds {
        let at = bound.at;
        let bytes = image.read(at, 4).ok_or("bound outside image")?;
        let word = u32::from_le_bytes(bytes.try_into().unwrap());
        let wide = word >> 31 == 1;
        let next_word = match arm64::decode(word, at) {
            Ins::Add {
                rd: 31,
                rn,
                imm,
                flags: true,
            } if imm < 0 => u16::try_from((-imm) as usize + s.entry)
                .ok()
                .and_then(|next| arm64::encode_cmp_imm(rn, next, wide)),
            Ins::Add {
                rd,
                rn,
                imm,
                flags: false,
            } if imm >= 0 => u16::try_from(imm as usize + s.entry)
                .ok()
                .and_then(|next| arm64::encode_add_imm(rd, rn, next)),
            Ins::Mov { rd, imm } => u16::try_from(imm as usize + s.entry)
                .ok()
                .and_then(|next| arm64::encode_movz(rd, next, wide)),
            _ => None,
        }
        .ok_or_else(|| format!("unsupported arm64 bound instruction at {at:#x}"))?;
        plan.push(Write {
            site: Site::Bound,
            at,
            original: word.to_le_bytes().to_vec(),
            value: next_word.to_le_bytes().to_vec(),
        });
    }
    for &at in &s.last_section_tests {
        let bytes = image.read(at, 4).ok_or("last section test outside image")?;
        let word = u32::from_le_bytes(bytes.try_into().unwrap());
        let wide = word >> 31 == 1;
        let Ins::Add {
            rd: 31,
            rn,
            imm,
            flags: true,
        } = arm64::decode(word, at)
        else {
            return Err(format!("expected cmp at {at:#x}"));
        };
        let next_word = arm64::encode_cmp_imm(rn, ((-imm) as usize + 1) as u16, wide)
            .ok_or_else(|| format!("last section cmp out of range at {at:#x}"))?;
        plan.push(Write {
            site: Site::LastSectionTest,
            at,
            original: word.to_le_bytes().to_vec(),
            value: next_word.to_le_bytes().to_vec(),
        });
    }
    Ok(plan)
}

fn install_section(image: &Image, s: &gpui::Sidebar) -> Result<String, String> {
    let native = s.table_end - s.table;
    let section_size = s.entry + native;
    let reloc = sys::alloc_data_near(s.render, section_size + usize::from(END_PAGE) * 2);
    if reloc == 0 {
        return Err("section table alloc failed".to_owned());
    }

    let icon_table = reloc + section_size;
    let plan = if image.arm64 {
        arm64_section_plan(image, s, reloc, icon_table)?
    } else {
        section_plan(s, reloc, icon_table)?
    };
    let entry = [
        0,
        EQ_ID.as_ptr() as usize,
        EQ_ID.len(),
        EQ_NAME.as_ptr() as usize,
        EQ_NAME.len(),
        EQ_SECTION_HASH as usize,
        EQ_SECTION_PAGEIDS.as_ptr() as usize,
        EQ_SECTION_PAGEIDS.len(),
    ];
    // SAFETY: the allocation fits both tables. The native sections contain
    // absolute pointers already relocated by the host loader.
    unsafe {
        std::ptr::copy_nonoverlapping(entry.as_ptr(), reloc as *mut usize, entry.len());
        std::ptr::copy_nonoverlapping(s.table as *const u8, (reloc + s.entry) as *mut u8, native);
        let icons = icon_table as *mut u16;
        std::ptr::copy_nonoverlapping(s.icon_table as *const u16, icons, usize::from(FIRST_PAGE));
        std::ptr::copy_nonoverlapping(s.icons.as_ptr(), icons.add(usize::from(FIRST_PAGE)), s.icons.len());
    }

    // SAFETY: every write is a lea/adrp+add or cmp immediate the locator decoded in Phoenix's code,
    // apply writes none of them until each one holds the bytes the locator decoded there, and Phoenix has
    // no thread yet.
    unsafe { apply(&mut Host(image), &plan) }.map_err(|refusal| refusal.describe(&plan))?;
    let reads: Vec<usize> = s
        .icon_sites
        .iter()
        .copied()
        .chain(s.icon_offset_sites.iter().copied())
        .chain(
            s.table_reads
                .iter()
                .flat_map(|read| std::iter::once(read.start).chain(read.ends.iter().copied())),
        )
        .collect();
    let native = match &s.native_starts[..] {
        [] => "no read left native".to_owned(),
        found => format!("reads at {} left native (use unknown)", addresses(found)),
    };
    Ok(format!(
        "settings: Equicord section installed, reads at {} redirected, bounds at {} moved, last section tests at {} moved, {native}",
        addresses(&reads),
        addresses(&s.bounds.iter().map(|bound| bound.at).collect::<Vec<_>>()),
        addresses(&s.last_section_tests)
    ))
}

#[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
fn hook_content_scroll(image: &Image) {
    let scroll = locate_settings_content_scroll(image);
    #[cfg(target_arch = "x86_64")]
    let scroll = scroll.and_then(|target| scroll_handle_forwarded(image, target).map(|()| target));
    match scroll {
        Ok(target) => {
            // SAFETY: `target` starts with register saves that relocate and takes `&gpui::ScrollHandle`
            // as its third argument. The entry keeps every argument register and the stack.
            match unsafe {
                Hook::install(
                    target,
                    eq_settings_scroll_entry as *const () as usize,
                    &SETTINGS_SCROLL_TRAMP,
                )
            } {
                Ok(hook) => {
                    std::mem::forget(hook);
                    crate::log(&format!(
                        "settings: outer content scroll handle hooked at {:#x}",
                        target - image.base
                    ));
                }
                Err(err) => crate::log(&format!("settings: outer scroll hook failed: {err}")),
            }
        }
        Err(err) => crate::log(&format!("settings: outer scroll locator: {err}")),
    }
}

pub struct Installed {
    pub developer_mode: usize,
    pub status: String,
}

pub fn install(image: &Image) -> Result<Installed, String> {
    IMAGE_BASE.store(image.base, Ordering::Relaxed);
    let developer_mode = gpui::anchor(image, b"set-devmode")?;
    let sidebar = gpui::sidebar(image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon))?;
    if sidebar.last_native_page >= FIRST_PAGE {
        return Err(format!(
            "Phoenix has a settings page {}, and Equicord's pages start at {FIRST_PAGE}",
            sidebar.last_native_page
        ));
    }
    if image.read(sidebar.icon_table, usize::from(FIRST_PAGE) * 2).is_none() {
        return Err("sidebar icon table outside image".to_owned());
    }
    gpui::install(image, developer_mode)?;
    if let Err(err) = gpui::prepare_modals(image, sidebar.render) {
        crate::log(&format!("settings: plugin modals unavailable: {err}"));
    }
    arguments::forwards(image, sidebar.render, SECTION_ARGUMENTS)
        .map_err(|refusal| refusal.describe("section render"))?;
    PAGE_AT.store(sidebar.page_at, Ordering::Relaxed);
    LABEL_CTOR.store(sidebar.label_ctor, Ordering::Relaxed);
    WRITE_STR.store(sidebar.write_str, Ordering::Relaxed);

    #[cfg(not(target_arch = "aarch64"))]
    let label_detour = eq_label_detour as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let label_detour = eq_label_entry as *const () as usize;
    let hooks: [(&str, usize, usize, &AtomicUsize); 6] = [
        (
            "section render",
            sidebar.render,
            eq_section_detour as *const () as usize,
            &SECTION_TRAMP,
        ),
        ("label", sidebar.label, label_detour, &LABEL_TRAMP),
        (
            "nav bridge",
            sidebar.nav,
            eq_nav_detour as *const () as usize,
            &NAV_TRAMP,
        ),
        (
            "page normalizer",
            sidebar.normalize,
            eq_normalize_detour as *const () as usize,
            &NORMALIZE_TRAMP,
        ),
        (
            "parent page",
            sidebar.parent,
            eq_parent_detour as *const () as usize,
            &PARENT_TRAMP,
        ),
        (
            "page name",
            sidebar.page_name,
            eq_page_name_detour as *const () as usize,
            &PAGE_NAME_TRAMP,
        ),
    ];
    // SAFETY: each located target starts a relocatable function with the detour's ABI, and this runs before
    // Phoenix has a thread.
    unsafe { Hook::install_all(&hooks.map(|(_, target, detour, slot)| (target, detour, slot))) }
        .map_err(|(position, err)| format!("{} {err}", hooks[position].0))?;

    let status = install_section(image, &sidebar)
        .map_err(|err| format!("{err}. The {} page hooks stay installed", hooks.len()))?;

    #[cfg(any(target_arch = "aarch64", windows, target_os = "linux"))]
    hook_content_scroll(image);
    #[cfg(not(any(target_arch = "aarch64", windows, target_os = "linux")))]
    crate::log("settings: outer content scroll handle not hooked, its entry is not ported to this platform");

    Ok(Installed { developer_mode, status })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_settings_content_scroll_hook() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_settings_content_scroll(&image).expect("settings content scroll renderer");
        assert!(target > image.base);
    }

    #[test]
    fn the_content_scroll_renderer_is_unique_and_passes_its_scroll_handle_on() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let target = locate_settings_content_scroll(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert_eq!(scroll_handle_forwarded(&image, target), Ok(()), "{variable}");
            Pins::open(&image, "settings.content_scroll").address("renderer", target);
        }
    }

    fn pair(low: f32, high: f32) -> usize {
        (high.to_bits() as usize) << 32 | low.to_bits() as usize
    }

    fn state_of(offset: &mut [usize; 4]) -> [usize; 12] {
        let mut state = [0; 12];
        state[0] = 1;
        state[1] = 1;
        state[8] = offset.as_mut_ptr() as usize;
        state[10] = pair(10.0, 20.0);
        state[11] = pair(600.0, 800.0);
        state
    }

    fn read(state: &[usize; 12]) -> Result<ScrollRead, Unread> {
        let handle = state.as_ptr();
        // SAFETY: the fixture is a live array laid out like the state of a scroll handle.
        unsafe { read_scroll_handle(&handle) }
    }

    #[test]
    fn a_scroll_handle_reads_as_its_vertical_offset_and_viewport_height() {
        let mut offset = [2, 1, 0, pair(-3.0, -2160.0)];
        let point = offset[3..].as_mut_ptr().cast::<[f32; 2]>();
        let read_unborrowed = read(&state_of(&mut offset));
        assert_eq!(
            read_unborrowed,
            Ok(ScrollRead {
                point,
                unborrowed: true,
                y: -2160.0,
                height: 800.0
            })
        );
        offset[2] = 1;
        let read_shared = read(&state_of(&mut offset));
        assert_eq!(
            read_shared,
            Ok(ScrollRead {
                point,
                unborrowed: false,
                y: -2160.0,
                height: 800.0
            })
        );
    }

    #[test]
    fn an_argument_that_is_not_a_pointer_is_not_read() {
        for argument in [0usize, 8, 0x10001, 0xffff_8000_0000_1000] {
            // SAFETY: none of these addresses passes the pointer check, so none is read.
            let read = unsafe { read_scroll_handle(argument as *const *const usize) };
            assert_eq!(read, Err(Unread::Handle), "{argument:#x}");
        }
    }

    #[test]
    fn a_handle_that_holds_no_pointer_is_not_read() {
        for held in [0usize, 0x2000_0004, 0xffff_8000_0000_1000] {
            let handle = held as *const usize;
            // SAFETY: the handle is a live local, and what it holds fails the pointer check.
            let read = unsafe { read_scroll_handle(&handle) };
            assert_eq!(read, Err(Unread::State), "{held:#x}");
        }
    }

    #[test]
    fn a_state_without_the_counts_of_a_live_rc_is_not_read() {
        let mut offset = [2, 1, 0, pair(-3.0, -2160.0)];
        for (strong, weak) in [(0, 1), (1, 0), (100_001, 1), (1, 100_001)] {
            let mut state = state_of(&mut offset);
            state[0] = strong;
            state[1] = weak;
            assert_eq!(read(&state), Err(Unread::StateCounts), "{strong} {weak}");
        }
    }

    #[test]
    fn a_borrowed_state_is_not_read() {
        let mut offset = [2, 1, 0, pair(-3.0, -2160.0)];
        for borrow in [1, usize::MAX] {
            let mut state = state_of(&mut offset);
            state[2] = borrow;
            assert_eq!(read(&state), Err(Unread::StateBorrowed), "{borrow:#x}");
        }
    }

    #[test]
    fn a_state_without_an_offset_pointer_is_not_read() {
        let mut offset = [2, 1, 0, pair(-3.0, -2160.0)];
        for held in [0usize, 0x2000_0004, 0xffff_8000_0000_1000] {
            let mut state = state_of(&mut offset);
            state[8] = held;
            assert_eq!(read(&state), Err(Unread::Offset), "{held:#x}");
        }
    }

    #[test]
    fn an_offset_without_the_counts_of_a_live_rc_is_not_read() {
        for (strong, weak) in [(0, 1), (2, 0), (100_001, 1), (2, 100_001)] {
            let mut offset = [strong, weak, 0, pair(-3.0, -2160.0)];
            assert_eq!(
                read(&state_of(&mut offset)),
                Err(Unread::OffsetCounts),
                "{strong} {weak}"
            );
        }
    }

    #[test]
    fn a_mutably_borrowed_offset_is_not_read() {
        let mut offset = [2, 1, usize::MAX, pair(-3.0, -2160.0)];
        assert_eq!(read(&state_of(&mut offset)), Err(Unread::OffsetBorrowed));
    }

    #[test]
    fn an_offset_no_page_scrolls_to_is_not_read() {
        for (x, y) in [
            (-3.0, f32::NAN),
            (f32::INFINITY, -2160.0),
            (-3.0, -10_000_001.0),
            (10_000_001.0, -2160.0),
        ] {
            let mut offset = [2, 1, 0, pair(x, y)];
            assert_eq!(read(&state_of(&mut offset)), Err(Unread::OffsetValue), "{x} {y}");
        }
    }

    #[test]
    fn an_offset_the_mounted_rows_do_not_cover_asks_for_one_redraw() {
        assert!(asks_for_a_redraw(Some(1736.0..=3744.0), 9000.0, false));
        assert!(asks_for_a_redraw(Some(1736.0..=3744.0), 0.0, false));
        assert!(!asks_for_a_redraw(Some(1736.0..=3744.0), 2600.0, false));
        assert!(!asks_for_a_redraw(None, 9000.0, false));
    }

    #[test]
    fn a_render_that_was_asked_for_does_not_ask_again() {
        assert!(!asks_for_a_redraw(Some(1736.0..=3744.0), 9000.0, true));
    }

    #[test]
    fn only_a_borrow_keeps_the_last_offset() {
        let kept = [Unread::StateBorrowed, Unread::OffsetBorrowed];
        let forgotten = [
            Unread::Handle,
            Unread::State,
            Unread::StateCounts,
            Unread::Offset,
            Unread::OffsetCounts,
            Unread::OffsetValue,
        ];
        assert!(kept.into_iter().all(Unread::keeps_last_offset));
        assert!(!forgotten.into_iter().any(Unread::keeps_last_offset));
    }

    #[test]
    fn a_renderer_that_keeps_its_third_argument_and_passes_it_on_is_accepted() {
        let win64 = [
            0x4c, 0x89, 0xc7, 0xe8, 0, 0, 0, 0, 0x49, 0x89, 0xf8, 0x45, 0x31, 0xc9, 0xe8, 0, 0, 0, 0,
        ];
        assert_eq!(passes_on(&win64, 0x1000, arguments::Abi::Win64), Ok(()));
        let sysv = [
            0x49, 0x89, 0xd4, 0x6a, 0x6c, 0x5a, 0xe8, 0, 0, 0, 0, 0x4c, 0x89, 0xe2, 0x31, 0xc9, 0xff, 0x15, 0, 0, 0, 0,
        ];
        assert_eq!(passes_on(&sysv, 0x1000, arguments::Abi::SysV), Ok(()));
    }

    #[test]
    fn a_renderer_that_calls_before_keeping_its_third_argument_is_refused() {
        let code = [0xe8, 0, 0, 0, 0, 0x4c, 0x89, 0xc7];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Win64), Err(CALLS_FIRST));
    }

    #[test]
    fn a_renderer_that_overwrites_its_third_argument_first_is_refused() {
        let code = [0x4d, 0x31, 0xc0, 0x4c, 0x89, 0xc7];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Win64), Err(OVERWRITES));
    }

    #[test]
    fn a_renderer_that_drops_the_kept_argument_is_refused() {
        let code = [0x4c, 0x89, 0xc7, 0x48, 0x89, 0xcf, 0x49, 0x89, 0xf8, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Win64), Err(DROPS));
    }

    #[test]
    fn a_win64_renderer_that_keeps_its_third_argument_where_a_call_returns_is_refused() {
        let code = [0x4c, 0x89, 0xc0, 0xe8, 0, 0, 0, 0, 0x49, 0x89, 0xc0, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Win64), Err(DROPS));
    }

    #[test]
    fn a_sysv_renderer_that_keeps_its_third_argument_in_a_register_calls_overwrite_is_refused() {
        let in_rax = [0x48, 0x89, 0xd0, 0xe8, 0, 0, 0, 0, 0x48, 0x89, 0xc2, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&in_rax, 0x1000, arguments::Abi::SysV), Err(DROPS));
        let in_rdi = [0x48, 0x89, 0xd7, 0xe8, 0, 0, 0, 0, 0x48, 0x89, 0xfa, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&in_rdi, 0x1000, arguments::Abi::SysV), Err(DROPS));
    }

    #[test]
    fn a_renderer_whose_third_argument_is_overwritten_by_an_implicit_write_is_refused() {
        let code = [0x48, 0x99, 0x49, 0x89, 0xd4, 0x4c, 0x89, 0xe2, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::SysV), Err(OVERWRITES));
    }

    #[test]
    fn arm64_code_is_not_checked() {
        let code = [0x4c, 0x89, 0xc7, 0xe8, 0, 0, 0, 0, 0x49, 0x89, 0xf8, 0xe8, 0, 0, 0, 0];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Arm64), Err(ONLY_X86_64));
    }

    #[test]
    fn a_renderer_that_passes_something_else_as_third_argument_is_refused() {
        let code = [
            0x4c, 0x89, 0xc7, 0x49, 0x89, 0xf8, 0x4d, 0x31, 0xc0, 0xe8, 0, 0, 0, 0, 0xc3,
        ];
        assert_eq!(passes_on(&code, 0x1000, arguments::Abi::Win64), Err(NEVER_PASSES));
    }

    #[test]
    fn page_icons_are_native() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon));
            assert!(sidebar.is_ok(), "{variable}: {:?}", sidebar.err());
        }
    }

    fn target(write: &Write, bytes: &[u8]) -> usize {
        let disp = i32::from_le_bytes(bytes.try_into().unwrap());
        (write.at as i64 + 4 + i64::from(disp)) as usize
    }

    #[test]
    fn the_write_plan_moves_reads_then_bounds_then_tests_from_the_bytes_in_the_image() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon)).unwrap();
            assert_eq!(sidebar.entry, 0x40, "{variable}");
            assert_eq!(sidebar.table_end, sidebar.table + 0x180, "{variable}");
            assert_eq!(sidebar.native_starts, Vec::<usize>::new(), "{variable}");
            let reloc = sidebar.table + 0x10_0000;
            let icon_table = reloc + 0x800;
            let plan = section_plan(&sidebar, reloc, icon_table).unwrap();
            let rank = |site: Site| match site {
                Site::IconRead | Site::TableStart | Site::TableEnd => 0,
                Site::Bound => 1,
                Site::LastSectionTest => 2,
            };
            assert!(
                plan.windows(2).all(|pair| rank(pair[0].site) <= rank(pair[1].site)),
                "{variable}: {plan:?}"
            );
            for site in [
                Site::IconRead,
                Site::TableStart,
                Site::TableEnd,
                Site::Bound,
                Site::LastSectionTest,
            ] {
                assert!(
                    plan.iter().any(|write| write.site == site),
                    "{variable}: no {}",
                    site.name()
                );
            }
            let mut start = None;
            for write in &plan {
                assert_eq!(
                    image.read(write.at, write.original.len()),
                    Some(&write.original[..]),
                    "{variable}: {write}"
                );
                match write.site {
                    Site::IconRead => {
                        assert_eq!(
                            target(write, &write.original),
                            sidebar.icon_table,
                            "{variable}: {write}"
                        );
                        assert_eq!(target(write, &write.value), icon_table, "{variable}: {write}");
                    }
                    Site::TableStart => {
                        assert_eq!(target(write, &write.original), sidebar.table, "{variable}: {write}");
                        assert_eq!(target(write, &write.value), reloc, "{variable}: {write}");
                        start = Some(write.at);
                    }
                    Site::TableEnd => {
                        assert!(
                            start.is_some_and(|start| start < write.at && write.at < start + 0x20),
                            "{variable}: {write} does not follow its table start"
                        );
                        assert_eq!(
                            target(write, &write.original),
                            sidebar.table + 0x180,
                            "{variable}: {write}"
                        );
                        assert_eq!(target(write, &write.value), reloc + 0x1c0, "{variable}: {write}");
                    }
                    Site::Bound => {
                        let limit = |bytes: &[u8]| u32::from_le_bytes(bytes.try_into().unwrap());
                        assert_eq!(
                            limit(&write.value),
                            limit(&write.original) + 0x40,
                            "{variable}: {write}"
                        );
                    }
                    Site::LastSectionTest => {
                        assert_eq!(
                            (&write.original[..], &write.value[..]),
                            (&[5][..], &[6][..]),
                            "{variable}: {write}"
                        );
                    }
                }
                if write.site != Site::TableEnd {
                    start = start.filter(|_| write.site == Site::TableStart);
                }
            }
            Pins::open(&image, "settings.writes").addresses("operands", plan.iter().map(|write| write.at));
        }
    }

    struct Fake {
        base: usize,
        bytes: Vec<u8>,
        broken: Vec<(usize, Vec<u8>)>,
        log: Vec<(usize, Vec<u8>)>,
    }

    impl Code for Fake {
        fn read(&self, at: usize, len: usize) -> Option<&[u8]> {
            self.bytes.get(at.checked_sub(self.base)?..)?.get(..len)
        }

        unsafe fn write(&mut self, at: usize, bytes: &[u8]) -> bool {
            self.log.push((at, bytes.to_vec()));
            if self.broken.contains(&(at, bytes.to_vec())) {
                return false;
            }
            let start = at - self.base;
            self.bytes[start..start + bytes.len()].copy_from_slice(bytes);
            true
        }
    }

    fn fake_plan() -> Vec<Write> {
        let write = |site, at, original: &[u8], value: &[u8]| Write {
            site,
            at,
            original: original.to_vec(),
            value: value.to_vec(),
        };
        vec![
            write(
                Site::TableStart,
                0x1003,
                &[0x10, 0x20, 0x30, 0x40],
                &[0x50, 0x60, 0x70, 0x80],
            ),
            write(
                Site::TableEnd,
                0x100b,
                &[0x11, 0x21, 0x31, 0x41],
                &[0x51, 0x61, 0x71, 0x81],
            ),
            write(
                Site::Bound,
                0x1013,
                &[0x80, 0x01, 0x00, 0x00],
                &[0xc0, 0x01, 0x00, 0x00],
            ),
            write(Site::LastSectionTest, 0x1019, &[0x05], &[0x06]),
        ]
    }

    fn fake(plan: &[Write], broken: Vec<(usize, Vec<u8>)>) -> Fake {
        let mut bytes = vec![0x90; 0x20];
        for write in plan {
            bytes[write.at - 0x1000..][..write.original.len()].copy_from_slice(&write.original);
        }
        Fake {
            base: 0x1000,
            bytes,
            broken,
            log: Vec::new(),
        }
    }

    #[test]
    fn a_site_whose_bytes_differ_from_the_decoded_ones_refuses_before_any_write() {
        let plan = fake_plan();
        let mut memory = fake(&plan, Vec::new());
        memory.bytes[0x16] = 0x01;
        let before = memory.bytes.clone();
        // SAFETY: the fake only writes its own vector.
        let refusal = unsafe { apply(&mut memory, &plan) }.unwrap_err();
        assert_eq!(
            refusal,
            Refusal::NotLocated {
                write: 2,
                found: Some(vec![0x80, 0x01, 0x00, 0x01])
            }
        );
        assert_eq!(memory.log, Vec::<(usize, Vec<u8>)>::new());
        assert_eq!(memory.bytes, before);
        assert_eq!(
            refusal.describe(&plan),
            "section table write 3 of 4 (loop bound at 0x1013) refused, the bytes there are 80 01 00 01, not the 80 01 00 00 the locator decoded, so nothing was written"
        );
    }

    #[test]
    fn a_failed_write_rolls_back_the_earlier_writes_in_reverse() {
        let plan = fake_plan();
        let mut memory = fake(&plan, vec![(0x1013, vec![0xc0, 0x01, 0x00, 0x00])]);
        let before = memory.bytes.clone();
        // SAFETY: the fake only writes its own vector.
        let refusal = unsafe { apply(&mut memory, &plan) }.unwrap_err();
        assert_eq!(
            refusal,
            Refusal::Failed {
                write: 2,
                rollback: Rollback::Done
            }
        );
        assert_eq!(
            memory.log,
            vec![
                (0x1003, vec![0x50, 0x60, 0x70, 0x80]),
                (0x100b, vec![0x51, 0x61, 0x71, 0x81]),
                (0x1013, vec![0xc0, 0x01, 0x00, 0x00]),
                (0x100b, vec![0x11, 0x21, 0x31, 0x41]),
                (0x1003, vec![0x10, 0x20, 0x30, 0x40]),
            ]
        );
        assert_eq!(memory.bytes, before);
        assert_eq!(
            refusal.describe(&plan),
            "section table write 3 of 4 (loop bound at 0x1013) failed, the writes before it were rolled back"
        );
    }

    #[test]
    fn a_failed_restore_stops_the_rollback_and_names_every_write_that_stays() {
        let plan = fake_plan();
        let mut memory = fake(
            &plan,
            vec![
                (0x1013, vec![0xc0, 0x01, 0x00, 0x00]),
                (0x100b, vec![0x11, 0x21, 0x31, 0x41]),
            ],
        );
        // SAFETY: the fake only writes its own vector.
        let refusal = unsafe { apply(&mut memory, &plan) }.unwrap_err();
        assert_eq!(
            refusal,
            Refusal::Failed {
                write: 2,
                rollback: Rollback::Stopped { at: 1 }
            }
        );
        assert_eq!(
            memory.log,
            vec![
                (0x1003, vec![0x50, 0x60, 0x70, 0x80]),
                (0x100b, vec![0x51, 0x61, 0x71, 0x81]),
                (0x1013, vec![0xc0, 0x01, 0x00, 0x00]),
                (0x100b, vec![0x11, 0x21, 0x31, 0x41]),
            ]
        );
        assert_eq!(memory.bytes[0x03..0x07], [0x50, 0x60, 0x70, 0x80]);
        assert_eq!(memory.bytes[0x0b..0x0f], [0x51, 0x61, 0x71, 0x81]);
        assert_eq!(memory.bytes[0x13..0x17], [0x80, 0x01, 0x00, 0x00]);
        assert_eq!(memory.bytes[0x19], 0x05);
        assert_eq!(
            refusal.describe(&plan),
            "section table write 3 of 4 (loop bound at 0x1013) failed and rollback stopped at write 2 of 4 (table end at 0x100b), so these writes stay: table start at 0x1003, table end at 0x100b"
        );
    }

    #[test]
    fn the_section_render_reads_the_six_arguments_its_detour_forwards() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon)).unwrap();
            assert_eq!(
                arguments::forwards(&image, sidebar.render, SECTION_ARGUMENTS),
                Ok(()),
                "{variable}"
            );
        }
    }

    static SEEN: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn native_nav(view: *mut u8, context: usize) {
        SEEN.store(
            ((unsafe { *view.add(0x61f) } as usize) << 32) | context,
            Ordering::Relaxed,
        );
    }

    #[test]
    fn arm64_sidebar_table_and_last_section_writes_reencode_cleanly() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
        let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon)).unwrap();
        assert_eq!(sidebar.entry, 0x40);
        assert_eq!(sidebar.table_end, sidebar.table + 0x180);
        assert_eq!(sidebar.native_starts, Vec::<usize>::new());
        assert!(!sidebar.table_reads.is_empty());
        assert!(!sidebar.bounds.is_empty());
        assert!(!sidebar.icon_sites.is_empty());
        let reloc = sidebar.table + 0x10_0000;
        let icon_table = reloc + 0x1c0;
        let plan = super::arm64_section_plan(&image, &sidebar, reloc, icon_table).unwrap();
        for read in &sidebar.table_reads {
            let site = read.start;
            let adrp_w = plan.iter().find(|w| w.at == site).unwrap();
            let add_w = plan.iter().find(|w| w.at == site + 4).unwrap();
            let Ins::Adrp { rd, page } = arm64::decode(u32::from_le_bytes(adrp_w.value.as_slice().try_into().unwrap()), site) else {
                panic!("expected adrp at {site:#x}");
            };
            let Ins::Add { rn, imm, .. } = arm64::decode(u32::from_le_bytes(add_w.value.as_slice().try_into().unwrap()), site + 4) else {
                panic!("expected add at {:#x}", site + 4);
            };
            assert_eq!(rn, rd);
            assert_eq!(page.wrapping_add(imm as usize), reloc);
        }
        let bound_writes: Vec<_> = plan
            .iter()
            .filter(|w| matches!(w.site, super::Site::Bound))
            .collect();
        assert_eq!(bound_writes.len(), sidebar.bounds.len());
        for w in bound_writes {
            let orig = arm64::decode(u32::from_le_bytes(w.original.as_slice().try_into().unwrap()), w.at);
            let next = arm64::decode(u32::from_le_bytes(w.value.as_slice().try_into().unwrap()), w.at);
            match (orig, next) {
                (
                    Ins::Add {
                        rd: 31,
                        rn: r0,
                        imm: i0,
                        flags: true,
                    },
                    Ins::Add {
                        rd: 31,
                        rn: r1,
                        imm: i1,
                        flags: true,
                    },
                ) => {
                    assert_eq!(r0, r1);
                    assert_eq!((-i1) as usize, (-i0) as usize + sidebar.entry);
                }
                (
                    Ins::Add {
                        rd: d0,
                        rn: r0,
                        imm: i0,
                        flags: false,
                    },
                    Ins::Add {
                        rd: d1,
                        rn: r1,
                        imm: i1,
                        flags: false,
                    },
                ) => {
                    assert_eq!((d0, r0), (d1, r1));
                    assert_eq!(i1 as usize, i0 as usize + sidebar.entry);
                }
                (Ins::Mov { rd: d0, imm: i0 }, Ins::Mov { rd: d1, imm: i1 }) => {
                    assert_eq!(d0, d1);
                    assert_eq!(i1 as usize, i0 as usize + sidebar.entry);
                }
                other => panic!("unexpected arm64 bound rewrite at {:#x}: {other:?}", w.at),
            }
        }
        let tests: Vec<_> = plan
            .iter()
            .filter(|w| matches!(w.site, super::Site::LastSectionTest))
            .collect();
        assert!(!tests.is_empty());
        for w in tests {
            let Ins::Add { rd: 31, imm: orig_imm, flags: true, .. } = arm64::decode(u32::from_le_bytes(w.original.as_slice().try_into().unwrap()), w.at) else {
                panic!("expected orig cmp at {:#x}", w.at);
            };
            let Ins::Add { rd: 31, imm: next_imm, flags: true, .. } = arm64::decode(u32::from_le_bytes(w.value.as_slice().try_into().unwrap()), w.at) else {
                panic!("expected next cmp at {:#x}", w.at);
            };
            assert_eq!((-orig_imm, -next_imm), (5, 6));
        }
    }

    #[test]
    fn navigation_preserves_the_page_and_context() {
        NAV_TRAMP.store(native_nav as *const () as usize, Ordering::Relaxed);
        PAGE_AT.store(0x61f, Ordering::Relaxed);
        let mut view = [0; 0x620];
        for page in 0..=END_PAGE {
            view[0x61f] = page;
            eq_nav_detour(view.as_mut_ptr(), 0x1234);
            let native_page = if (FIRST_PAGE..END_PAGE).contains(&page) {
                24
            } else {
                page
            };
            assert_eq!(SEEN.load(Ordering::Relaxed), (usize::from(native_page) << 32) | 0x1234);
            assert_eq!(view[0x61f], page);
        }
    }

    #[cfg(target_arch = "x86_64")]
    extern "C" fn native_section(out: usize, view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize {
        out ^ (unsafe { *view.add(0x61f) } as usize)
            ^ a.rotate_left(8)
            ^ b.rotate_left(16)
            ^ c.rotate_left(24)
            ^ d.rotate_left(32)
    }

    #[cfg(target_arch = "aarch64")]
    extern "C" fn native_section(view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize {
        (unsafe { *view.add(0x61f) } as usize) ^ a.rotate_left(8) ^ b.rotate_left(16) ^ c.rotate_left(24) ^ d.rotate_left(32)
    }

    #[test]
    fn native_sections_receive_all_original_arguments() {
        SECTION_TRAMP.store(native_section as *const () as usize, Ordering::Relaxed);
        PAGE_AT.store(0x61f, Ordering::Relaxed);
        let mut view = [0; 0x620];
        view[0x61f] = 17;
        #[cfg(target_arch = "x86_64")]
        {
            let expected = native_section(0x1234, view.as_mut_ptr(), 3, 5, 7, 11);
            let result = unsafe { eq_section_detour(0x1234, view.as_mut_ptr(), 3, 5, 7, 11) };
            assert_eq!(result, expected);
        }
        #[cfg(target_arch = "aarch64")]
        {
            let expected = native_section(view.as_mut_ptr(), 3, 5, 7, 11);
            let result = unsafe { eq_section_detour(view.as_mut_ptr(), 3, 5, 7, 11) };
            assert_eq!(result, expected);
        }
        assert_eq!(view[0x61f], 17);
    }

    static NAMED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

    extern "C" fn native_write_str(formatter: usize, text: *const u8, len: usize) -> bool {
        let text = unsafe { std::slice::from_raw_parts(text, len) };
        *NAMED.lock().unwrap() = format!("{formatter:#x} {}", String::from_utf8_lossy(text));
        false
    }

    extern "C" fn native_page_name(page: *const u8, formatter: usize) -> bool {
        *NAMED.lock().unwrap() = format!("{formatter:#x} native {}", unsafe { *page });
        true
    }

    #[test]
    fn custom_pages_have_names() {
        WRITE_STR.store(native_write_str as *const () as usize, Ordering::Relaxed);
        PAGE_NAME_TRAMP.store(native_page_name as *const () as usize, Ordering::Relaxed);
        for page in 0..=END_PAGE {
            let failed = eq_page_name_detour(&page, 0x1234);
            let expected = match PAGE_LABELS.get(page.wrapping_sub(FIRST_PAGE) as usize) {
                Some(&(_, id, _)) => (format!("0x1234 {id}"), false),
                None => (format!("0x1234 native {page}"), true),
            };
            assert_eq!((NAMED.lock().unwrap().clone(), failed), expected);
        }
    }
}
