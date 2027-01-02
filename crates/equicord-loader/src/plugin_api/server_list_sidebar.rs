//! A second navigation column for the live rail's expanded, nonempty
//! folders. The primary rail keeps the stock folder header and menu.
//! Phoenix builds the same retained guild tiles in the new column.

use std::cell::{Cell, RefCell};
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{Gpui, ITEM_TRAMP, Image, SLOT, folders, gpui};
use crate::api::state;
use crate::components::gpui::Div;
use crate::patches::{better_folders, custom_folder_icons};
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::Callees;
use crate::utils::ops::{Op, Target};
use crate::utils::{arguments, hook};

#[path = "server_list_gap.rs"]
mod gap;
#[path = "server_list_members.rs"]
mod members;

struct Layout {
    nav: usize,
    name: usize,
    lookup: usize,
    site: usize,
    expanded: usize,
    members: members::Builder,
    gap: gap::Gap,
}

static LAYOUT: OnceLock<Layout> = OnceLock::new();
static INSTALLED: AtomicBool = AtomicBool::new(false);

fn div_copy(image: &Image, method: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(method)?;
    flow::walk(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(copy)) = op.op
            && state.argument(0) == Value::Argument(0)
            && state.argument(1) == Value::Argument(1)
            && state.argument(2) == Value::Constant(size_of::<Div>() as u64)
        {
            return ControlFlow::Break(copy);
        }
        ControlFlow::Continue(())
    })
}

// Require the native navigation shell to start with Div::new and to pass
// its owned output through the same Div-sized move as the rail root.
fn navigation(image: &Image, render: usize) -> Option<(usize, usize, usize)> {
    let nav = super::entry(image, b"rail-nav", 1).ok()?;
    if !image.callees(render, Callees::CALLS).contains(&nav) {
        return None;
    }
    let basics = gpui::locate::basics(image).ok()?;
    let (start, end) = image.function_bounds(nav)?;
    let mut div = None;
    let name = flow::walk(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(target)) = op.op {
            if target == basics.div_new {
                div = Some(state.argument(0));
            } else if let Some(Value::Stack(source)) = div
                && state.argument(1) == Value::Stack(source)
                && let Value::Address(key) = state.argument(2)
                && image.read(key, 8) == Some(b"rail-nav")
                && state.argument(3) == Value::Constant(8)
            {
                return ControlFlow::Break(target);
            }
        }
        ControlFlow::Continue(())
    })?;
    arguments::forwards(image, name, 4).ok()?;
    let copy = div_copy(image, name)?;
    let (start, end) = image.function_bounds(render)?;
    flow::walk(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(target)) = op.op
            && state.argument(0) == Value::Argument(0)
            && matches!(state.argument(1), Value::Stack(_))
            && div_copy(image, target) == Some(copy)
        {
            return ControlFlow::Break((nav, name, basics.children));
        }
        ControlFlow::Continue(())
    })
}

fn visual_lookup(image: &Image, folder: usize, field: usize, toggle: usize) -> Option<(usize, usize, usize)> {
    let (start, end) = image.function_bounds(folder)?;
    let mut hits = Vec::new();
    flow::walk::<()>(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(target)) = op.op
            && let Value::Offset {
                from: Holder::Argument(1),
                offset,
            } = state.argument(0)
            && let Value::Stack(key) = state.argument(1)
            && state.pointee(Value::Stack(key))
                == (Value::Loaded {
                    from: Holder::Argument(3),
                    offset: field as i64,
                    size: 8,
                })
        {
            hits.push((op.at, target, offset));
        }
        ControlFlow::Continue(())
    });
    // The stock clicks both test the live model independently of the
    // visual result. Only the renderer's call may be redirected.
    let callers = image.callers(toggle);
    if callers.len() < 2 {
        return None;
    }
    hits.retain(|&(_, target, offset)| callers.iter().all(|&site| {
        let Some((start, end)) = image.function_bounds(site) else { return false };
        flow::walk(image, start, end, |op, state| {
            if op.at < site && op.op == Op::Call(Target::Direct(target))
                && matches!(state.argument(0), Value::Offset { from: Holder::Argument(_), offset: value } if value == offset)
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        }).is_some()
    }));
    let [(site, lookup, expanded)] = hits[..] else {
        return None;
    };
    arguments::forwards(image, lookup, 2).ok()?;
    Some((site, lookup, expanded.try_into().ok()?))
}

