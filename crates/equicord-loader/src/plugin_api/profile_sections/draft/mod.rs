//! A deliberate read of the signed-in user's profile editor. The hosted
//! control owns a copy of the original text, never a pointer into the editor.
//! Only a click asks Phoenix to resolve pending edits against those originals.
//! A separate opt-in action may propose one pending field on the UI thread.

mod change;
mod locate;
mod stage;

#[cfg(not(test))]
pub(crate) use change::available as stage_available;
#[cfg(all(test, feature = "quickjs"))]
pub(crate) use change::test_stage;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock, Weak};

use serde_json::json;

use crate::api::{rest, state, users};
use crate::components::gpui::{Div, Gpui};
use crate::patches::gateway;
use crate::plugin_api::{extensions, message_decorations, notifications};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::intern::Interner;
use crate::utils::sys::is_plausible_ptr;

const SLOT: &str = "profile_draft";
const MAX_BYTES: usize = 1024;
static IDS: Interner = Interner::new("profile draft button IDs", 256, 32 << 10);
static PANEL: AtomicUsize = AtomicUsize::new(0);
static NATIVE: OnceLock<locate::Targets> = OnceLock::new();

pub(crate) fn install(image: &Image) -> String {
    if !message_decorations::hosts_views() || gateway::allocator() == 0 {
        return "profile draft: hosted views or native strings unavailable".into();
    }
    let found = match locate::locate(image) {
        Ok(found) => found,
        Err(err) => return format!("profile draft: {err}"),
    };
    // SAFETY: locate checks both forwarded arguments and the returned Leyline box.
    if let Err(err) = unsafe { Hook::install(found.panel, panel as *const () as usize, &PANEL) } {
        return format!("profile draft: {err}");
    }
    let stage = change::install(image, &found);
    let _ = NATIVE.set(found);
    match stage {
        Ok(()) => "profile draft: hooked Bio controls and pending text".into(),
        Err(err) => format!("profile draft: hooked Bio controls, staging disabled: {err}"),
    }
}

pub(crate) fn available() -> bool {
    NATIVE.get().is_some()
}

type Text = [String; 3];
type Native = [[usize; 3]; 3];
type Resolve = extern "C-unwind" fn(*mut Native, *const usize, u64, u64, *const Native) -> *mut Native;

// SAFETY: each descriptor belongs to an initialized, live Phoenix String.
unsafe fn copy_text(strings: &Native) -> Option<Text> {
    let mut out = Text::default();
    for (s, &[cap, ptr, len]) in out.iter_mut().zip(strings) {
        if cap > isize::MAX as usize || len > MAX_BYTES || len > cap {
            return None;
        }
        if len == 0 {
            continue;
        }
        // A String's bytes do not require word alignment.
        if !is_plausible_ptr(ptr & !7) {
            return None;
        }
        // SAFETY: the caller keeps all three buffers live while they are copied.
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        *s = std::str::from_utf8(bytes).ok()?.to_owned();
    }
    Some(out)
}

struct Owned(Native);

impl Drop for Owned {
    fn drop(&mut self) {
        for [cap, ptr, _] in self.0 {
            if cap != 0 {
                // SAFETY: each clone is a separate Phoenix String with a byte buffer of capacity cap.
                unsafe { gateway::free(ptr, cap) };
            }
        }
    }
}

pub(crate) struct Panel {
    account: (u64, u64),
    guild: Option<u64>,
    original: Text,
    scope: Option<change::Scope>,
}

// SAFETY: view is borrowed for the duration of the Bio render call.
unsafe fn capture(view: usize) -> Option<Panel> {
    let layout = NATIVE.get()?;
    // SAFETY: reads_target checks the Weak offset, its strong count and target.
    let draft = unsafe { *((view + layout.weak) as *const usize) };
    if !is_plausible_ptr(draft) {
        return None;
    }
    // SAFETY: the Weak retains the allocation. On this UI thread the following
    // reads do not re-enter Phoenix or yield while the RefCell is borrowed.
    unsafe {
        if *(draft as *const usize) == 0 || *((draft + 16) as *const isize) < 0 {
            return None;
        }
        let guild = match *((draft + layout.target) as *const u64) {
            0 => None,
            1 => Some(*((draft + layout.target + 8) as *const u64)),
            _ => return None,
        };
        if guild.is_some_and(|id| !extensions::is_snowflake(id)) {
            return None;
        }
        let account = state::profile_session(guild)?;
        let client = *((draft + layout.client) as *const usize);
        if client == 0 || client != rest::core() {
            return None;
        }
        let original = copy_text(&*((draft + layout.original) as *const Native))?;
        // The store and READY can advance in either order. Compare against
        // the editor's own native client before retaining any original text.
        if users::current(client) != Some(account.0) || client != rest::core() {
            return None;
        }
        Some(Panel {
            account,
            guild,
            original,
            scope: None,
        })
    }
}

