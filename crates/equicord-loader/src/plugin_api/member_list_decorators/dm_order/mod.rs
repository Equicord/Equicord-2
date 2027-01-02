//! Order the native DM sidebar without changing the shared channel model.

use std::collections::HashSet;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;

use super::channels;
use super::list_sections::{self, List, MAX_SECTIONS, Section};

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod navigation;
mod sections;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod selection;
#[cfg(all(windows, target_arch = "x86_64"))]
use selection::selected;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod slots;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod unread;
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use sections::Projection;

#[derive(Default, PartialEq, Eq)]
struct Order {
    pinned: Vec<u64>,
    hidden: HashSet<u64>,
    sections: Vec<Section>,
}

impl Order {
    fn parse(payload: &Value) -> Result<Self, String> {
        let fields = payload.as_object().ok_or("expected a DM list order")?;
        let mut order = Self::default();
        let mut seen = HashSet::new();
        for (field, ids) in fields {
            match field.as_str() {
                "pinned" => order.pinned = channels(ids, &mut seen)?,
                "hidden" => order.hidden.extend(channels(ids, &mut seen)?),
                "sections" => order.sections = list_sections::parse(List::Dm, ids, &mut seen)?,
                _ => return Err(format!("unknown DM list field {field}")),
            }
        }
        Ok(order)
    }

    fn is_empty(&self) -> bool {
        self.pinned.is_empty() && self.hidden.is_empty() && self.sections.is_empty()
    }
}

#[derive(Default)]
struct Orders {
    owners: Vec<(String, Order)>,
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    cached: Option<(Vec<u64>, u64, Arc<Projection>)>,
    revision: u64,
}

