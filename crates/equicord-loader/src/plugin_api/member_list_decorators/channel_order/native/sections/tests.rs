use std::sync::Arc;

use serde_json::{Value, json};

use super::*;
use crate::plugin_api::member_list_decorators::channel_order::{Order, Orders, clear_account, clear_owner, set};

const A: u64 = 123456789012345678;
const B: u64 = A + (1 << 32);
const C: u64 = A + 2;
const D: u64 = A + 3;
const E: u64 = A + 4;
const F: u64 = A + 5;
const HEADING: u8 = 1;
const CHANNEL: u8 = 2;
const DETAIL: u8 = 3;
const FIXED: u8 = 4;
const SUMMARY: u8 = 5;
const CUSTOM: u8 = 6;

fn section(id: &str, channels: &[u64], collapsed: bool) -> Value {
    json!({
        "id": id, "label": id,
        "channels": channels.iter().map(u64::to_string).collect::<Vec<_>>(),
        "collapsed": collapsed, "collapsible": true, "contextual": true
    })
}

fn project_slots(order: &Priorities, keys: &[u64], rows: &[Entry]) -> Option<Vec<Slot>> {
    let records = [A, B, C, D, E, F];
    let source = Source {
        data: records.as_ptr().cast(),
        len: records.len(),
    };
    let layout = Layout {
        stride: 8,
        id: 0,
        channel: CHANNEL,
        children: vec![DETAIL],
    };
    let categories = Categories {
        heading: HEADING,
        summary: SUMMARY,
        thread: super::super::tests::plain_channel as *const () as usize,
    };
    // SAFETY: records are the exact source rows for this layout.
    unsafe { project(&categories, rows, keys, &source, &layout, order) }
}

fn entry((tag, index): (u8, usize)) -> Entry {
    let mut row = Entry::heading(tag);
    row.0[1].write(index);
    row
}

unsafe extern "C-unwind" fn grow<T>(list: *mut List<T>) {
    // SAFETY: each test array below reserves one spare slot. Emulate
    // Phoenix increasing its capacity precisely once per output buffer.
    let list = unsafe { &mut *list };
    assert_eq!(list.capacity, list.len);
    list.capacity += 1;
}

#[test]
fn guild_keyboard_navigation_respects_native_eligibility_collapsed_sections_and_owner_replacement() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let records = [F, A, B, C, D, E];
    let source = Source {
        data: records.as_ptr().cast(),
        len: records.len(),
    };
    let layout = Layout {
        stride: 8,
        id: 0,
        channel: CHANNEL,
        children: vec![DETAIL],
    };
    let categories = Categories {
        heading: HEADING,
        summary: SUMMARY,
        thread: super::super::tests::plain_channel as *const () as usize,
    };
    let draw = |order: &Priorities| {
        let mut rows = [
            (HEADING, 0),
            (CHANNEL, 1),
            (CHANNEL, 2),
            (DETAIL, 2),
            (CHANNEL, 3),
            (CHANNEL, 4),
            (CHANNEL, 5),
            (FIXED, 0),
        ]
        .map(entry);
        let mut keys = [0_u64; 8];
        let mut output = Output {
            rows: List {
                capacity: 8,
                data: rows.as_mut_ptr(),
                len: 7,
            },
            keys: List {
                capacity: 8,
                data: keys.as_mut_ptr(),
                len: 7,
            },
        };
        // SAFETY: both vectors have room for the extra heading. All
        // records and their indexes live until the projection completes.
        unsafe {
            order.navigation.project(&mut output, &source, &layout, |output| {
                categories.apply(output, &source, &layout, order);
                let rows = output.rows.contents().unwrap();
                let keys = output.keys.contents().unwrap();
                if let Some(slots) = project(&categories, rows, keys, &source, &layout, order) {
                    let grow = [grow::<Entry> as *const () as usize, grow::<u64> as *const () as usize];
                    replace(output, &slots, order, CUSTOM, grow);
                }
            });
        }
    };
    let mut orders = Orders::default();
    let group = |collapsed| Order::parse(&json!({"sections":[section("Focus", &[C, B], collapsed)]})).unwrap();
    orders.replace("One", group(false));
    orders.replace(
        "Two",
        Order::parse(&json!({"hidden":[A.to_string()], "pinned":[D.to_string()]})).unwrap(),
    );
    let native = [(0, F), (1, A), (1, B), (1, C), (1, D)];
    draw(&orders.priorities);
    let view = &orders.priorities.navigation;
    // Voice E was excluded by Phoenix. The fixed destination stays first.
    assert_eq!(view.traverse(&native), [(0, F), (1, D), (1, C), (1, B)]);
    assert_eq!(view.traverse(&[(1, A), (1, E)]), [(1, E)]);
    for invalid in [[(1, A), (1, F)], [(1, D), (1, A)], [(1, A), (1, A)], [(1, A), (0, F)]] {
        assert_eq!(view.traverse(&invalid), invalid);
    }
    orders.replace("One", group(true));
    assert_eq!(orders.priorities.navigation.traverse(&native), native);
    draw(&orders.priorities);
    assert_eq!(orders.priorities.navigation.traverse(&native), [(0, F), (1, D)]);
    orders.replace("Two", Order::default());
    draw(&orders.priorities);
    assert_eq!(orders.priorities.navigation.traverse(&native), [(0, F), (1, A), (1, D)]);
    orders.replace("One", Order::default());
    assert_eq!(orders.priorities.navigation.traverse(&native), native);
}

