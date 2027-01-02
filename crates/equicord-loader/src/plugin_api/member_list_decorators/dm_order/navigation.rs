//! Preserve Phoenix's fixed Home destinations, direction, wrap and dispatch.
//! The DM keybind collector borrows the channel slice and copies each ID
//! into its own destination vector before returning to the workspace.

use std::sync::Arc;

use iced_x86::{Code, Register};

use super::super::navigation::{code, keybinds};
use super::sections::Purpose;
use super::{Orders, Projection};
use crate::utils::arguments;
use crate::utils::image::{Callees, Image};

// A key can arrive between selection and the next DM list render. Do not
// replace the rendered projection that selection_changed still compares.
pub(super) fn traversal(orders: &Orders, native: &[u64], selected: u64) -> Option<Arc<Projection>> {
    if orders.owners.is_empty() {
        return None;
    }
    Some(
        orders
            .cached_for(native, selected)
            .filter(|rows| !rows.keyboard_differs)
            .unwrap_or_else(|| Arc::new(Projection::build(native, &orders.owners, selected, Purpose::Keyboard))),
    )
}

// A channel destination is the second variant. Its tag is followed by a
// copied u64 ID at the next word, with two destination words per input ID.
fn copies_ids(image: &Image, fill: usize) -> bool {
    code(image, fill).is_some_and(|ops| {
        ops.windows(3).any(|triple| {
            let [load, tag, store] = triple else { return false };
            load.code() == Code::Mov_r64_rm64
                && load.memory_index() != Register::None
                && load.memory_index_scale() == 1
                && tag.code() == Code::Mov_rm8_imm8
                && tag.immediate8() == 1
                && store.code() == Code::Mov_rm64_r64
                && store.op1_register() == load.op0_register()
                && store.memory_base() == tag.memory_base()
                && store.memory_index() == load.memory_index()
                && store.memory_index() == tag.memory_index()
                && store.memory_index_scale() == 2
                && tag.memory_index_scale() == 2
                && tag.memory_displacement64().wrapping_add(8) == store.memory_displacement64()
        })
    })
}