impl Orders {
    fn set(&mut self, owner: &str, mut order: Order) -> bool {
        list_sections::assign_places(
            owner,
            &mut order.sections,
            self.revision.wrapping_add(1),
            self.owners
                .iter()
                .map(|(name, order)| (name.as_str(), order.sections.as_slice())),
        );
        let index = self.owners.iter().position(|(known, _)| known == owner);
        match index {
            Some(i) if self.owners[i].1 == order && !order.sections.iter().any(Section::interactive) => return false,
            Some(i) if order.is_empty() => {
                self.owners.remove(i);
            }
            Some(i) => self.owners[i].1 = order,
            None if order.is_empty() => return false,
            None => self.owners.push((owner.to_owned(), order)),
        }
        #[cfg(any(test, all(windows, target_arch = "x86_64")))]
        self.cached.take();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    #[cfg(test)]
    fn project(&mut self, native: &[u64]) -> Arc<Projection> {
        self.project_for(native, 0)
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn cached_for(&self, native: &[u64], selected: u64) -> Option<Arc<Projection>> {
        let (input, active, output) = self.cached.as_ref()?;
        (!output.selection_changes_rows(*active, selected) && input == native).then(|| Arc::clone(output))
    }

    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    fn project_for(&mut self, native: &[u64], selected: u64) -> Arc<Projection> {
        if self.owners.is_empty() {
            return Arc::new(Projection {
                ids: native.to_vec(),
                ..Projection::default()
            });
        }
        if let Some(output) = self.cached_for(native, selected) {
            return output;
        }
        let rows = Arc::new(Projection::build(
            native,
            &self.owners,
            selected,
            sections::Purpose::Sidebar(self.revision),
        ));
        self.cached = Some((native.to_vec(), selected, Arc::clone(&rows)));
        rows
    }
}

static ORDERS: Mutex<Orders> = Mutex::new(Orders {
    owners: Vec::new(),
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    cached: None,
    revision: 0,
});
static ACTIVE: AtomicBool = AtomicBool::new(false);
#[cfg(all(windows, target_arch = "x86_64"))]
static VIEW: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn view() -> u64 {
    VIEW.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn capture_view(window: usize) {
    // The keyed Div enclosing the virtual DM list can already be cached
    // before the first owner registers. Remember only its GPUI EntityId.
    let view = super::Gpui::rendered_view_id(window as *mut _);
    if view != 0 && VIEW.swap(view, Ordering::AcqRel) != view {
        selection_changed();
    }
}

// The route can publish its selection after the sidebar already borrowed
// this draw's IDs. Leave that frame intact and notify the enclosing list.
#[cfg(all(windows, target_arch = "x86_64"))]
fn selection_changed() {
    let view = view();
    if view == 0 || !active() {
        return;
    }
    let changes = orders()
        .cached
        .as_ref()
        .is_some_and(|(_, previous, projection)| projection.selection_changes_rows(*previous, selected()));
    if changes {
        super::registry().track_view(view);
        super::queue_redraw();
    }
}

fn orders() -> MutexGuard<'static, Orders> {
    ORDERS.lock().unwrap_or_else(|err| err.into_inner())
}

fn changed(orders: MutexGuard<'_, Orders>) {
    ACTIVE.store(!orders.owners.is_empty(), Ordering::Release);
    drop(orders);
    super::registry().scope_changed(Some(super::OnlyIn::Dms));
    super::queue_redraw();
}

pub(crate) fn set(owner: &str, payload: &Value) -> Result<(), String> {
    let order = Order::parse(payload)?;
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    let ready = native::ready();
    #[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
    let ready = cfg!(test);
    if !ready && !order.is_empty() {
        return Err("native DM list order is unavailable".into());
    }
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    if !order.sections.is_empty() && !slots::ready() {
        return Err("native DM sections are unavailable".into());
    }
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    if order.sections.iter().any(|section| section.keep_selected) && !selection::ready() {
        return Err("native DM selection is unavailable".into());
    }
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    if order
        .sections
        .iter()
        .any(|section| section.keyboard_navigation != list_sections::KeyboardNavigation::Visible)
        && !native::keyboard_ready()
    {
        return Err("native DM keyboard navigation is unavailable".into());
    }
    let mut orders = orders();
    let sections = orders
        .owners
        .iter()
        .filter(|(known, _)| known != owner)
        .flat_map(|(_, other)| &other.sections)
        .chain(&order.sections);
    if sections.clone().count() > MAX_SECTIONS {
        return Err(format!("the DM list supports at most {MAX_SECTIONS} sections"));
    }
    if sections.filter(|section| section.remaining()).count() > 1 {
        return Err("the DM list supports only one remaining section".into());
    }
    if orders.set(owner, order) {
        changed(orders);
    }
    Ok(())
}

pub(crate) fn clear_owner(owner: &str) {
    let mut orders = orders();
    if orders.set(owner, Order::default()) {
        changed(orders);
    }
}

pub(super) fn clear_account() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        VIEW.store(0, Ordering::Release);
        selection::reset();
    }
    let mut orders = orders();
    if !orders.owners.is_empty() {
        *orders = Orders::default();
        changed(orders);
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use sections::Frame;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) fn section_event(click: &str, account: u64) -> Option<Value> {
    orders().cached.as_ref()?.2.event(click, account)
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
pub(crate) fn section_click(ids: &[u64], point: Option<[f32; 2]>) -> String {
    orders().project(ids).headings[0].queued(point)
}

#[cfg(test)]
pub(crate) fn project(ids: &[u64]) -> Vec<u64> {
    orders().project(ids).ids.clone()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use native::install;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod native;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::MOST_ROWS;
    use super::*;

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn list_order_redraws_target_retained_hosts_through_remount_and_teardown() {
        use std::collections::BTreeSet;

        use super::super::{capture_channel_view, channel_order, registry};

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        super::super::clear_account();
        let take = || registry().take_redraw();
        take();
        let pinned = json!({"pinned":["123456789012345678"]});
        let hidden = json!({"hidden":["123456789012345679"]});
        set("First", &pinned).unwrap();
        assert_eq!(take(), (true, BTreeSet::new()));
        channel_order::set("First", &pinned).unwrap();
        assert_eq!(take(), (true, BTreeSet::new()));

        VIEW.store(11, Ordering::Release);
        capture_channel_view("channel-list", 21);
        capture_channel_view("channel-list-box", 22);
        set("Second", &hidden).unwrap();
        assert_eq!(take(), (false, BTreeSet::from([11])));
        channel_order::set("Second", &hidden).unwrap();
        assert_eq!(take(), (false, BTreeSet::from([21, 22])));
        set("Second", &hidden).unwrap();
        channel_order::set("Second", &hidden).unwrap();
        {
            // No redraw was queued. take_redraw assumes one was requested.
            let pending = registry();
            assert!(!pending.redraw_all && pending.list_views.is_empty());
        }
        super::super::clear_owner("First");
        assert_eq!(take(), (false, BTreeSet::from([11, 21, 22])));
        VIEW.store(12, Ordering::Release);
        capture_channel_view("channel-list", 23);
        capture_channel_view("channel-list-box", 24);
        channel_order::clear_owner("Second");
        assert_eq!(take(), (false, BTreeSet::from([23, 24])));
        clear_owner("Second");
        assert_eq!(take(), (false, BTreeSet::from([12])));
        super::super::clear_account();
        take();
        set("First", &pinned).unwrap();
        channel_order::set("First", &hidden).unwrap();
        assert_eq!(take(), (true, BTreeSet::new()));
        super::super::clear_owner("First");
        assert_eq!(take(), (true, BTreeSet::new()));
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn dm_badge_targets_survive_cold_registration_remount_and_reload() {
        use std::collections::BTreeSet;

        use super::super::{Row, answer, for_view, register, registry, unregister};

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        super::super::clear_account();
        let row = Row::Dm {
            channel: 123456789012345678,
        };
        let options = json!({"identifier":"badge","onlyIn":"dms"});
        let reply = |owner: &str, text: &str| {
            let mut payload = row.request();
            payload["decorators"] = json!([{"identifier":"badge","items":[{"text":text}]}]);
            answer(owner, &payload);
        };
        VIEW.store(11, Ordering::Release);
        register("First", &options).unwrap();
        register("Second", &options).unwrap();
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([11])));
        assert!(for_view(row, 12).is_empty());
        reply("First", "one");
        reply("Second", "two");
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([11, 12])));
        let old = for_view(row, 13);
        assert!(Arc::ptr_eq(&old, &for_view(row, 13)));
        VIEW.store(14, Ordering::Release);
        unregister("First", "badge");
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([13, 14])));
        assert_eq!(for_view(row, 15)[0].text.as_deref(), Some("two"));
        reply("First", "late");
        assert!(registry().list_views.is_empty());
        register("First", &options).unwrap();
        reply("First", "reloaded");
        assert_eq!(registry().take_redraw(), (false, BTreeSet::from([14, 15])));
        assert_eq!(for_view(row, 15)[1].text.as_deref(), Some("reloaded"));
        assert_eq!(old[0].text.as_deref(), Some("one"));
        unregister("First", "badge");
        unregister("Second", "badge");
        assert!(registry().snapshots.is_empty());
        super::super::clear_account();
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn dm_selection_notifies_the_retained_list_on_return_to_home_without_a_header() {
        use std::collections::BTreeSet;

        use crate::plugin_api::chat_buttons::MAIN_CHANNEL;

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let channel = 123456789012345678;
        super::super::clear_account();
        let previous = MAIN_CHANNEL.swap(channel, Ordering::AcqRel);
        VIEW.store(17, Ordering::Release);
        set(
            "Grouped",
            &json!({"sections":[
                {"id":"closed","label":"Closed","channels":"remaining","collapsed":true,"keepSelected":true}
            ]}),
        )
        .unwrap();
        super::super::registry().take_redraw();
        let frame = Frame::default();
        assert_eq!(frame.ids(&[channel]).1, 0);
        selection::observe(channel);
        assert_eq!(super::super::registry().take_redraw(), (false, BTreeSet::from([17])));
        assert_eq!(frame.ids(&[channel]).1, 0);
        assert_eq!(Frame::default().ids(&[channel]).1, 1);
        selection::observe(channel);
        assert!(super::super::registry().list_views.is_empty());
        // Home has no toolbar. Its previous channel must not keep this DM open.
        assert_eq!(MAIN_CHANNEL.load(Ordering::Acquire), channel);
        selection::observe(0);
        assert_eq!(super::super::registry().take_redraw(), (false, BTreeSet::from([17])));
        assert_eq!(Frame::default().ids(&[channel]).1, 0);
        clear_owner("Grouped");
        super::super::registry().take_redraw();
        selection::observe(channel);
        MAIN_CHANNEL.store(previous, Ordering::Release);
        assert!(super::super::registry().list_views.is_empty());
        clear_account();
        assert_eq!(selected(), 0);
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn account_reset_clears_a_cached_dm_view_even_without_providers() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        VIEW.store(7, Ordering::Release);
        clear_account();
        assert_eq!(VIEW.load(Ordering::Acquire), 0);
    }

    #[test]
    fn validates_full_length_unique_ids_before_changing_the_order() {
        let id = "123456789012345678";
        for bad in [
            json!(null),
            json!({"pins": []}),
            json!({"hidden": 42}),
            json!({"pinned": [42]}),
            json!({"pinned": ["42"]}),
            json!({"pinned": [format!("+{id}")]}),
            json!({"pinned": [format!("0{id}")]}),
            json!({"pinned": [id, id]}),
            json!({"hidden": [id], "pinned": [id]}),
            json!({"hidden": vec![id; MOST_ROWS+1]}),
        ] {
            assert!(Order::parse(&bad).is_err());
        }
        assert_eq!(
            Order::parse(&json!({"pinned": [id]})).unwrap().pinned,
            [123456789012345678]
        );
        assert!(Order::parse(&json!({})).unwrap().is_empty());
    }

    #[test]
    fn orders_only_existing_rows_and_preserves_untouched_native_order() {
        let native = [1, 2, 3, 4, 5, 6];
        let mut orders = Orders::default();
        let order = |pinned, hidden: &[u64]| Order {
            pinned,
            hidden: hidden.iter().copied().collect(),
            sections: Vec::new(),
        };
        assert!(orders.set("First", order(vec![5, 9, 2], &[3])));
        assert!(!orders.set("First", order(vec![5, 9, 2], &[3])));
        assert!(orders.set("Second", order(vec![6, 5, 3], &[2])));
        let outer = orders.project(&native);
        assert_eq!(outer.ids, [5, 6, 1, 4]);
        assert!(Arc::ptr_eq(&outer, &orders.project(&native)));
        assert_eq!(orders.project(&[9, 6, 4, 1, 5]).ids, [5, 9, 6, 4, 1]);
        assert!(orders.set("First", order(vec![4], &[3])));
        assert_eq!(orders.project(&native).ids, [4, 6, 5, 1]);
        assert!(orders.set("First", Order::default()));
        assert_eq!(orders.project(&native).ids, [6, 5, 3, 1, 4]);
        assert!(orders.set("Second", Order::default()));
        assert_eq!(orders.project(&native).ids, native);
        assert!(orders.cached.is_none());
        assert_eq!(outer.ids, [5, 6, 1, 4]);
        assert!(!orders.set("Missing", Order::default()));
    }
}
