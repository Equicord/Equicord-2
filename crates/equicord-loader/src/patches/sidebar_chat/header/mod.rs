mod pins;
mod pins_clickable;

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use crate::components::gpui::{self, Div, Gpui, locate, surface_layers};
use crate::plugin_api::{extensions, header_bar, notifications};
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{Op, Target};

use super::{current, functions_referencing, mount_token, still_mounted};

const OWNER: &str = "SidebarChat";
const ID: &str = "sidebar-message-search";
const EVENT: &str = "equicord:sidebar-chat-search";

type Child = (usize, usize);

fn locate_rows(image: &Image) -> Result<(usize, Child, Child), String> {
    let channels = functions_referencing(image, b"thread-pane-channel");
    let pins = functions_referencing(image, b"app-chat-pins");
    let shared = functions_referencing(image, b"thread-header-shared");
    let header = choose(
        channels
            .into_iter()
            .filter(|site| pins.contains(site) && shared.contains(site)),
        Survivors::One,
        Ok,
    )
    .named("sidebar channel header")?;
    let (start, end) = image.function_bounds(header).ok_or("missing sidebar header bounds")?;
    let basics = locate::basics(image)?;
    let addresses = flow::addresses(image, start, end);
    let anchor = |needle: &[u8]| {
        let strings = image.find(needle);
        addresses
            .iter()
            .filter(|(_, target)| strings.contains(target))
            .map(|&(site, _)| site)
            .min()
    };
    let compact = anchor(b"thread-header-shared").ok_or("missing compact header anchor")?;

    let mut inserts = Vec::new();
    let mut flex_rows = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if insn.at <= compact {
            return ControlFlow::Continue(());
        }
        let Op::Call(Target::Direct(callee)) = insn.op else {
            return ControlFlow::Continue(());
        };
        if callee == basics.div_flex
            && let Value::Stack(out) = state.argument(0)
        {
            flex_rows.push((insn.at, out));
        }
        let [Value::Stack(out), Value::Stack(parent), Value::Stack(child)] = [0, 1, 2].map(|n| state.argument(n))
        else {
            return ControlFlow::Continue(());
        };
        if out == parent || out == child || parent == child {
            return ControlFlow::Continue(());
        }
        if let Some((callee_start, callee_end)) = image.function_bounds(callee).filter(|&(start, _)| start == callee)
            && surface_layers::returns_div(image, callee_start, callee_end)
            && let Ok(calls) = locate::direct_calls(image, callee_start, (callee_end - callee_start).min(0x180), true)
            && calls
                .iter()
                .any(|&target| surface_layers::appends_element(image, target, &basics))
            && arguments::forwards(image, callee, 3).is_ok()
        {
            inserts.push((insn.at, callee, parent));
        }
        ControlFlow::Continue(())
    });
    inserts.sort_unstable();
    inserts.dedup();
    let &(compact_site, compact_child, _) = inserts.first().ok_or("missing shared header control row")?;
    let (_, typed_child) = crate::components::settings::footer::locate(image)?;
    let (full_site, full_child) = choose(
        inserts
            .iter()
            .filter(|&&(site, callee, _)| site > compact_site && callee == typed_child),
        Survivors::One,
        |&(site, callee, parent)| {
            flex_rows
                .iter()
                .any(|&(at, out)| compact_site < at && at < site && out == parent)
                .then_some((site, callee))
                .ok_or_else(|| "parent has no native flex builder".to_owned())
        },
    )
    .named("full sidebar header control row")?;
    arguments::forwards(image, header, 4).map_err(|error| error.describe("sidebar header"))?;
    Ok((header, (compact_site, compact_child), (full_site, full_child)))
}

static RENDER: AtomicUsize = AtomicUsize::new(0);
static COMPACT_CHILD: AtomicUsize = AtomicUsize::new(0);
static FULL_CHILD: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static HEADER_CHANNEL: Cell<Option<u64>> = const { Cell::new(None) };
    static HEADER_APP: Cell<usize> = const { Cell::new(0) };
    static HEADER_CONTEXT: Cell<*const usize> = const { Cell::new(std::ptr::null()) };
    static STOCK_PINS: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn observe_channel(channel: u64) {
    if HEADER_APP.get() != 0 {
        HEADER_CHANNEL.set(Some(channel));
    }
}