extern "C-unwind" fn panel(view: usize, cx: usize) -> usize {
    // SAFETY: Hook installs the matching trampoline before the entry patch.
    let original: extern "C-unwind" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(PANEL.load(Ordering::Acquire)) };
    if !available() || !extensions::has_visible_slot(SLOT) {
        return original(view, cx);
    }
    // SAFETY: the hook still holds the original view and its Weak.
    let mut editor = unsafe { capture(view) };
    if let Some(panel) = &mut editor {
        // SAFETY: the original renderer has not yet returned its Context.
        panel.scope = unsafe { change::Scope::capture(cx, panel.account.1) };
    }
    let node = original(view, cx);
    let Some(editor) = editor.filter(|p| node != 0 && p.account.1 == state::account_generation()) else {
        return node;
    };
    message_decorations::append_profile_draft(node, editor)
}

impl Panel {
    pub(crate) fn render(self: &Arc<Self>, g: &Gpui) -> Option<Div> {
        if self.account != state::profile_session(self.guild)? {
            return None;
        }
        let mut controls = None;
        for entry in extensions::visible_by_priority(SLOT) {
            let Some(label) = entry.meta["label"].as_str() else {
                continue;
            };
            let Some(instance) = entry.meta["instance"].as_str() else {
                continue;
            };
            let field = entry.meta["field"].as_str().and_then(change::Field::parse);
            if field.is_some() && self.scope.is_none() {
                continue;
            }
            let Ok(id) = IDS.get(&format!("draft:{}:{}", entry.owner, entry.id)) else {
                continue;
            };
            let button = Button {
                panel: Arc::clone(self),
                key: (entry.owner, entry.id, instance.to_owned()),
                field,
            };
            let parent = controls.unwrap_or_else(|| g.gap(g.flex_col(g.div()), 4.0));
            controls = Some(g.button_with_handler(parent, id, label, move || {
                if notifications::card::focused()
                    && let Some(action) = button.action(resolve)
                {
                    crate::bridge::dispatch_profile_draft(action);
                }
            }));
        }
        controls
    }
}

pub struct Action {
    account: (u64, u64),
    guild: Option<u64>,
    key: (String, String, String),
    text: Text,
    ticket: Option<change::Ticket>,
}

impl Action {
    fn current(&self) -> bool {
        let (owner, id, instance) = &self.key;
        state::profile_session(self.guild) == Some(self.account)
            && self.ticket.as_ref().is_none_or(change::Ticket::current)
            && extensions::with_visible_meta(SLOT, owner, id, |meta| {
                (meta["instance"].as_str() == Some(instance)
                    && meta["field"].as_str().and_then(change::Field::parse) == self.ticket.as_ref().map(|t| t.field))
                .then_some(())
            })
            .is_some()
    }

    pub(crate) fn target(&self) -> Option<(String, String, String)> {
        if !self.current() {
            return None;
        }
        let [name, pronouns, bio] = &self.text;
        let mut data = json!({
            "userId": self.account.0.to_string(), "displayName": name, "pronouns": pronouns, "bio": bio,
        });
        if let Some(guild) = self.guild {
            data["guildId"] = json!(guild.to_string());
        }
        Some((self.key.0.clone(), self.key.2.clone(), data.to_string()))
    }
}

fn resolve(user: u64, guild: Option<u64>, original: &Text) -> Option<Text> {
    let client = rest::core();
    let read = NATIVE.get()?.resolve;
    if client == 0 {
        return None;
    }
    // SAFETY: rest keeps a strong count on the client throughout this read.
    if unsafe { users::current(client) } != Some(user) {
        return None;
    }
    let baseline = original.each_ref().map(|s| [s.len(), s.as_ptr() as usize, s.len()]);
    // SAFETY: locate proves the editor's five arguments, borrowed original
    // strings, and three independent clones in the output.
    let read: Resolve = unsafe { std::mem::transmute(read) };
    let mut out = Owned([[0; 3]; 3]);
    read(
        &mut out.0,
        &client,
        u64::from(guild.is_some()),
        guild.unwrap_or_default(),
        &baseline,
    );
    // SAFETY: the owned output and the captured client are both live until return.
    unsafe {
        if rest::core() != client || users::current(client) != Some(user) {
            return None;
        }
        copy_text(&out.0)
    }
}

struct Button {
    // Leyline releases the render node before GPUI dispatches the
    // button. Keep the copied data alive until the last control drops.
    panel: Arc<Panel>,
    key: (String, String, String),
    field: Option<change::Field>,
}

impl Button {
    fn action(&self, read: impl FnOnce(u64, Option<u64>, &Text) -> Option<Text>) -> Option<Action> {
        let panel = &self.panel;
        let mut action = Action {
            account: panel.account,
            guild: panel.guild,
            key: self.key.clone(),
            text: Text::default(),
            ticket: match self.field {
                Some(field) => Some(change::Ticket::new(panel, field)?),
                None => None,
            },
        };
        if !action.current() {
            return None;
        }
        action.text = read(panel.account.0, panel.guild, &panel.original)?;
        action.current().then_some(action)
    }
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_click(owner: &str, id: &str, guild: Option<u64>, text: Text) {
    let instance =
        extensions::with_visible_meta(SLOT, owner, id, |meta| meta["instance"].as_str().map(str::to_owned)).unwrap();
    crate::bridge::dispatch_profile_draft(Action {
        account: state::profile_session(guild).unwrap(),
        guild,
        key: (owner.to_owned(), id.to_owned(), instance),
        text,
        ticket: None,
    });
}

#[cfg(test)]
mod tests;
