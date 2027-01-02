// Phoenix resolves the side panel's type-erased handle before it updates
// ChatPaneView. Use those same read-only accessors to distinguish a newly
// mounted view from a stale draw of this channel in another pane.
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use super::{Composer, FIELDS, PANE_TYPE, PANES, entity_state, latest, loaded};
use crate::patches::{open_channel, sidebar_chat};
use crate::plugin_api::{chat_buttons, extensions};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::Image;
use crate::utils::ops::{Op, Target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Main,
    Sidebar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Access {
    pub(super) root: usize,
    pub(super) tag: usize,
    pub(super) panel: usize,
    pub(super) handle: usize,
}

type Read = extern "C-unwind" fn(*const u8) -> *const u8;
static ACCESS: OnceLock<Access> = OnceLock::new();

pub(super) fn resolve(selected: u64, main: u64, side: u64, channel: u64) -> Option<Owner> {
    if channel == 0 || selected != main || main == 0 || main == side {
        return None;
    }
    if channel == main {
        return Some(Owner::Main);
    }
    (channel == side).then_some(Owner::Sidebar)
}

pub(super) fn current(channel: u64) -> Option<Owner> {
    resolve(
        extensions::live_context().channel_id,
        chat_buttons::MAIN_CHANNEL.load(Ordering::Relaxed),
        sidebar_chat::active(),
        channel,
    )
}

pub(super) fn target(channel: u64) -> Option<Composer> {
    let owner = current(channel)?;
    let panes = PANES.lock().unwrap_or_else(|e| e.into_inner());
    let composer = latest(&panes, channel)?.composer;
    (composer.owner == Some(owner) && composer.main_window().is_some()).then_some(composer)
}

pub(super) fn access() -> Option<&'static Access> {
    ACCESS.get()
}

impl Access {
    /// # Safety
    /// The workspace is borrowed on the app thread. The caller has checked
    /// either the native focus selector or the mounted sidebar channel.
    pub(super) unsafe fn view(&self, workspace: *const u8, sidebar: bool) -> Option<u64> {
        // SAFETY: both accessors borrow their input. Native focus mode zero
        // passes the root itself and the thread pane passes the guarded field.
        unsafe {
            let read: Read = std::mem::transmute(self.root);
            let root = read(workspace);
            if root.is_null() || (sidebar && root.add(self.tag).read() == 2) {
                return None;
            }
            let handle: Read = std::mem::transmute(self.handle);
            let panel = if sidebar { root.add(self.panel) } else { root };
            let pane = handle(panel);
            (!pane.is_null()).then(|| pane.cast::<u64>().read_unaligned())
        }
    }
}

pub(super) unsafe fn drawn(app: usize, channel: u64, view: u64) -> Option<Owner> {
    // The header can finish mounting after the initial draw. The selected
    // channel and header are checked again by target, including during swaps.
    if channel != sidebar_chat::active() {
        return Some(Owner::Main);
    }
    let access = ACCESS.get()?;
    let workspace = open_channel::workspace_accessory_id();
    if workspace == 0 {
        return None;
    }
    // SAFETY: the app thread owns the live App. Lookup rejects leased or
    // released workspaces. Neither accessor performs an entity update.
    unsafe {
        let workspace = entity_state(FIELDS.get()?, app, workspace);
        if workspace.is_null() {
            return None;
        }
        (access.view(workspace, true) == Some(view)).then_some(Owner::Sidebar)
    }
}

// Both opening and mounting check the workspace's panel tag and pass a
// reference to the same field into the handle accessor. Mounting also passes
// its return value straight to GPUI alongside the ChatPaneView type name.
fn accessors(image: &Image, bounds: (usize, usize), require_update: bool) -> Option<Access> {
    let (start, end) = bounds;
    let mut root = None;
    let mut tag = None;
    let mut access = None;
    flow::walk(image, start, end, |ins, state| {
        if let Some(test) = state.test(ins)
            && test.rhs == Value::Constant(2)
            && let Some((offset, 1)) = loaded(test.lhs, Holder::Returned(root))
            && offset > 0
        {
            tag = Some(offset as usize);
        }
        if let Op::Call(Target::Direct(at)) = ins.op {
            if state.argument(0) == Value::Argument(0) {
                root = Some(at);
                tag = None;
            }
            if let (Some(root), Some(tag)) = (root, tag)
                && let Value::Offset {
                    from: Holder::Returned(Some(source)),
                    offset,
                } = state.argument(0)
                && root == source
                && offset > 0
                && (offset as usize) < tag
            {
                let candidate = Access {
                    root,
                    tag,
                    panel: offset as usize,
                    handle: at,
                };
                if !require_update {
                    return ControlFlow::Break(candidate);
                }
                access = Some(candidate);
            }
            if let Some(found) = access
                && state.argument(1) == Value::Returned(Some(found.handle))
                && let Value::Address(name) = state.argument(2)
                && state.argument(3) == Value::Constant(PANE_TYPE.len() as u64)
                && image.read(name, PANE_TYPE.len()) == Some(PANE_TYPE.as_bytes())
            {
                return ControlFlow::Break(found);
            }
        }
        ControlFlow::Continue(())
    })
}

pub(super) fn locate(image: &Image) -> Result<Access, String> {
    let path = b"chat/thread_pane.rs";
    let opens = image.functions_at_column(path, 37);
    let mounts = image.functions_at_column(path, 19);
    let ([open], [mount]) = (&opens[..], &mounts[..]) else {
        return Err("thread pane open or mount is ambiguous".into());
    };
    let access = accessors(image, *open, false).ok_or("missing workspace panel access")?;
    if accessors(image, *mount, true) != Some(access) {
        return Err("side pane handle does not match the mounted ChatPaneView".into());
    }
    for getter in [access.root, access.handle] {
        arguments::forwards(image, getter, 1).map_err(|err| err.describe("workspace panel getter"))?;
    }
    Ok(access)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    ACCESS
        .set(locate(image)?)
        .map_err(|_| "workspace panel getters already installed".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_ownership_requires_distinct_stable_channels() {
        assert_eq!(resolve(1, 1, 0, 1), Some(Owner::Main));
        assert_eq!(resolve(1, 1, 2, 2), Some(Owner::Sidebar));
        assert_eq!(resolve(1, 1, 2, 1), Some(Owner::Main));
        assert_eq!(resolve(2, 2, 1, 1), Some(Owner::Sidebar));
        for channel in [0, 1, 2, 3] {
            assert_eq!(resolve(0, 0, 2, channel), None);
            assert_eq!(resolve(2, 1, 2, channel), None);
            assert_eq!(resolve(2, 2, 2, channel), None);
        }
        assert_eq!(resolve(1, 1, 2, 3), None);
        assert_eq!(resolve(1, 1, 0, 2), None);
    }

    #[test]
    fn locates_sidebar_composer_entity_lookup() {
        use crate::utils::pins::{Offset, Pins};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let access = locate(&image).unwrap();
        let mut pins = Pins::open(&image, "composer_sidebar");
        pins.address("root", access.root);
        pins.address("handle", access.handle);
        pins.pin("tag_offset", Offset(access.tag));
        pins.pin("panel_offset", Offset(access.panel));
    }
}