fn locate(image: &Image, guild: usize) -> Result<Layout, String> {
    let render = super::locate_rail_render(image)?;
    arguments::forwards(image, render, 4).map_err(|err| err.describe("folder rail root"))?;
    let (nav, name, children) = navigation(image, render).ok_or("unverified navigation Div")?;
    let item = super::entry(image, b"rail-home", super::ITEM_ARGUMENTS)?;
    let (folder, field) = custom_folder_icons::folder_layout(image)?;
    if !image.callees(item, Callees::CALLS).contains(&folder) {
        return Err("unverified rail folder".into());
    }
    let members = members::locate(image, folder, field, guild + 2 * size_of::<usize>(), children, name)?;
    let gap = gap::Gap::locate(image, folder, members.site, members.children).ok_or("unverified folder density")?;
    let toggle = better_folders::locate_better_folders(image)?.toggle_guild_folder;
    let (site, lookup, expanded) = visual_lookup(image, folder, field, toggle).ok_or("no visual expansion check")?;
    Ok(Layout {
        nav,
        name,
        lookup,
        site,
        expanded,
        members,
        gap,
    })
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let layout = locate(image, super::GUILD_FIELD.load(Ordering::Relaxed))?;
    hook::replace_direct_call(
        image,
        layout.site,
        layout.lookup,
        expanded as *const () as usize,
        || LAYOUT.set(layout).map_err(|_| "folder sidebar already prepared"),
    )?;
    LAYOUT.get().unwrap().members.install(image)?;
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}

pub(super) fn ready() -> bool {
    INSTALLED.load(Ordering::Acquire)
        && super::FITS_BEFORE_LAYOUT.load(Ordering::Acquire)
        && ITEM_TRAMP.load(Ordering::Acquire) != 0
        && gpui::is_ready()
}

fn enabled() -> bool {
    let [owners] = extensions::visible_matching([SLOT], |entry| {
        entry.meta["position"] == "folderSidebar" && entry.meta["disabled"] != true
    });
    !owners.is_empty()
}

#[derive(Default)]
struct Mounted {
    view: u64,
    account: u64,
    rows: Vec<u64>,
}

impl Mounted {
    fn compact(&self, view: u64, account: u64, id: u64) -> bool {
        view != 0 && view == self.view && account == self.account && self.rows.contains(&id)
    }
}

thread_local! {
    static MOUNTED: RefCell<Mounted> = RefCell::default();
    static PRIMARY: Cell<u64> = const { Cell::new(0) };
}

pub(super) struct Primary(u64);

impl Drop for Primary {
    fn drop(&mut self) {
        PRIMARY.set(self.0);
    }
}

pub(super) unsafe fn primary(cx: usize) -> Option<Primary> {
    if cx == 0 || MOUNTED.with_borrow(|mounted| mounted.rows.is_empty()) {
        return None;
    }
    // SAFETY: the stock item adapter supplies the rail's Context, starting
    // with the App followed by the WeakEntity, as in actions::remember.
    let view = unsafe { (cx as *const u64).add(1).read() };
    Some(Primary(PRIMARY.replace(view)))
}

type Contains = extern "C-unwind" fn(usize, *const u64) -> u8;

impl Layout {
    fn contains(&self, set: usize, id: *const u64) -> u8 {
        // SAFETY: visual_lookup verifies both arguments against the stock
        // toggle handlers. The set and ID are borrowed only for this call.
        let contains: Contains = unsafe { std::mem::transmute(self.lookup) };
        contains(set, id)
    }

    fn shell(&self) -> Div {
        const ID: &str = "equicord-folder-sidebar";
        let mut nav = std::mem::MaybeUninit::<Div>::uninit();
        let mut named = std::mem::MaybeUninit::<Div>::uninit();
        // SAFETY: navigation verifies the empty native rail and its owned
        // Div::id conversion. The setter replaces and drops the old name.
        let shell = unsafe {
            let build: extern "C-unwind" fn(*mut Div) -> *mut Div = std::mem::transmute(self.nav);
            let name: extern "C-unwind" fn(*mut Div, *mut Div, *const u8, usize) -> *mut Div =
                std::mem::transmute(self.name);
            build(nav.as_mut_ptr());
            name(named.as_mut_ptr(), nav.as_mut_ptr(), ID.as_ptr(), ID.len());
            named.assume_init()
        };
        // The named native element owns its scroll state. Nothing is kept
        // in the plugin modal scroll registry when this column goes away.
        Gpui.style(shell, |style| {
            style.flex_shrink(0.0);
            style.px::<1>(style.layout.min_size + 8, 0.0);
            style.put(style.layout.overflow, [2u8, 3u8]);
        })
    }
}

fn compact(view: u64, id: u64) -> bool {
    MOUNTED.with_borrow(|mounted| mounted.compact(view, state::account_generation(), id))
}

extern "C-unwind" fn expanded(set: usize, id: *const u64) -> u8 {
    let open = LAYOUT.get().unwrap().contains(set, id);
    let view = PRIMARY.get();
    if open == 0 || view == 0 {
        return open;
    }
    // SAFETY: the replaced call borrows the ID from the checked folder record.
    let id = unsafe { id.read() };
    if compact(view, id) {
        return 0;
    }
    open
}