#[test]
fn channel_order_sections_move_native_runs_and_keys_inside_their_parent() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let mut orders = Orders::default();
    let order = |collapsed| {
        Order::parse(&json!({
            "pinned": [A.to_string()],
            "sections":[section("Focus", &[C, B], collapsed), section("Elsewhere", &[D, E], false)]
        }))
        .unwrap()
    };
    orders.replace("One", order(false));
    orders.replace("Two", Order::parse(&json!({"pinned":[C.to_string()]})).unwrap());
    let priorities = &orders.priorities;
    assert!(!priorities.pinned.contains_key(&C));
    let input = [
        (FIXED, 0),
        (CHANNEL, 2), // Fixed groups remain untouched.
        (HEADING, 0),
        (CHANNEL, 0),
        (DETAIL, 0),
        (CHANNEL, 3),
        (CHANNEL, 1),
        (DETAIL, 1),
        (CHANNEL, 2),
        (SUMMARY, 0),
        (HEADING, 1),
        (CHANNEL, 4),
        (FIXED, 0),
        (CHANNEL, 5),
        (FIXED, 0), // Spare slot.
    ];
    let mut rows = input.map(entry);
    let mut keys = std::array::from_fn::<_, 15, _>(|i| i as u64);
    let len = rows.len() - 1;
    let plan = |order: &Priorities| project_slots(order, &keys[..len], &rows[..len]).unwrap();
    let expanded = plan(priorities);
    use Slot::{Heading, Native};
    assert_eq!(
        expanded,
        [
            Native(0),
            Native(1),
            Native(2),
            Native(3),
            Native(4),
            Heading(0),
            Native(8),
            Native(6),
            Native(7),
            Native(5),
            Native(9),
            Native(10),
            Native(11),
            Native(12),
            Native(13)
        ]
    );
    let mut collision = keys;
    collision[0] = priorities.sections[0].key;
    assert!(project_slots(priorities, &collision[..len], &rows[..len]).is_none());
    let old = Arc::clone(priorities);
    orders.replace("One", order(true));
    let collapsed = plan(&orders.priorities);
    assert_eq!(
        collapsed,
        [
            Native(0),
            Native(1),
            Native(2),
            Native(3),
            Native(4),
            Heading(0),
            Native(5),
            Native(9),
            Native(10),
            Native(11),
            Native(12),
            Native(13)
        ]
    );
    let mut output = Output {
        rows: List {
            capacity: len,
            len,
            data: rows.as_mut_ptr(),
        },
        keys: List {
            capacity: len,
            len,
            data: keys.as_mut_ptr(),
        },
    };
    let grow = [grow::<Entry> as *const () as usize, grow::<u64> as *const () as usize];
    // SAFETY: the two buffers are owned by this test, with one extra slot.
    unsafe { replace(&mut output, &expanded, &old, CUSTOM, grow) };
    assert_eq!(output.rows.len, 15);
    assert_eq!(output.keys.len, output.rows.len);
    for (i, slot) in expanded.iter().enumerate() {
        match *slot {
            Native(n) => {
                assert_eq!(rows[i].tag(), input[n].0);
                // SAFETY: the original source index was initialized by entry.
                assert_eq!(unsafe { rows[i].0[1].assume_init() }, input[n].1);
                assert_eq!(keys[i], n as u64);
            }
            Heading(index) => {
                assert_eq!(rows[i].tag(), CUSTOM);
                assert_eq!(keys[i], old.sections[index].key);
            }
        }
    }
    let account = crate::api::state::account_generation();
    let click = old.sections[0].heading.toggle.as_deref().unwrap();
    assert_eq!(
        old.event(click, account),
        Some(json!({"owner":"One","id":"Focus","collapsed":true}))
    );
    assert!(orders.priorities.event(click, account).is_none());
    assert!(old.event(click, account.wrapping_add(1)).is_none());
    let menu = old.sections[0].heading.menu.as_deref().unwrap();
    assert_eq!(
        old.event(menu, account),
        Some(json!({"owner":"One","id":"Focus","contextual":true}))
    );
    assert!(orders.priorities.event(menu, account).is_none());
    assert!(old.event(menu, account.wrapping_add(1)).is_none());
    orders.replace("One", Order::default());
    assert!(orders.priorities.pinned.contains_key(&C));
    assert!(orders.priorities.sections.is_empty());
}

