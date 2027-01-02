//! The Attach popup builds its own row vector, separate from text editing.
//! Both the upload and microphone listeners capture the native pane key.
//! Selection, hover and translated labels are not evidence of its owner.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use super::{
    Callees, Image, LiveMenu, MenuAction, RcMenuCallback, RcSubmenuCallback, Rows, SubmenuAction, extensions, targets,
    transform_menu_vec_with_context, unique_intersection,
};
use crate::plugin_api::composer;
use crate::utils::hook::replace_direct_call;

pub(super) const MENU: &str = "channel-attach";
const CLICK: &str = "equicord:context-menu-click";
static REVISION: AtomicU64 = AtomicU64::new(0);
static ROWS: OnceLock<Layout> = OnceLock::new();

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Subject {
    channel: u64,
    mount: usize,
    revision: u64,
}

impl Subject {
    fn from_view(view: u64) -> Option<Self> {
        let (channel, mount) = composer::attachment_menu(view)?;
        Some(Self {
            channel,
            mount,
            revision: REVISION.load(Ordering::Acquire),
        })
    }

    pub(super) fn context(self) -> extensions::LiveUiContext {
        extensions::LiveUiContext {
            channel_id: self.channel,
            guild_id: crate::api::state::channel_guild_id(self.channel).unwrap_or_default(),
            ..Default::default()
        }
    }

    pub(super) fn active(self) -> bool {
        self.revision == REVISION.load(Ordering::Acquire) && composer::attachment_menu_current(self.channel, self.mount)
    }

    pub(super) fn encode(self, data: serde_json::Value) -> serde_json::Value {
        serde_json::json!([self.channel, self.mount, self.revision, data])
    }
}

pub(crate) fn attachment_menu_changed() {
    REVISION.fetch_add(1, Ordering::Release);
}

pub(super) fn current(target: &str, captured: Option<Subject>, open: Option<Subject>) -> bool {
    captured == open && captured.map_or(target != MENU, Subject::active)
}

// The same label can be retained in two panes. A new opening must not
// change a callback still owned by an earlier native MenuEntry. Keep the
// same immortal Rc anchor as callback_for and lend one count per entry.
const ANCHOR: usize = 1 << 40;
const LIMIT: usize = super::MAX_INJECTED_ITEMS * super::MOST_LABELS_PER_ROW;
static ACTIONS: Pool<MenuAction> = Pool::new();
static SUBMENUS: Pool<SubmenuAction> = Pool::new();

struct Pool<T> {
    entries: Mutex<Vec<usize>>,
    action: std::marker::PhantomData<fn() -> T>,
}

impl<T> Pool<T> {
    const fn new() -> Self {
        Self {
            entries: Mutex::new(Vec::new()),
            action: std::marker::PhantomData,
        }
    }

    fn idle(ptr: usize) -> bool {
        // SAFETY: only lend populates this pool, with persistent boxes of
        // this callback type. Native Rc release and menu construction run
        // on the same UI thread. The anchor is the only non-native count.
        unsafe { (*(ptr as *const RcMenuCallback<T>)).strong == ANCHOR }
    }

    fn room_for(&self, required: usize) -> bool {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let needed = required.saturating_sub(LIMIT - entries.len());
        needed <= entries.len()
            && entries
                .iter()
                .copied()
                .filter(|&ptr| Self::idle(ptr))
                .take(needed)
                .count()
                == needed
    }

    fn lend(&self, action: T) -> Option<*const RcMenuCallback<T>> {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&ptr) = entries.iter().find(|&&ptr| Self::idle(ptr)) {
            let callback = ptr as *mut RcMenuCallback<T>;
            // SAFETY: idle established no retained native row borrows the callback.
            unsafe {
                (*callback).strong += 1;
                (*callback).action = action;
            }
            return Some(callback);
        }
        if entries.len() >= LIMIT {
            return None;
        }
        let ptr = Box::into_raw(Box::new(RcMenuCallback {
            strong: ANCHOR + 1,
            weak: 1,
            action,
        }));
        entries.push(ptr as usize);
        Some(ptr)
    }
}

pub(super) fn room_for(required: usize) -> bool {
    ACTIONS.room_for(required) && SUBMENUS.room_for(required)
}