pub(super) unsafe fn render(out: *mut u8, rail: usize, window: usize, cx: usize, account: u64) {
    if !INSTALLED.load(Ordering::Acquire) {
        return;
    }
    MOUNTED.with_borrow_mut(|mounted| *mounted = Mounted::default());
    if out.is_null() || rail == 0 || window == 0 || cx == 0 || !ready() || !enabled() {
        return;
    }
    // SAFETY: this is the same verified Context as actions::remember.
    let view = unsafe { (cx as *const u64).add(1).read() };
    if view == 0 || state::account_generation() != account {
        return;
    }
    let layout = LAYOUT.get().unwrap();
    // SAFETY: capture checked these slots and the rail still owns their
    // Arcs. No member pointer is retained beyond this render.
    let folders = unsafe { folders::sidebar_rows(rail, |id| layout.contains(rail + layout.expanded, &id) != 0) };
    if folders.is_empty() {
        return;
    }
    let _secondary = Primary(PRIMARY.replace(0));
    let mut rows = Vec::with_capacity(folders.len());
    let Some(gap) = layout.gap.current() else { return };
    let mut lane = Gpui.gap(Gpui.flex_col(Gpui.flex(layout.shell())), gap);
    for folder in folders {
        // SAFETY: the collector only borrows the live model and iterator.
        lane = unsafe { layout.members.append(lane, rail, cx, folder.id, &folder.members) };
        rows.push(folder.id);
    }
    // SAFETY: render initialized exactly one owned Div. Move it once into
    // the new parent and write the same return type back to the caller.
    unsafe {
        let out = out.cast::<Div>();
        let pair = Gpui.style(Gpui.flex(Gpui.div()), |style| style.flex_shrink(0.0));
        out.write(Gpui.child(Gpui.child(pair, out.read()), lane));
    }
    MOUNTED.with_borrow_mut(|mounted| *mounted = Mounted { view, account, rows });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};
    use serde_json::json;

    #[test]
    fn folder_sidebar_verifies_visual_lookup_and_owned_navigation() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let guild = super::super::guild_tile(&image).unwrap().1;
        let layout = locate(&image, guild).unwrap();
        let (folder, field) = custom_folder_icons::folder_layout(&image).unwrap();
        let toggle = better_folders::locate_better_folders(&image)
            .unwrap()
            .toggle_guild_folder;
        assert!(visual_lookup(&image, folder, field + size_of::<usize>(), toggle).is_none());
        assert!(navigation(&image, folder).is_none());
        let mut pins = Pins::open(&image, "folder_sidebar");
        pins.address("nav", layout.nav);
        pins.address("name", layout.name);
        pins.address("lookup", layout.lookup);
        pins.address("visual_call", layout.site);
        pins.pin("expanded_offset", Offset(layout.expanded));
        pins.address("collect", layout.members.collect);
        pins.address("collect_call", layout.members.site);
        pins.address("children", layout.members.children);
        pins.address("density", layout.gap.density);
        pins.address("scale", layout.gap.scale);
    }

    #[test]
    fn folder_sidebar_membership_is_scoped_to_the_rendering_view_and_account() {
        let id = (-5i64) as u64;
        let mounted = Mounted {
            view: 12,
            account: 3,
            rows: vec![id, 77],
        };
        assert!(mounted.compact(12, 3, id));
        assert!(mounted.compact(12, 3, 77));
        assert!(!mounted.compact(0, 3, id));
        assert!(!mounted.compact(13, 3, id));
        assert!(!mounted.compact(12, 4, id));
        assert!(!mounted.compact(12, 3, 5));
        assert!(!Mounted::default().compact(12, 3, id));
    }

    #[test]
    fn folder_sidebar_owners_share_one_lane_and_dispose_independently() {
        let _home = crate::api::settings_model::tests::Home::new("folder-sidebar-owners");
        assert!(!enabled());
        for owner in ["First", "Second"] {
            extensions::register(owner, SLOT, "", "lane", json!({"position":"folderSidebar"})).unwrap();
        }
        assert!(enabled());
        assert!(
            super::super::Position::ALL
                .into_iter()
                .all(|position| super::super::placed(position).is_empty())
        );
        extensions::clear_owner("First");
        assert!(enabled());
        extensions::set_hidden(SLOT, "Second", "lane", true);
        assert!(!enabled());
        extensions::set_hidden(SLOT, "Second", "lane", false);
        assert!(enabled());
        assert!(extensions::update("Second", SLOT, "", "lane", json!({"disabled":true})));
        assert!(!enabled());
        assert!(extensions::update(
            "Second",
            SLOT,
            "",
            "lane",
            json!({"disabled":false})
        ));
        assert!(enabled());
        extensions::clear_owner("Second");
        assert!(!enabled());
    }
}