pub(crate) fn redraw() {
    let channel = super::active();
    if let Some((_, mount)) = current(channel) {
        let view = mount.view;
        if notifications::run_on_app(move |app| Gpui::notify_view(app, view)) {
            notifications::wake();
        }
    }
}

fn button_value<T>(read: impl FnOnce(&serde_json::Value) -> Option<T>) -> Option<T> {
    extensions::with_visible_meta("header_bar", OWNER, ID, |meta| {
        (meta["location"] == "sidebartoolbar" && meta["disabled"] != true && meta["visible"] != false)
            .then(|| read(meta))
            .flatten()
    })
}

fn search_arg(channel: u64, token: usize, instance: u64, account: u64) -> Option<&'static str> {
    type CachedArg = ([u64; 4], &'static str);
    thread_local! {
        static LAST: Cell<Option<CachedArg>> = const { Cell::new(None) };
    }
    let key = [channel, token as u64, instance, account];
    if let Some((previous, arg)) = LAST.get()
        && previous == key
    {
        return Some(arg);
    }
    let arg = gpui::interned(&format!("{channel}:{token}:{instance}:{account}")).ok()?;
    LAST.set(Some((key, arg)));
    Some(arg)
}

fn search(arg: &str) {
    let mut parts = arg
        .split(':')
        .map(|value| value.parse::<u64>().ok())
        .map_while(|value| value);
    let [Some(channel), Some(mount), Some(instance), Some(account)] = [(); 4].map(|_| parts.next()) else {
        return;
    };
    if crate::api::state::account_generation() != account || mount_token(channel) != Some(mount as usize) {
        return;
    }
    if notifications::run_on_app(move |app| {
        // SAFETY: the notification closure receives the live App on its UI thread.
        if unsafe { still_mounted(app, channel, mount as usize) }
            && crate::api::state::account_generation() == account
            && button_value(instance_value) == Some(instance)
        {
            crate::bridge::dispatch_account_event(
                EVENT,
                json!({"channelId":channel.to_string(), "sidebarMount":mount.to_string(), "instance":instance.to_string()}),
                account,
            );
        }
    }) {
        notifications::wake();
    }
}

fn instance_value(meta: &serde_json::Value) -> Option<u64> {
    meta["instance"].as_str()?.parse().ok()
}

pub(super) fn delivery(event: &str, data: &str) -> bool {
    if event != EVENT {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(data).is_ok_and(|payload| {
        let number = |key: &str| payload[key].as_str()?.parse::<u64>().ok();
        let (Some(channel), Some(mount), Some(instance)) =
            (number("channelId"), number("sidebarMount"), number("instance"))
        else {
            return false;
        };
        mount_token(channel) == Some(mount as usize) && button_value(instance_value) == Some(instance)
    })
}

extern "C-unwind" fn render(out: usize, a: usize, b: usize, cx: *const usize) -> usize {
    // SAFETY: the locator checks the four-argument renderer, which writes to out and borrows Context.
    let original: extern "C-unwind" fn(usize, usize, usize, *const usize) -> usize =
        unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    let app = if cx.is_null() { 0 } else { unsafe { cx.read() } };
    let old_app = HEADER_APP.replace(app);
    let old_channel = HEADER_CHANNEL.replace(None);
    let old_context = HEADER_CONTEXT.replace(cx);
    let old_pins = STOCK_PINS.replace(false);
    struct Restore(usize, Option<u64>, *const usize, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            HEADER_CHANNEL.set(self.1);
            HEADER_APP.set(self.0);
            HEADER_CONTEXT.set(self.2);
            STOCK_PINS.set(self.3);
        }
    }
    let _restore = Restore(old_app, old_channel, old_context, old_pins);
    original(out, a, b, cx)
}

type Append = extern "C-unwind" fn(*mut Div, *mut Div, *mut [u64; 4]) -> *mut Div;