pub(super) fn locate(image: &Image, selector: usize) -> Option<(usize, usize)> {
    let handler = keybinds(image)?.dm;
    let calls = image.branches_of(handler, Callees::CALLS);
    let [pair] = calls
        .windows(2)
        .filter(|pair| pair[0].1 == selector)
        .collect::<Vec<_>>()[..]
    else {
        return None;
    };
    let (site, collect) = pair[1];
    if image.only_caller(collect)? != site {
        return None;
    }
    arguments::forwards(image, collect, 5).ok()?;
    // The two scalar returns of DmListOrder must be args 4 and 5.
    let body = code(image, handler)?;
    let mut setup = body
        .iter()
        .filter(|op| (pair[0].0 + 1..site).contains(&(op.ip() as usize)));
    if !setup.clone().any(|op| {
        op.code() == Code::Mov_rm64_r64 && op.op0_register() == Register::R9 && op.op1_register() == Register::RAX
    }) || !setup.any(|op| {
        op.code() == Code::Mov_rm64_r64
            && op.memory_base() == Register::RSP
            && op.memory_displacement64() == 4 * 8
            && op.op1_register() == Register::RDX
    }) {
        return None;
    }
    // The collector builds a range of borrowed IDs, then the owned vector.
    let ops = code(image, collect)?;
    let range = ops
        .iter()
        .position(|op| op.code() == Code::Lea_r64_m && op.memory_index_scale() == 8)?;
    let build = ops[range..].iter().find(|op| op.is_call_near())?.near_branch_target() as usize;
    image
        .callees(build, Callees::CALLS)
        .into_iter()
        .any(|fill| image.only_caller(fill).is_some() && copies_ids(image, fill))
        .then_some((site, collect))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn install(image: &Image, selector: usize) -> Result<(), String> {
    use std::sync::OnceLock;

    type Collect = extern "C-unwind" fn(*mut u8, usize, usize, *const u64, usize) -> *mut u8;
    static ORIGINAL: OnceLock<Collect> = OnceLock::new();

    extern "C-unwind" fn collect(out: *mut u8, start: usize, end: usize, ids: *const u64, len: usize) -> *mut u8 {
        let original = ORIGINAL.get().unwrap();
        if !super::active() || ids.is_null() || !ids.is_aligned() || len > isize::MAX as usize / size_of::<u64>() {
            return original(out, start, end, ids, len);
        }
        // SAFETY: locate verifies that this is DmListOrder's live slice.
        let native = unsafe { std::slice::from_raw_parts(ids, len) };
        let rows = traversal(&super::orders(), native, super::selected());
        let Some(rows) = rows else {
            return original(out, start, end, ids, len);
        };
        // The Arc outlives the synchronous copy, including any nested call.
        original(out, start, end, rows.ids.as_ptr(), rows.ids.len())
    }

    let (site, target) = locate(image, selector).ok_or("DM keyboard collector unavailable")?;
    crate::utils::hook::replace_direct_call(image, site, target, collect as *const () as usize, || {
        // SAFETY: locate checks the unique collector, its ABI and owned result.
        ORIGINAL
            .set(unsafe { std::mem::transmute::<usize, Collect>(target) })
            .map_err(|_| "DM navigation already installed")
    })
}

#[test]
fn dm_keyboard_navigation_keeps_only_visible_ids_and_preserves_the_last_draw() {
    use super::Order;
    use serde_json::json;

    let mut orders = Orders::default();
    let a = 123456789012345671_u64;
    let b = a + (1 << 32);
    let c = a + 2;
    let d = a + 3;
    let native = [a, b, c, d];
    assert!(traversal(&orders, &native, a).is_none());
    let order = Order::parse(&json!({
        "pinned": [d.to_string()],
        "sections": [{
            "id":"group", "label":"Pinned", "channels":[b.to_string(), c.to_string()],
            "collapsed": true, "keepSelected": true
        }]
    }))
    .unwrap();
    orders.set("Pins", order);
    let hidden = Order::parse(&json!({"hidden":[c.to_string()]})).unwrap();
    orders.set("Hide", hidden);
    let rendered = orders.project_for(&native, b);
    let keys = traversal(&orders, &native, b).unwrap();
    assert!(Arc::ptr_eq(&keys, &rendered));
    assert_eq!(keys.ids, [d, b, a]);
    assert_eq!(traversal(&orders, &native, c).unwrap().ids, [d, a]);
    assert_eq!(traversal(&orders, &[b, a], a).unwrap().ids, [a]);
    assert!(orders.cached_for(&native, b).is_some());
    orders.set("Pins", Order::default());
    assert_eq!(traversal(&orders, &native, a).unwrap().ids, [a, b, d]);
    orders.set("Hide", Order::default());
    assert!(traversal(&orders, &native, a).is_none());
    assert_eq!(keys.ids, [d, b, a]);
    assert_eq!(native, [a, b, c, d]);
}

#[test]
fn dm_keyboard_navigation_obeys_collapsed_section_policies_for_regular_and_unread_candidates() {
    use super::Order;
    use serde_json::json;

    let [a, b, c, d, e, f, absent] = [1, 2, 3, 4, 5, 6, 7].map(|i| 123456789012345670_u64 + i);
    let native = [a, b, c, d, e, f];
    let mut orders = Orders::default();
    let groups = |collapsed| {
        Order::parse(&json!({"sections":[
            {"id":"pins","label":"Amis","channels":[c.to_string(),b.to_string(),absent.to_string()],
             "collapsed":collapsed,"keepSelected":true,"keyboardNavigation":"expandedOnly"},
            {"id":"rest","label":"Autres","channels":"remaining","collapsed":collapsed,
             "keyboardNavigation":"always"}
        ]}))
        .unwrap()
    };
    orders.set("Groups", groups(true));
    let other = Order::parse(&json!({
        "pinned":[d.to_string(),b.to_string()], "hidden":[e.to_string()],
        "sections":[{"id":"pins","label":"Amis","channels":[f.to_string()],"collapsed":true,
                     "keepSelected":true,"keyboardNavigation":"visible"}]
    }))
    .unwrap();
    orders.set("Other", other);

    let drawn = orders.project_for(&native, b);
    assert_eq!(drawn.ids, [d, b]);
    let keys = traversal(&orders, &native, b).unwrap();
    assert_eq!(keys.ids, [d, a]);
    assert!(keys.keys.is_empty() && keys.headings.is_empty());
    assert_eq!(traversal(&orders, &native, f).unwrap().ids, [d, f, a]);
    // The unread vector is its own authority. Never reinsert a read pin,
    // a hidden row, an unavailable configured ID or the selected DM.
    let unread = [e, b, a, f];
    assert_eq!(traversal(&orders, &unread, b).unwrap().ids, [a]);
    assert_eq!(traversal(&orders, &unread, f).unwrap().ids, [f, a]);
    assert!(Arc::ptr_eq(&drawn, &orders.cached_for(&native, b).unwrap()));

    orders.set("Groups", groups(false));
    let expanded = orders.project_for(&native, b);
    assert_eq!(expanded.ids, [d, c, b, a]);
    assert!(Arc::ptr_eq(&expanded, &traversal(&orders, &native, b).unwrap()));
    orders.set("Groups", groups(true));
    orders.set("Other", Order::default());
    assert_eq!(traversal(&orders, &native, b).unwrap().ids, [a, d, e, f]);
    orders.set("Groups", Order::default());
    assert!(traversal(&orders, &native, b).is_none());
    assert_eq!(keys.ids, [d, a]);
}
