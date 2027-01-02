//! Resolve a key's editor while GPUI lends us the input Window and App.
//! A selected channel or an arbitrary focused text input is insufficient.
use std::ffi::c_void;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::{ACCOUNT, Composer, FIELDS, PANES, attachments, entity_state, latest, observe, owner};
use crate::components::gpui::{Gpui, surface_hooks};
use crate::patches::{composer_reply, sidebar_chat};
use crate::plugin_api::{chat_buttons, extensions};

type Key = [u32; 2];

fn resolve(
    text: Key,
    live: Key,
    editors: [Option<Composer>; 2],
    read: impl Fn(Composer) -> Option<Key>,
) -> Option<Composer> {
    if text[0] == 0 || text != live {
        return None;
    }
    let mut matches = editors
        .into_iter()
        .flatten()
        .filter(|&editor| read(editor) == Some(text));
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// # Safety
/// The keyboard dispatch owns this Window and App on the GPUI thread.
pub(crate) unsafe fn focused(window: *mut c_void, app: *mut c_void, text: Key) -> Option<Value> {
    if window.is_null() || app.is_null() || window.addr() != Gpui::main_window() {
        return None;
    }
    // SAFETY: dispatch holds the native window for this input.
    let live = unsafe { surface_hooks::current_focus_key(window.addr()) }?;
    let main = chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed);
    let side = sidebar_chat::active();
    let selected = extensions::selected_channel_id();
    let account = ACCOUNT.load(Ordering::Acquire);
    let editors = {
        let panes = PANES.try_lock().ok()?;
        [main, side].map(|channel| {
            let expected = owner::resolve(selected, main, side, channel)?;
            let composer = latest(&panes, channel)?.composer;
            (composer.account == account && composer.owner == Some(expected) && composer.in_window(window.addr()))
                .then_some(composer)
        })
    };
    let controls = composer_reply::controls()?;
    let fields = FIELDS.get()?;
    let tray = attachments::removal()?;
    let composer = resolve(text, live, editors, |editor| {
        // SAFETY: these generation-checked handles were observed on the
        // same pane. Skip a released or leased entity without updating it.
        unsafe {
            let state = entity_state(fields, app.addr(), editor.handle[0]);
            if state.is_null() || controls.editor_focus_key(state)? != live {
                return None;
            }
            let pane = entity_state(fields, app.addr(), editor.view[0]);
            if pane.is_null()
                || tray.channel(pane) != Some(editor.channel)
                || pane.add(fields.editor).cast::<u64>().read_unaligned() != editor.handle[0]
                || owner::drawn(app.addr(), editor.channel, editor.view[0]) != editor.owner
            {
                return None;
            }
            Some(live)
        }
    })?;
    (ACCOUNT.load(Ordering::Acquire) == account).then_some(())?;
    Some(json!({"channelId": composer.channel.to_string(), "pane": observe::pane_name(composer.owner?)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_focus_requires_one_exact_live_editor_and_both_key_words() {
        let main = Composer {
            account: 5,
            mount: 9,
            owner: Some(owner::Owner::Main),
            view: [1; 4],
            handle: [2; 4],
            window: 14,
            channel: 123_456_789_012_345_678,
        };
        let side = Composer {
            channel: main.channel + 1,
            owner: Some(owner::Owner::Sidebar),
            view: [3; 4],
            handle: [4; 4],
            ..main
        };
        let editors = [Some(main), Some(side)];
        let read = |editor| Some(if editor == main { [2, 4] } else { [3, 4] });
        assert_eq!(resolve([2, 4], [2, 4], editors, read), Some(main));
        assert_eq!(resolve([3, 4], [3, 4], editors, read), Some(side));
        assert_eq!(resolve([3, 4], [2, 4], editors, read), None);
        assert_eq!(resolve([3, 5], [3, 5], editors, read), None);
        assert_eq!(resolve([3, 4], [3, 4], [Some(main), None], read), None);
        assert_eq!(resolve([2, 4], [2, 4], editors, |_| Some([2, 4])), None);
        assert_eq!(resolve([0, 4], [0, 4], editors, |_| Some([0, 4])), None);
        assert_eq!(resolve([2, 4], [2, 4], editors, |_| None), None);
    }
}