fn append(original: &AtomicUsize, out: *mut Div, parent: *mut Div, child: *mut [u64; 4]) -> *mut Div {
    // SAFETY: both located direct calls return a native Div and consume the parent and erased child.
    let original: Append = unsafe { std::mem::transmute(original.load(Ordering::Acquire)) };
    let result = original(out, parent, child);
    let _ = std::panic::catch_unwind(|| {
        let Some(channel) = HEADER_CHANNEL.get() else {
            return;
        };
        let Some((token, _)) = current(channel) else {
            return;
        };
        let app = HEADER_APP.get();
        if result != out || out.is_null() || app == 0 || !gpui::is_ready() {
            return;
        }
        // Either row can omit the stock action. Only add a native button when this render did not build one.
        let pins = (!STOCK_PINS.get()).then(pins::header_button).flatten();
        let search_button = button_value(|meta| Some((instance_value(meta)?, meta["label"].as_str()?.to_owned())))
            .and_then(|(instance, label)| {
                let account = crate::api::state::account_generation();
                let arg = search_arg(channel, token, instance, account)?;
                // SAFETY: the renderer scope holds the live App.
                unsafe { header_bar::sidebar_search_button(app, &label, arg, search) }
            });
        if pins.is_none() && search_button.is_none() {
            return;
        }
        // The title can leave unused width before the trailing header controls.
        let mut trailing = Gpui.style(Gpui.flex(Gpui.div()), |style| {
            style.flex_grow(1.0);
            style.put(style.layout.justify_content, 3u8); // FlexEnd
        });
        for button in [pins, search_button].into_iter().flatten() {
            trailing = Gpui.push_any(trailing, button);
        }
        // SAFETY: the stock append initialized out and both Divs move into the native builder.
        unsafe { out.write_unaligned(Gpui.child(out.read_unaligned(), trailing)) };
    });
    result
}

extern "C-unwind" fn compact(out: *mut Div, parent: *mut Div, child: *mut [u64; 4]) -> *mut Div {
    append(&COMPACT_CHILD, out, parent, child)
}

extern "C-unwind" fn full(out: *mut Div, parent: *mut Div, child: *mut [u64; 4]) -> *mut Div {
    append(&FULL_CHILD, out, parent, child)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let (renderer, (compact_site, compact_target), (full_site, full_target)) = locate_rows(image)?;
    if let Err(error) = pins::install(image, renderer) {
        crate::log(&format!("SidebarChat Pins: {error}"));
    }
    // SAFETY: the replacement forwards the verified renderer arguments and result unchanged.
    unsafe { Hook::install(renderer, render as *const () as usize, &RENDER) }?;
    replace_direct_call(
        image,
        compact_site,
        compact_target,
        compact as *const () as usize,
        || {
            COMPACT_CHILD.store(compact_target, Ordering::Release);
            Ok(())
        },
    )?;
    replace_direct_call(image, full_site, full_target, full as *const () as usize, || {
        FULL_CHILD.store(full_target, Ordering::Release);
        Ok(())
    })
}

#[cfg(test)]
#[test]
fn sidebar_chat_search_arg_tracks_the_mount_button_and_account() {
    let arg = search_arg(123456789012345678, 2, 3, 4).unwrap();
    assert_eq!(arg, "123456789012345678:2:3:4");
    assert_eq!(search_arg(123456789012345678, 2, 3, 4), Some(arg));
    assert_eq!(search_arg(1, 2, 3, 4), Some("1:2:3:4"));
    assert_eq!(search_arg(1, 5, 3, 4), Some("1:5:3:4"));
    assert_eq!(search_arg(1, 5, 6, 4), Some("1:5:6:4"));
    assert_eq!(search_arg(1, 5, 6, 7), Some("1:5:6:7"));
}

#[cfg(test)]
#[test]
fn sidebar_chat_locates_both_header_control_rows() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (_, compact, full) = locate_rows(&image).unwrap();
    assert_ne!(compact.1, full.1);
    assert!(
        locate::icon_names(&image, "icons/Settings.svg")
            .unwrap()
            .iter()
            .any(|(name, _)| name == "icons/MagnifyingGlass.svg")
    );
    eprintln!(
        "sidebar header control calls at {:#x} and {:#x}",
        compact.0 - image.base,
        full.0 - image.base
    );
}
