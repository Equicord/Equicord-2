//! Bind a media tile to the pane and expression picker that rendered it.
//! A GIF or Mana child may render separately from its owning ChatPaneView.

use std::ffi::c_void;
use std::sync::OnceLock;

use super::{Composer, FIELDS, attachments, entity_state, owner, still_open};
use crate::plugin_api::{chat_buttons, extensions::ExtensionEntry};
use crate::utils::image::Image;

#[path = "picker_locate.rs"]
mod locate;

pub(crate) use locate::locate;

static LAYOUT: OnceLock<Layout> = OnceLock::new();

#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) popup: usize,
    pub(crate) closed: u32,
    pub(crate) mode: usize,
    pub(crate) modes: u32,
    pub(crate) trap: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Target {
    account: u64,
    channel: u64,
    mount: usize,
    trap: u64,
}

pub(crate) fn install(image: &Image, root: (usize, usize)) -> Result<(), String> {
    let layout = locate(image, root)?;
    LAYOUT
        .set(layout)
        .map_err(|_| "picker ownership already installed".into())
}

impl Layout {
    /// # Safety
    /// The caller owns a live ChatPaneView borrow. Read only initialized
    /// fields, including the trap's generation only when its key is present.
    unsafe fn key(self, pane: *const u8) -> Option<u64> {
        // SAFETY: the root tests the popup discriminant before reading its
        // body. Only the modes in the native composer tab mask may send.
        unsafe {
            if pane.add(self.popup).cast::<u32>().read_unaligned() == self.closed {
                return None;
            }
            let mode = pane.add(self.mode).cast::<u64>().read_unaligned();
            if mode >= u32::BITS as u64 || self.modes & (1 << mode) == 0 {
                return None;
            }
            let trap = pane.add(self.trap);
            (trap.cast::<u32>().read_unaligned() != 0).then(|| trap.cast::<u64>().read_unaligned())
        }
    }
}

impl Target {
    /// # Safety
    /// The pane and its Context are borrowed by the located root renderer.
    pub(crate) unsafe fn drawn(pane: usize, cx: *const *mut c_void, window: *mut c_void) -> Option<Self> {
        if pane == 0 || cx.is_null() {
            return None;
        }
        let pane = pane as *const u8;
        // SAFETY: the root adapter supplies ChatPaneView and its GPUI
        // Context. The latter begins with App followed by the pane handle.
        let (channel, view) = unsafe {
            (
                attachments::removal()?.channel(pane)?,
                cx.add(1).cast::<u64>().read_unaligned(),
            )
        };
        let composer = owner::target(channel)?;
        if composer.view[0] != view || !composer.in_window(window as usize) {
            return None;
        }
        // SAFETY: the pane is still borrowed by the same renderer.
        unsafe { Self::read(pane, composer) }
    }

    unsafe fn read(pane: *const u8, composer: Composer) -> Option<Self> {
        // SAFETY: the caller holds the identified ChatPaneView on the UI
        // thread. A recycled pane must still own the original editor.
        unsafe {
            if pane.add(FIELDS.get()?.editor).cast::<u64>().read_unaligned() != composer.handle[0] {
                return None;
            }
            Some(Self {
                account: crate::api::state::account_generation(),
                channel: composer.channel,
                mount: composer.mount,
                trap: LAYOUT.get()?.key(pane)?,
            })
        }
    }

    /// # Safety
    /// The child renderer or click listener borrows the live App on its thread.
    pub(crate) unsafe fn active(app: *mut c_void) -> Option<Self> {
        if app.is_null() {
            return None;
        }
        let fields = FIELDS.get()?;
        let channels = [
            chat_buttons::MAIN_CHANNEL.load(std::sync::atomic::Ordering::Relaxed),
            crate::patches::sidebar_chat::active(),
        ];
        let mut active = channels.into_iter().filter_map(|channel| {
            let composer = owner::target(channel)?;
            // SAFETY: GPUI owns the App throughout the callback. still_open
            // checks both native entity generations and the current owner.
            unsafe {
                if !still_open(app, composer) {
                    return None;
                }
                let pane = entity_state(fields, app as usize, composer.view[0]);
                (!pane.is_null()).then(|| Self::read(pane, composer)).flatten()
            }
        });
        // Never infer the sender from the selected channel or from focus.
        let target = active.next()?;
        active.next().is_none().then_some(target)
    }

    pub(crate) fn destination(self) -> Option<(u64, u64)> {
        (self.account == crate::api::state::account_generation() && owner::target(self.channel)?.mount == self.mount)
            .then_some((self.account, self.channel))
    }

