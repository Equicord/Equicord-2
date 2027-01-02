//! A click can propose one change. JS runs off the UI thread. On return,
//! recheck the live draft and each widget before leasing the chosen field.

use std::cell::Cell;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use crate::api::SharedString;
use crate::components::gpui::entity;
use crate::patches::open_channel;

use super::{Action, MAX_BYTES, Panel, Text, capture, extensions, gateway, notifications, resolve, rest, stage, state};
use super::{Arc, AtomicUsize, Hook, Image, OnceLock, Ordering, Weak, is_plausible_ptr};

type Handle = [u64; 4];
type Handles = [Handle; 3];
static OPS: OnceLock<stage::Targets> = OnceLock::new();
static GROUP: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    // Non-owning generation IDs. Only the matching Bio Context can use them.
    static FIELDS: Cell<Option<(u64, Handles)>> = const { Cell::new(None) };
}

pub(super) fn install(image: &Image, draft: &super::locate::Targets) -> Result<(), String> {
    let ops = stage::locate(image, draft)?;
    if open_channel::update_entity() != Some(ops.update) || !entity::ready() || !notifications::app_tasks_available() {
        return Err("profile entity updates unavailable".into());
    }
    // SAFETY: both layouts pass a group of three typed fields and a locale.
    unsafe { Hook::install(ops.group, group as *const () as usize, &GROUP) }?;
    let _ = OPS.set(ops);
    Ok(())
}

pub(crate) fn available() -> bool {
    OPS.get().is_some()
}

extern "C-unwind" fn group(fields: *const Handles, locale: usize) {
    // SAFETY: Hook publishes the group setter trampoline before patching its entry.
    let original: extern "C-unwind" fn(*const Handles, usize) =
        unsafe { std::mem::transmute(GROUP.load(Ordering::Acquire)) };
    let handles = (available() && extensions::has_visible_slot(super::SLOT)).then(|| {
        // SAFETY: sync and handles agree on the first three Entity members.
        // No string, Rc or owned locale is copied.
        (state::account_generation(), unsafe { fields.read() })
    });
    FIELDS.set(handles);
    original(fields, locale);
}

pub(super) struct Scope {
    app: usize,
    handles: Handles,
    click: AtomicUsize,
}

impl Scope {
    fn new(app: usize, bio: Handle, handles: Handles, ids: [[u64; 2]; 3]) -> Option<Self> {
        if !is_plausible_ptr(app)
            || handles[2] != bio
            || !is_plausible_ptr(bio[1] as usize)
            || handles.iter().enumerate().any(|(index, handle)| {
                handle[0] == 0
                    || handle[1] != bio[1]
                    || handle[2..] != ids[index]
                    || handles[..index].iter().any(|prior| prior[0] == handle[0])
            })
        {
            return None;
        }
        Some(Self {
            app,
            handles,
            click: AtomicUsize::new(0),
        })
    }

    // SAFETY: cx is the BioField Context borrowed by the active renderer.
    pub(super) unsafe fn capture(cx: usize, account: u64) -> Option<Self> {
        let (epoch, fields) = FIELDS.get()?;
        if epoch != account || !is_plausible_ptr(cx) {
            return None;
        }
        // SAFETY: GPUI passes its App followed by the WeakEntity to this renderer.
        let [app, bio @ ..] = unsafe { (cx as *const [u64; 5]).read() };
        Self::new(app as usize, bio, fields, OPS.get()?.ids)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Name,
    Pronouns,
    Bio,
}

impl Field {
    pub(super) fn parse(name: &str) -> Option<Self> {
        match name {
            "displayName" => Some(Self::Name),
            "pronouns" => Some(Self::Pronouns),
            "bio" => Some(Self::Bio),
            _ => None,
        }
    }

    fn accepts(self, text: &str, bio_limit: usize) -> bool {
        // These are the pe-name and pe-pronouns input limits. Bio uses
        // the account's current limit. The editor counts UTF-16 units.
        let limit = match self {
            Self::Name => 32,
            Self::Pronouns => 40,
            Self::Bio => bio_limit,
        };
        limit != 0
            && text.len() <= MAX_BYTES
            && text.encode_utf16().count() <= limit
            && text.trim() == text
            && text.chars().all(|c| match c {
                '\n' | '\u{2028}' | '\u{2029}' => self == Self::Bio,
                _ => !c.is_control(),
            })
    }
}

pub(super) struct Ticket {
    panel: Weak<Panel>,
    pub field: Field,
    click: usize,
    at: Instant,
}

impl Ticket {
    pub(super) fn new(panel: &Arc<Panel>, field: Field) -> Option<Self> {
        let scope = panel.scope.as_ref()?;
        Some(Self {
            panel: Arc::downgrade(panel),
            field,
            click: scope.click.fetch_add(1, Ordering::AcqRel).wrapping_add(1),
            at: Instant::now(),
        })
    }