pub(super) fn callback(owner: &str, id: &str, label: &str, value: Option<&str>) -> Option<*const RcMenuCallback> {
    let attachment = super::snapshotted_menu_context().1.attachment?;
    ACTIONS.lend(MenuAction {
        target: MENU.to_owned(),
        owner: owner.to_owned(),
        id: id.to_owned(),
        label: label.to_owned(),
        value: value.map(str::to_owned),
        attachment: Some(attachment),
    })
}

pub(super) fn submenu(owner: &str, id: &str, path: &str, depth: u8) -> Option<*const RcSubmenuCallback> {
    let attachment = super::snapshotted_menu_context().1.attachment?;
    SUBMENUS.lend(SubmenuAction {
        attachment: Some(attachment),
        target: MENU.to_owned(),
        owner: owner.to_owned(),
        id: id.to_owned(),
        path: path.to_owned(),
        depth,
    })
}

pub(crate) fn attachment_delivery(event: &str, data: String) -> Option<String> {
    deliver(event, data, Subject::active)
}

fn deliver(event: &str, data: String, active: impl FnOnce(Subject) -> bool) -> Option<String> {
    if event != CLICK || !data.starts_with('[') {
        return Some(data);
    }
    let (channel, mount, revision, payload): (u64, usize, u64, &serde_json::value::RawValue) =
        serde_json::from_str(&data).ok()?;
    active(Subject {
        channel,
        mount,
        revision,
    })
    .then(|| payload.get().to_owned())
}

struct Layout {
    site: usize,
    target: usize,
    callbacks: [usize; 2],
}

fn locate(image: &Image, item: usize, target: usize) -> Result<Layout, String> {
    let menu = unique_intersection(image, b"upload-file", b"record-voice-message")
        .ok_or("Attach menu builder missing or ambiguous")?;
    let mut sites = image
        .branches_of(menu, Callees::CALLS)
        .into_iter()
        .filter(|&(_, at)| at == target);
    let (site, _) = sites
        .next()
        .filter(|_| sites.next().is_none())
        .ok_or("Attach rows missing or ambiguous")?;
    let (upload, upgrade) = targets::pane_action(image, menu, item, b"CHAT_ATTACH_UPLOAD_A_FILE")
        .ok_or("upload row does not capture its pane")?;
    let (voice, other) = targets::pane_action(image, menu, item, b"RECORD_VOICE_MESSAGE")
        .ok_or("recorder row does not capture its pane")?;
    if upload == voice || upgrade != other {
        return Err("Attach rows do not agree on a pane lookup".into());
    }
    Ok(Layout {
        site,
        target,
        callbacks: [upload, voice],
    })
}

impl Layout {
    /// # Safety
    /// The caller borrows the builder's initialized vector of MenuEntry.
    unsafe fn view(&self, rows: Rows, stride: usize) -> Option<u64> {
        let rows = unsafe { rows.as_ref()? };
        if rows.ptr.is_null() || rows.len > rows.cap || rows.len > 128 || !(32..=super::ENTRY_LIMIT).contains(&stride) {
            return None;
        }
        let mut view = None;
        for index in 0..rows.len {
            // SAFETY: the live vector contains rows.len entries of this stride.
            let row = unsafe { rows.ptr.add(index * stride).cast::<usize>() };
            if unsafe { row.read_unaligned() } != 2 {
                continue;
            }
            // SAFETY: the two action words are the Rc and callback vtable.
            let [rc, table] = unsafe { row.add(2).cast::<[usize; 2]>().read_unaligned() };
            if !self.callbacks.contains(&table) {
                continue;
            }
            if !crate::utils::sys::is_plausible_ptr(rc) || !rc.is_multiple_of(align_of::<usize>()) {
                return None;
            }
            // SAFETY: pane_action verified the typed closure borrows its
            // leading WeakEntity. The full key follows the two Rc counts.
            let key = unsafe { (rc as *const u64).add(2).read() };
            if key == 0 || view.is_some_and(|previous| previous != key) {
                return None;
            }
            view = Some(key);
        }
        view
    }
}