    pub(crate) fn prefix(self, entry: &ExtensionEntry) -> String {
        let revision = crate::plugin_api::extensions::picker_revision(&entry.slot);
        self.prefix_at(entry, revision)
    }

    pub(crate) fn prefix_at(self, entry: &ExtensionEntry, revision: u64) -> String {
        let (owner, id, target) = (&entry.owner, &entry.id, &entry.target);
        format!(
            "{revision}:{}:{}:{}:{}:{}:{owner}{}:{id}{}:{target}:",
            self.account,
            self.channel,
            self.mount,
            self.trap,
            owner.len(),
            id.len(),
            target.len()
        )
    }

    pub(crate) fn verify<'a>(self, entry: &ExtensionEntry, bound: &'a str) -> Option<&'a str> {
        bound.strip_prefix(&self.prefix(entry)).filter(|id| !id.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_bound_gallery_actions_survive_redraw_but_expire_on_reopen_or_replacement() {
        use crate::plugin_api::extensions;

        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "BoundGalleryTest";
        let slot = "expression_picker";
        let pane = Target {
            account: 1,
            channel: 123456789012345678,
            mount: 50,
            trap: 70,
        };
        let register = || extensions::register(owner, slot, "", "saved", serde_json::json!({})).unwrap();
        let read = || {
            extensions::with_expression_entries(Some(pane.channel), |revision, entries| {
                let entry = entries.iter().copied().find(|e| e.owner == owner).unwrap();
                (entry.clone(), pane.prefix_at(entry, revision))
            })
        };
        register();
        let (entry, prefix) = read();
        let (redrawn, again) = read();
        assert_eq!(prefix, again);
        let reopened = Target {
            trap: pane.trap + 1,
            ..pane
        };
        let actions = [
            "pick:a:b",
            "manage:a:b",
            "remove:a:b",
            "star:a:b",
            "back",
            "custom:1",
            "source:2:QA0:saved",
            "filter:1",
        ];
        let bound = actions.map(|action| format!("{prefix}{action}"));
        for (action, key) in actions.iter().zip(&bound) {
            assert_eq!(pane.verify(&redrawn, key), Some(*action));
            assert_eq!(reopened.verify(&entry, key), None);
        }
        register();
        let (replacement, next) = read();
        assert_ne!(prefix, next);
        for key in bound {
            assert_eq!(pane.verify(&replacement, &key), None);
        }
        extensions::clear_owner(owner);
    }

    #[test]
    fn picker_actions_expire_on_reopen_remount_navigation_or_provider_change() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut entry = ExtensionEntry {
            slot: "expression_picker".into(),
            owner: "owner".into(),
            id: "one".into(),
            target: String::new(),
            meta: serde_json::Value::Null,
            hidden: false,
        };
        let origin = Target {
            account: 1,
            channel: 11,
            mount: 20,
            trap: 33,
        };
        let bound = format!("{}item:2", origin.prefix(&entry));
        assert_eq!(origin.verify(&entry, &bound), Some("item:2"));
        let revision = crate::plugin_api::extensions::picker_revision(&entry.slot);
        let stale = format!("{}item:2", origin.prefix_at(&entry, revision.wrapping_sub(1)));
        assert_eq!(origin.verify(&entry, &stale), None);
        entry.target = "11".into();
        assert_eq!(origin.verify(&entry, &bound), None);
        entry.target.clear();
        for other in [
            Target { account: 2, ..origin },
            Target { channel: 12, ..origin },
            Target { mount: 21, ..origin },
            Target {
                trap: 33 + (1 << 32),
                ..origin
            },
        ] {
            assert_eq!(other.verify(&entry, &bound), None);
        }
        entry.id = "one:item".into();
        assert_eq!(origin.verify(&entry, &bound), None);
        entry.id = "one".into();
        entry.owner = "other".into();
        assert_eq!(origin.verify(&entry, &bound), None);
    }

    #[test]
    fn picker_rejects_closed_reaction_and_absent_traps() {
        let layout = Layout {
            popup: 0,
            closed: 2,
            mode: 8,
            modes: 0b1101,
            trap: 16,
        };
        for (tag, mode, trap, expected) in [
            (1u64, 0, 55, Some(55)),
            (1, 2, 55, Some(55)),
            (1, 3, 55, Some(55)),
            (1, 1, 55, None),
            (1, 90, 55, None),
            (2, 0, 55, None),
            (1, 0, 1 << 32, None),
        ] {
            let pane = [tag, mode, trap];
            // SAFETY: the local layout and backing array have the same shape.
            assert_eq!(unsafe { layout.key(pane.as_ptr().cast()) }, expected);
        }
    }
}