    pub(super) fn current(&self) -> bool {
        self.at.elapsed() < Duration::from_secs(2)
            && self.panel.upgrade().is_some_and(|panel| {
                panel
                    .scope
                    .as_ref()
                    .is_some_and(|scope| scope.click.load(Ordering::Acquire) == self.click)
            })
    }

    fn proposal(&self, raw: &str, previous: &Text) -> Option<String> {
        // JSON strings distinguish a deliberate clear from cancellation
        // and reject malformed Unicode from the JS host.
        if raw.is_empty() || raw.len() > 6 * MAX_BYTES + 2 || !self.current() {
            return None;
        }
        let text: String = serde_json::from_str(raw).ok()?;
        (text != previous[self.field as usize] && self.field.accepts(&text, MAX_BYTES)).then_some(text)
    }
}

impl Action {
    pub(crate) fn finish(self, raw: &str) {
        let Some(ticket) = &self.ticket else { return };
        let Some(text) = ticket.proposal(raw, &self.text) else {
            return;
        };
        if self.current()
            && notifications::run_on_app(move |app| {
                if let Some(ops) = OPS.get() {
                    ops.apply(app, &self, &text);
                }
            })
        {
            notifications::wake();
        }
    }
}

// Native callbacks take an Option<String> by move and return another.
// The consumed input and an absent output both use the same niche.
struct Buffer([usize; 3]);

#[repr(C)]
struct Arguments {
    input: *mut [usize; 3],
    handle: *const Handle,
    output: *mut [usize; 3],
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let [cap, ptr, _] = self.0;
        if cap != 0 && cap != usize::MAX {
            // SAFETY: only a live Phoenix allocation can remain here.
            unsafe { gateway::free(ptr, cap) };
        }
    }
}

// SAFETY: the descriptor borrows a Phoenix String until comparison ends.
unsafe fn matches_text([cap, ptr, len]: [usize; 3], expected: &str) -> bool {
    if len != expected.len() || len > MAX_BYTES || cap < len || cap > isize::MAX as usize {
        return false;
    }
    // SAFETY: the owner keeps this buffer live and the length is bounded.
    len == 0
        || (is_plausible_ptr(ptr & !7)
            && unsafe { std::slice::from_raw_parts(ptr as *const u8, len) } == expected.as_bytes())
}

// SAFETY: the live Draft owns this Rc<RefCell<[String; 3]>>. Check its
// strong count and borrow flag before looking at the three working values.
unsafe fn working_matches(values: usize, expected: &Text) -> bool {
    if !is_plausible_ptr(values) || unsafe { *(values as *const usize) == 0 || *((values + 16) as *const isize) != 0 } {
        return false;
    }
    // SAFETY: no re-entry or allocation while comparing this UI-thread model.
    let strings = unsafe { &*((values + size_of::<[usize; 3]>()) as *const super::Native) };
    strings
        .iter()
        .zip(expected)
        .all(|(&words, text)| unsafe { matches_text(words, text) })
}

impl stage::Targets {
    // SAFETY: bio is a live, generation-checked BioField in app. This
    // only reads the two nested entities, without cycling the event loop.
    unsafe fn bio_matches(&self, app: *mut c_void, bio: *const u8, expected: &str) -> bool {
        // SAFETY: the Option's tag is initialized even without a nested field.
        let state = unsafe { bio.add(self.field) };
        if unsafe { state.cast::<u32>().read() } != 0 {
            // SAFETY: both IDs come from typed members verified in editor_id.
            let input_ready = unsafe {
                entity::inspect(app, state.cast::<u64>().read(), |field| {
                    entity::available(app, field.add(self.input).cast::<u64>().read())
                })
            };
            if !input_ready {
                return false;
            }
        }
        // SAFETY: called by the three-field getter with this exact signature.
        let read: extern "C-unwind" fn(*mut [usize; 3], *const u8, *mut c_void) -> *mut [usize; 3] =
            unsafe { std::mem::transmute(self.nested) };
        let mut out = Buffer([0, 1, 0]);
        read(&mut out.0, bio, app);
        // SAFETY: out owns the returned String until the comparison finishes.
        unsafe { matches_text(out.0, expected) }
    }

