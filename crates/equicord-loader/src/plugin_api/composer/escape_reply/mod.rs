//! Route native Escape to the focused SidebarChat composer when both panes have replies.

mod locate;
use super::{Composer, EDITS, FIELDS, PANE_TYPE, attachments, entity_state, owner};
use crate::components::gpui::{Gpui, surface_hooks};
use crate::patches::{
    composer_reply,
    edit_attachments::lifecycle::{self, InlineEdit},
    open_channel, sidebar_chat,
};
use crate::plugin_api::chat_buttons;
use crate::utils::{hook::replace_direct_call, image::Image};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

static MAIN: AtomicUsize = AtomicUsize::new(0);
type Main = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void) -> u8;

unsafe fn live_pair(work: *mut c_void, app: *mut c_void, window: *mut c_void) -> Option<[Composer; 2]> {
    if work.is_null() || app.is_null() || window.is_null() || window.addr() != Gpui::main_window() {
        return None;
    }
    let side = sidebar_chat::active();
    if side == 0 {
        return None;
    }
    let main = chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed);
    let pair = [owner::target(main)?, owner::target(side)?];
    if pair[0].account != super::ACCOUNT.load(Ordering::Acquire)
        || pair[0].account != pair[1].account
        || pair[0].owner != Some(owner::Owner::Main)
        || pair[1].owner != Some(owner::Owner::Sidebar)
        || pair[0].view[0] == pair[1].view[0]
        || pair[0].handle[0] == pair[1].handle[0]
    {
        return None;
    }
    let access = owner::access()?;
    let fields = FIELDS.get()?;
    let controls = composer_reply::controls()?;
    let edits = EDITS.get()?;
    let tray = attachments::removal()?;
    // SAFETY: this exact Workspace action lends Workspace, App and Window on
    // the app thread. Read the same zero-only panel guard as the caller.
    unsafe {
        let root: extern "C-unwind" fn(*const u8) -> *const u8 = std::mem::transmute(access.root);
        let model = root(work.cast());
        if model.is_null() || model.add(access.tag).read() != 0 {
            return None;
        }
        let live = surface_hooks::current_focus_key(window.addr())?;
        for (idx, c) in pair.iter().enumerate() {
            let sidebar = idx == 1;
            if !c.in_window(window.addr()) || access.view(work.cast(), sidebar)? != c.view[0] {
                return None;
            }
            let pane = entity_state(fields, app.addr(), c.view[0]);
            let editor = entity_state(fields, app.addr(), c.handle[0]);
            if pane.is_null()
                || editor.is_null()
                || tray.channel(pane) != Some(c.channel)
                || pane.add(fields.editor).cast::<u64>().read_unaligned() != c.handle[0]
                || editor.add(edits.marked_tag).read() != 0
                || (controls.editor_focus_key(editor)? == live) != sidebar
            {
                return None;
            }
        }
    }
    Some(pair)
}

unsafe fn eligible(work: *mut c_void, cx: *mut c_void, window: *mut c_void) -> Option<()> {
    if cx.is_null() || open_channel::update_entity().is_none() {
        return None;
    }
    // SAFETY: the caller has the typed Workspace Context and its live App.
    let app = unsafe { cx.cast::<*mut c_void>().read_unaligned() };
    let pair = unsafe { live_pair(work, app, window) }?;
    let controls = composer_reply::controls()?;
    for c in pair {
        // Each update ends before the next one starts. No pane reference,
        // callback or synchronization guard escapes an update.
        if !unsafe { super::entity_available(app, c.view[0]) } {
            return None;
        }
        let mut ready = false;
        open_channel::update(app, c.view, PANE_TYPE, |pane, pane_cx| {
            // SAFETY: typed update leases this view. Check the native edit
            // predicate and live reply, without mutating either.
            ready = unsafe {
                matches!(lifecycle::writable(pane.cast()), Some(InlineEdit::Idle))
                    && matches!(controls.current(pane, pane_cx), Some(Some(_)))
            };
        });
        if !ready || unsafe { live_pair(work, app, window) }? != pair {
            return None;
        }
    }
    Some(())
}

unsafe extern "C-unwind" fn route(work: *mut c_void, cx: *mut c_void, window: *mut c_void) -> u8 {
    // SAFETY: the checked caller is the Workspace action after overlay handling.
    if unsafe { eligible(work, cx, window) }.is_some() {
        // Phoenix next leases its own cloned secondary entity. The false
        // result leaves its reply take, notification and fallback intact.
        return 0;
    }
    // SAFETY: published before the call site becomes reachable.
    let original: Main = unsafe { std::mem::transmute(MAIN.load(Ordering::Acquire)) };
    unsafe { original(work, cx, window) }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let update = open_channel::update_entity().ok_or("missing pane update")?;
    let (at, main) = locate::site(image, update).ok_or("unexpected EscapeChannels main call")?;
    replace_direct_call(image, at, main, route as *const () as usize, || {
        MAIN.store(main, Ordering::Release);
        Ok(())
    })
}