extern "C-unwind" fn rows(entries: Rows) -> usize {
    let layout = ROWS.get().expect("Attach rows published before installation");
    let stride = super::ENTRY_STRIDE.load(Ordering::Relaxed);
    // SAFETY: the patched call passes the original menu vector to the same
    // one-argument constructor used by the text area menu.
    // Registered extensions and JS patches each add at most MAX_INJECTED_ITEMS.
    // Leave the whole original vector intact when either pool is under pressure.
    if room_for(2 * super::MAX_INJECTED_ITEMS)
        && let Some(subject) = unsafe { layout.view(entries, stride) }.and_then(Subject::from_view)
    {
        transform_menu_vec_with_context(entries, LiveMenu::Attach(subject));
    }
    // SAFETY: the original constructor still consumes the vector exactly once.
    let original: extern "C-unwind" fn(Rows) -> usize = unsafe { std::mem::transmute(layout.target) };
    original(entries)
}

pub(super) fn install(image: &Image, item: usize, target: usize) -> Result<usize, String> {
    let layout = locate(image, item, target)?;
    let site = layout.site;
    replace_direct_call(image, site, target, rows as *const () as usize, || {
        ROWS.set(layout).map_err(|_| "Attach rows already installed")
    })?;
    Ok(site)
}

#[cfg(test)]
mod tests {
    use super::super::{MenuEntry, RawVecMenuEntry, locate_builders, locate_rows_x86, locate_textarea};
    use super::*;
    use serde_json::json;