    // SAFETY: the field and both of its Rc allocations remain borrowed
    // only for this synchronous check. No reference escapes to the worker.
    unsafe fn writable(&self, view: *const u8, draft: usize, action: &Action, field: Field, text: &str) -> bool {
        let Some(layout) = super::NATIVE.get() else {
            return false;
        };
        // SAFETY: every field passes its Weak to the same pending setter.
        if unsafe { view.add(layout.weak).cast::<usize>().read() } != draft
            // SAFETY: each field retains a Weak. Check that its strong
            // owner and client are still live before reading any contents.
            || unsafe {
                *(draft as *const usize) == 0 || *((draft + 16) as *const isize) != 0
                    || *((draft + layout.client) as *const usize) != rest::core()
            }
        {
            return false;
        }
        // SAFETY: draft is live and its descriptor retains the working text.
        if !unsafe { working_matches(*((draft + self.working) as *const usize), &action.text) } {
            return false;
        }
        if field == Field::Name
            && let Some(guild) = action.guild
        {
            // SAFETY: nickname restriction receives NameField and the server target.
            let disabled: extern "C-unwind" fn(*const u8, u64, u64) -> bool =
                unsafe { std::mem::transmute(self.permission) };
            if disabled(view, 1, guild) {
                return false;
            }
        }
        let client = rest::core();
        if client == 0 {
            return false;
        }
        // SAFETY: permission and Bio use the same signed-in client as the live draft.
        let limit: extern "C-unwind" fn(*const usize) -> usize = unsafe { std::mem::transmute(self.limit) };
        field.accepts(text, if field == Field::Bio { limit(&client) } else { 0 })
    }

    fn apply(&self, app: *mut c_void, action: &Action, text: &str) {
        let Some(ticket) = &action.ticket else { return };
        let Some(panel) = ticket.panel.upgrade() else { return };
        let Some(scope) = &panel.scope else { return };
        if scope.app != app.addr()
            || !notifications::card::focused()
            || !action.current()
            || resolve(action.account.0, action.guild, &panel.original).as_ref() != Some(&action.text)
        {
            return;
        }
        let Some(layout) = super::NATIVE.get() else { return };
        let mut draft = 0;
        // SAFETY: the Bio view identified all three typed handles. The
        // generation lookup refuses retired fields and existing leases.
        let current = unsafe {
            entity::inspect(app, scope.handles[2][0], |bio| {
                let Some(live) = capture(bio as usize) else {
                    return false;
                };
                draft = bio.add(layout.weak).cast::<usize>().read();
                live.account == action.account
                    && live.guild == action.guild
                    && live.original == panel.original
                    && self.bio_matches(app, bio, &action.text[2])
            }) && (0..2).all(|i| {
                entity::inspect(app, scope.handles[i][0], |view| {
                    view.add(layout.weak).cast::<usize>().read() == draft
                        && SharedString::bytes_at(view.add(self.text), MAX_BYTES).ok()
                            == Some(action.text[i].as_bytes())
                })
            })
        };
        if !current {
            return;
        }
        let index = ticket.field as usize;
        let handle = scope.handles[index];
        // SAFETY: reserve the complete native buffer before any change.
        let mut input = Buffer(if text.is_empty() {
            [0, 1, 0]
        } else {
            let Some(string) = (unsafe { gateway::alloc_phoenix_string(text) }) else {
                return;
            };
            string
        });
        let mut output = Buffer([usize::MAX, 0, 0]);
        open_channel::update_erased(app, handle, stage::TYPES[index], |view, vtable, app| {
            // SAFETY: app has granted this single synchronous typed lease.
            if !unsafe { self.writable(view.cast(), draft, action, ticket.field, text) }
                || Arc::strong_count(&panel) == 1
                || !action.current()
                || !notifications::card::focused()
            {
                return;
            }
            // SAFETY: same field, index and borrowed str as the three native
            // edit handlers. The display callback consumes its own copy and
            // notifies the existing GPUI input. Neither operation saves.
            unsafe {
                let pending: extern "C-unwind" fn(*mut c_void, usize, *const u8, usize) =
                    std::mem::transmute(self.pending);
                let show: extern "C-unwind" fn(*mut Arguments, *mut c_void, *const c_void, *mut c_void) =
                    std::mem::transmute(self.callbacks[index]);
                let mut data = Arguments {
                    input: &raw mut input.0,
                    handle: &handle,
                    output: &raw mut output.0,
                };
                pending(view, index, text.as_ptr(), text.len());
                show(&mut data, view, vtable, app);
            }
        });
    }
}