#[test]
fn channel_order_sections_keep_native_keys_across_unrelated_changes_and_retire_reused_places() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let account = crate::api::state::account_generation();
    let mut orders = Orders::default();
    let single = |id, collapsed| Order::parse(&json!({"sections":[section("Same", &[id], collapsed)]})).unwrap();
    orders.replace("First", single(A, false));
    orders.replace("Other", single(B, false));
    let old = Arc::clone(&orders.priorities);
    let first = &old.sections[0];
    let other = &old.sections[1];
    assert_ne!(first.key, other.key);
    assert_ne!(first.heading.place, other.heading.place);
    orders.replace("First", single(A, true));
    assert_eq!(orders.priorities.sections[0].key, first.key);
    assert_eq!(orders.priorities.sections[1].key, other.key);
    orders.replace("First", Order::default());
    assert!(orders.priorities.heading(first.key).is_none());
    assert_eq!(orders.priorities.sections[0].heading.place, other.heading.place);
    orders.replace("First", single(A, false));
    let fresh = &orders.priorities.sections[1];
    assert_eq!(fresh.heading.place, first.heading.place);
    assert_ne!(fresh.key, first.key);
    assert!(orders.priorities.heading(first.key).is_none());
    assert!(
        orders
            .priorities
            .event(first.heading.toggle.as_deref().unwrap(), account)
            .is_none()
    );
    assert!(
        orders
            .priorities
            .event(fresh.heading.toggle.as_deref().unwrap(), account)
            .is_some()
    );
}