    #[test]
    fn attach_menu_matches_the_native_upload_and_recorder_pane() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let builder = locate_builders(&image)[0].1.clone().unwrap();
        let (grow, item, _) = locate_rows_x86(&image, builder).unwrap();
        let (_, rows) = locate_textarea(&image, grow).unwrap();
        let layout = locate(&image, item, rows).unwrap();
        assert!(locate(&image, item, 0).is_err());
        let mut pins = crate::utils::pins::Pins::open(&image, "menu_attach");
        pins.address("rows", layout.site);
        pins.address("upload", layout.callbacks[0]);
        pins.address("voice", layout.callbacks[1]);
    }

    #[test]
    fn attach_menu_requires_one_unambiguous_native_pane_key() {
        let layout = Layout {
            site: 0,
            target: 0,
            callbacks: [11, 22],
        };
        let row = |capture: &[u64; 3], table: usize| {
            let mut entry = MenuEntry([0; super::super::ENTRY_LIMIT]);
            entry.0[..8].copy_from_slice(&2u64.to_ne_bytes());
            entry.0[16..24].copy_from_slice(&capture.as_ptr().addr().to_ne_bytes());
            entry.0[24..32].copy_from_slice(&table.to_ne_bytes());
            entry
        };
        let main = [2, 1, (1 << 32) + 5];
        let side = [2, 1, (2 << 32) + 5];
        let find = |entries: &mut [MenuEntry]| {
            let mut rows = RawVecMenuEntry {
                cap: entries.len(),
                len: entries.len(),
                ptr: entries.as_mut_ptr().cast(),
            };
            // SAFETY: the fixtures retain the Rc counts and pane keys throughout the read.
            unsafe { layout.view(&mut rows, size_of::<MenuEntry>()) }
        };
        assert_eq!(find(&mut [row(&main, 9)]), None);
        assert_eq!(find(&mut [row(&main, 9), row(&side, 22)]), Some(side[2]));
        assert_eq!(find(&mut [row(&side, 11), row(&side, 22)]), Some(side[2]));
        assert_eq!(find(&mut [row(&main, 11), row(&side, 22)]), None);
    }

    #[test]
    fn attach_menu_full_callback_pool_keeps_native_rows_and_existing_actions() {
        use super::super::{LAST_MENU_CONTEXT, MenuDetails};
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let subject = Subject {
            channel: 100_000_000_000_000_228,
            mount: 1,
            revision: REVISION.load(Ordering::Acquire),
        };
        let details = MenuDetails {
            attachment: Some(subject),
            ..Default::default()
        };
        let previous = LAST_MENU_CONTEXT.lock().unwrap().replace((subject.context(), details));
        let held: Vec<_> = (0..LIMIT)
            .map(|i| callback("AttachPool", "pick", &i.to_string(), None).unwrap())
            .collect();
        assert!(!room_for(2 * super::super::MAX_INJECTED_ITEMS));
        assert!(!room_for(1));
        assert!(callback("AttachPool", "other", "Extra", None).is_none());
        // SAFETY: every count belongs to one fixture above. Return them as
        // Phoenix does when the corresponding native rows are released.
        unsafe {
            for (index, ptr) in held.iter().copied().enumerate() {
                assert_eq!((*ptr).action.label, index.to_string());
                (*ptr.cast_mut()).strong -= 1;
            }
        }
        assert!(room_for(LIMIT));
        let reused = callback("AttachPool", "other", "Extra", None).unwrap();
        assert_eq!(reused, held[0]);
        // SAFETY: the last fixture acquired this count.
        unsafe { (*reused.cast_mut()).strong -= 1 };
        *LAST_MENU_CONTEXT.lock().unwrap() = previous;
    }

    #[test]
    fn attach_menu_retained_labels_keep_their_own_pane_and_retire_with_the_patch_owner() {
        use super::super::{LAST_MENU_CONTEXT, MenuDetails, Opening, PATCH_OPENINGS, clear_owner};
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "AttachPatchFixture";
        let revision = REVISION.load(Ordering::Acquire);
        let channel = 100_000_000_000_000_227;
        let previous = LAST_MENU_CONTEXT.lock().unwrap().take();
        let capture = |mount| {
            let subject = Subject {
                channel,
                mount,
                revision,
            };
            let details = MenuDetails {
                attachment: Some(subject),
                ..Default::default()
            };
            *LAST_MENU_CONTEXT.lock().unwrap() = Some((subject.context(), details.clone()));
            (
                callback(owner, "pick", "Choose", None).unwrap(),
                submenu(owner, "pick", "", 0).unwrap(),
                details,
            )
        };
        let (first, first_menu, original) = capture(1);
        let (second, second_menu, reopened) = capture(2);
        assert_ne!(first, second);
        assert_ne!(first_menu, second_menu);
        assert!(!current(MENU, original.attachment, reopened.attachment));
        assert!(!current(MENU, None, None));
        assert!(current("message", None, None));
        // SAFETY: these callbacks were created and are still held by this
        // test. Return the borrowed counts as dropping both entries does.
        unsafe {
            assert!((*first).action.attachment == original.attachment);
            assert!((*second).action.attachment == reopened.attachment);
            assert!((*first_menu).action.attachment == original.attachment);
            assert!((*second_menu).action.attachment == reopened.attachment);
            (*first.cast_mut()).strong -= 1;
            (*second.cast_mut()).strong -= 1;
            (*first_menu.cast_mut()).strong -= 1;
            (*second_menu.cast_mut()).strong -= 1;
        }
        *LAST_MENU_CONTEXT.lock().unwrap() = previous;
        let opening = Opening {
            ctx: [channel, 0, 0, 0],
            details: reopened,
            seen: std::time::Instant::now(),
            answers: json!({"children":[[{"owner":owner}]]}),
        };
        let previous = PATCH_OPENINGS
            .lock()
            .unwrap()
            .replace([(MENU.to_owned(), opening)].into());
        clear_owner("UnrelatedFixture");
        assert_eq!(REVISION.load(Ordering::Acquire), revision);
        clear_owner(owner);
        assert_ne!(REVISION.load(Ordering::Acquire), revision);
        *PATCH_OPENINGS.lock().unwrap() = previous;
    }

    #[test]
    fn attach_menu_delivers_only_to_the_original_pane_and_registration() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let owner = "AttachFixture";
        let slot = "context_menu";
        let add = |target| extensions::register(owner, slot, target, "pick", json!({"label":"Pick"})).unwrap();
        add(MENU);
        let revision = REVISION.load(Ordering::Acquire);
        let original = Subject {
            channel: 100_000_000_000_000_123,
            mount: 22,
            revision,
        };
        let payload = serde_json::json!({"target":MENU,"owner":owner,"channelId":original.channel.to_string()});
        let encoded = original.encode(payload.clone()).to_string();
        add("message");
        assert_eq!(REVISION.load(Ordering::Acquire), revision);
        assert_eq!(
            deliver(CLICK, encoded.clone(), |s| s == original),
            Some(payload.to_string())
        );
        let reopened = Subject { mount: 23, ..original };
        assert!(deliver(CLICK, encoded.clone(), |s| s == reopened).is_none());
        assert_eq!(deliver(CLICK, "{}".into(), |_| panic!()).as_deref(), Some("{}"));
        add(MENU);
        assert_ne!(REVISION.load(Ordering::Acquire), revision);
        assert!(attachment_delivery(CLICK, encoded).is_none());
        extensions::clear_owner(owner);
    }
}