#[cfg(all(test, feature = "quickjs"))]
pub(crate) fn test_stage(owner: &str, id: &str, text: Text) -> Arc<Panel> {
    let (instance, field) = extensions::with_visible_meta(super::SLOT, owner, id, |meta| {
        Some((
            meta["instance"].as_str()?.to_owned(),
            Field::parse(meta["field"].as_str()?)?,
        ))
    })
    .unwrap();
    let panel = Arc::new(Panel {
        account: state::profile_session(None).unwrap(),
        guild: None,
        original: text,
        scope: Some(Scope {
            app: 0,
            handles: [[0; 4]; 3],
            click: AtomicUsize::new(0),
        }),
    });
    let button = super::Button {
        panel: Arc::clone(&panel),
        key: (owner.into(), id.into(), instance),
        field: Some(field),
    };
    let action = button.action(|_, _, original| Some(original.clone())).unwrap();
    crate::bridge::dispatch_profile_draft(action);
    panel
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDS: [[u64; 2]; 3] = [[1, 0], [2, 0], [3, 0]];

    fn handles() -> Handles {
        let map = (&raw const OPS).addr() as u64;
        [[1, map, 1, 0], [2, map, 2, 0], [3, map, 3, 0]]
    }

    #[test]
    fn profile_stage_rejects_stale_repeated_and_cross_app_handles() {
        let all = handles();
        let app = (&raw const GROUP).addr();
        let mut bio = all[2];
        assert!(Scope::new(app, bio, all, IDS).is_some());
        assert!(Scope::new(0, bio, all, IDS).is_none());
        for at in 0..4 {
            bio[at] ^= 1;
            assert!(Scope::new(app, bio, all, IDS).is_none());
            bio[at] ^= 1;
        }
        for at in 0..3 {
            let mut changed = all;
            changed[0][at] = if at == 1 { 0 } else { all[1][at] };
            assert!(Scope::new(app, bio, changed, IDS).is_none());
        }
    }

    #[test]
    fn profile_stage_requires_every_working_field_to_match_before_the_single_write() {
        let expected = ["A".to_owned(), String::new(), "🌱".into()];
        let [name, pronouns, bio] = expected.each_ref().map(|s| [s.len(), s.as_ptr() as usize, s.len()]);
        let mut values = [[1usize, 1, 0], name, pronouns, bio];
        let matches = |words: &[[usize; 3]; 4]| {
            // SAFETY: the test owns each valid string and the entire Rc/RefCell header.
            unsafe { working_matches(words.as_ptr() as usize, &expected) }
        };
        assert!(matches(&values));
        for index in 1..4 {
            let mut stale = values;
            stale[index] = [1, b"x".as_ptr() as usize, 1];
            assert!(!matches(&stale));
        }
        values[0][2] = 1;
        assert!(!matches(&values));
        values[0] = [0, 1, 0];
        assert!(!matches(&values));
        values[0][0] = 1;
        values[2][0] = usize::MAX;
        assert!(!matches(&values));
        values[2] = pronouns;
        values[3][0] = 1;
        assert!(!matches(&values));
    }

    #[test]
    fn profile_stage_validates_the_selected_input_in_utf16_units() {
        assert!(Field::Name.accepts(&"🌱".repeat(16), 0));
        assert!(!Field::Name.accepts(&"🌱".repeat(17), 0));
        assert!(Field::Pronouns.accepts(&"🌱".repeat(20), 0));
        assert!(!Field::Pronouns.accepts(&"🌱".repeat(21), 0));
        assert!(Field::Bio.accepts("🌱\n🌱", 5));
        assert!(!Field::Bio.accepts("🌱\n🌱", 4));
        assert!(!Field::Name.accepts("a\nb", 0));
        assert!(!Field::Pronouns.accepts("a\u{2028}b", 0));
        for field in [Field::Name, Field::Pronouns, Field::Bio] {
            assert!(field.accepts("", 1));
            for bad in [" a", "a ", "a\0b", "a\rb", "a\tb"] {
                assert!(!field.accepts(bad, 200));
            }
        }
        assert!(!Field::Bio.accepts("", 0));
        assert!(!Field::Bio.accepts(&"a".repeat(MAX_BYTES + 1), usize::MAX));
    }

    #[test]
    fn profile_stage_cancels_expired_superseded_and_unmounted_edits() {
        let all = handles();
        let panel = Arc::new(Panel {
            account: (1, 2),
            guild: None,
            original: ["A".into(), String::new(), "B".into()],
            scope: Scope::new((&raw const GROUP).addr(), all[2], all, IDS),
        });
        let ticket = Ticket::new(&panel, Field::Name).unwrap();
        for bad in ["", "null", "true", "1", "[]", "{}", r#""\uD800""#, r#""A""#] {
            assert!(ticket.proposal(bad, &panel.original).is_none());
        }
        assert_eq!(ticket.proposal(r#""""#, &panel.original).as_deref(), Some(""));
        assert_eq!(ticket.proposal(r#""🌱""#, &panel.original).as_deref(), Some("🌱"));
        let mut next = Ticket::new(&panel, Field::Pronouns).unwrap();
        assert!(!ticket.current());
        next.at -= Duration::from_secs(3);
        assert!(!next.current());
        let edit = Ticket::new(&panel, Field::Bio).unwrap();
        drop(panel);
        assert!(!edit.current());
    }
}