#[test]
fn channel_order_sections_reject_ambiguous_inputs_before_replacing_existing_owners() {
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rows: Vec<_> = (0..super::super::super::MAX_SECTIONS)
        .map(|n| section(&n.to_string(), &[], false))
        .collect();
    set("First", &json!({"sections":rows})).unwrap();
    assert!(set("Second", &json!({"sections":[section("One",&[A],false)]})).is_err());
    for invalid in [
        json!({"sections":[section("One",&[A],false), section("One",&[B],false)]}),
        json!({"sections":[section("One",&[A],false)],"pinned":[A.to_string()]}),
        json!({"sections":[{"id":"rest","label":"Rest","channels":"remaining"}]}),
        json!({"sections":[{"id":"bad","label":"Bad","channels":[],"keepSelected":true}]}),
        json!({"sections":[{"id":"bad","label":"Bad","channels":[],"keyboardNavigation":"always"}]}),
    ] {
        assert!(set("First", &invalid).is_err());
    }
    clear_owner("First");
    set("Second", &json!({"sections":[section("One",&[A],false)]})).unwrap();
    clear_account();
    assert!(super::super::super::priorities().is_none());
}

#[test]
fn channel_order_keeps_threads_under_the_parent_through_pins_hiding_and_section_collapse() {
    unsafe extern "C-unwind" fn thread(record: *const u8) -> u8 {
        // SAFETY: the fixture's source below is an array of u64 channel IDs.
        u8::from(matches!(unsafe { record.cast::<u64>().read() }, C | D))
    }
    let _guard = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let records = [A, B, C, D, E, F];
    let source = Source {
        data: records.as_ptr().cast(),
        len: records.len(),
    };
    let layout = Layout {
        stride: 8,
        id: 0,
        channel: CHANNEL,
        children: vec![DETAIL],
    };
    let categories = Categories {
        heading: HEADING,
        summary: SUMMARY,
        thread: thread as *const () as usize,
    };
    let input = [
        (HEADING, 5),
        (CHANNEL, 0),
        (CHANNEL, 1),
        (DETAIL, 1),
        (CHANNEL, 2),
        (CHANNEL, 3),
        (DETAIL, 3),
        (CHANNEL, 4),
        (FIXED, 0),
    ];
    let plan = |config| {
        let mut orders = Orders::default();
        orders.replace("One", Order::parse(&config).unwrap());
        let mut rows = input.map(entry);
        let mut keys = std::array::from_fn::<_, 9, _>(|i| i as u64);
        let mut output = Output {
            rows: List {
                capacity: rows.len(),
                data: rows.as_mut_ptr(),
                len: rows.len(),
            },
            keys: List {
                capacity: keys.len(),
                data: keys.as_mut_ptr(),
                len: keys.len(),
            },
        };
        // SAFETY: all output entries and source records belong to this fixture.
        unsafe { categories.apply(&mut output, &source, &layout, &orders.priorities) };
        let len = output.rows.len;
        assert_eq!(output.keys.len, len);
        let slots = unsafe {
            project(
                &categories,
                &rows[..len],
                &keys[..len],
                &source,
                &layout,
                &orders.priorities,
            )
        };
        match slots {
            Some(slots) => slots
                .into_iter()
                .map(|slot| match slot {
                    Slot::Native(i) => keys[i],
                    Slot::Heading(_) => 99,
                })
                .collect(),
            None => keys[..len].to_vec(),
        }
    };
    assert_eq!(
        plan(json!({"pinned":[D.to_string(), B.to_string()]})),
        [0, 2, 3, 5, 6, 4, 1, 7, 8]
    );
    assert_eq!(
        plan(json!({"hidden":[B.to_string()],"pinned":[C.to_string()]})),
        [0, 1, 7, 8]
    );
    assert_eq!(plan(json!({"hidden":[D.to_string()]})), [0, 1, 2, 3, 4, 7, 8]);
    assert_eq!(
        plan(json!({
            "pinned":[D.to_string()],
            "sections":[section("Elsewhere", &[A], true), section("Thread", &[C], true)]
        })),
        [0, 99, 2, 3, 5, 6, 4, 7, 8]
    );
    assert_eq!(
        plan(json!({
            "pinned":[D.to_string()],
            "sections":[section("Parent", &[B], true)]
        })),
        [0, 99, 1, 7, 8]
    );
    assert_eq!(
        plan(json!({
            "sections":[section("Parent", &[B], false)]
        })),
        [0, 99, 2, 3, 4, 5, 6, 1, 7, 8]
    );
}
