#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use std::collections::HashSet;
#[cfg(all(windows, target_arch = "x86_64"))]
use std::sync::Arc;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use super::super::list_sections::{Heading, KeyboardNavigation, Members, Section};
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use super::Order;

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Default)]
pub(super) struct Projection {
    pub ids: Vec<u64>,
    // Input to the list key hasher only. Selectors never see these heading slots.
    pub keys: Vec<u64>,
    pub headings: Vec<Heading>,
    // Only these unhidden, claimed rows depend on main-pane selection.
    pub(super) reveal_selected: HashSet<u64>,
    pub(super) keyboard_differs: bool,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Clone, Copy)]
pub(super) enum Purpose {
    Sidebar(u64),
    Keyboard,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Slot {
    Native(usize),
    Heading(usize),
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
impl Projection {
    pub(super) fn build(native: &[u64], owners: &[(String, Order)], selected: u64, purpose: Purpose) -> Self {
        // Only the client can introduce channels. A hide always wins. The
        // first owner to claim each remaining channel decides its placement.
        let mut available: HashSet<_> = native.iter().copied().collect();
        for (_, order) in owners {
            for hidden in &order.hidden {
                available.remove(hidden);
            }
        }
        let mut result = Self::default();
        let mut grouped = Vec::new();
        let mut remaining = None;
        let mut append = |owner: &str, section: &Section, rows: Vec<u64>| {
            if rows.is_empty() && !section.show_when_empty {
                return;
            }
            // Claim membership once using the same precedence for the sidebar
            // and both keybinds. Only a drawn section gets a heading or key.
            let policy = match purpose {
                Purpose::Keyboard => section.keyboard_navigation,
                Purpose::Sidebar(revision) => {
                    let slot = grouped.len() + result.headings.len();
                    result.headings.push(Heading::new(section, owner, revision, slot));
                    result.keyboard_differs |=
                        section.collapsed && section.keyboard_navigation != KeyboardNavigation::Visible;
                    if section.collapsed && section.keep_selected {
                        result.reveal_selected.extend(rows.iter().copied());
                    }
                    KeyboardNavigation::Visible
                }
            };
            if !section.collapsed || policy == KeyboardNavigation::Always {
                grouped.extend(rows);
            } else if section.keep_selected && policy == KeyboardNavigation::Visible {
                grouped.extend(rows.into_iter().filter(|&id| id == selected));
            }
        };
        for (owner, order) in owners {
            result
                .ids
                .extend(order.pinned.iter().copied().filter(|id| available.remove(id)));
            for section in &order.sections {
                let rows = match &section.members {
                    Members::Custom(ids) => ids.iter().copied().filter(|id| available.remove(id)).collect(),
                    Members::Native(ids) => native
                        .iter()
                        .copied()
                        .filter(|id| ids.contains(id) && available.remove(id))
                        .collect(),
                    Members::Remaining => {
                        remaining = Some((owner, section));
                        continue;
                    }
                };
                append(owner, section, rows);
            }
        }
        // An automatic final section must not claim pins or groups from
        // later owners, even when its rows are currently collapsed.
        let unclaimed = native.iter().copied().filter(|id| available.contains(id));
        if let Some((owner, section)) = remaining {
            append(owner, section, unclaimed.collect());
        } else {
            grouped.extend(unclaimed);
        }
        let pins = result.ids.len();
        result.ids.extend(grouped);
        if result.headings.is_empty() {
            return result;
        }
        result.keys.reserve(result.ids.len() + result.headings.len());
        available.clear();
        available.extend(result.ids.iter().copied());
        let mut from = 0;
        for (i, heading) in result.headings.iter_mut().enumerate() {
            heading.slot += pins;
            let to = heading.slot - i;
            result.keys.extend_from_slice(&result.ids[from..to]);
            // Keep the same key even when a preceding group disappears.
            // Each reserved place has its own sequence if a native key collides.
            let mut key = heading.place as u64;
            while available.contains(&key) {
                key += super::MAX_SECTIONS as u64;
            }
            result.keys.push(key);
            from = to;
        }
        result.keys.extend_from_slice(&result.ids[from..]);
        result
    }

    pub(super) fn selection_changes_rows(&self, from: u64, to: u64) -> bool {
        from != to && (self.reveal_selected.contains(&from) || self.reveal_selected.contains(&to))
    }

    pub(super) fn channel_index(&self, slot: usize) -> usize {
        slot - self.headings.partition_point(|heading| heading.slot < slot)
    }

    pub(super) fn row(&self, slot: usize) -> Slot {
        let channel = self.channel_index(slot);
        let heading = slot - channel;
        if self.headings.get(heading).is_some_and(|h| h.slot == slot) {
            return Slot::Heading(heading);
        }
        // A fully collapsed list still has headings and a spacer. Skip the
        // empty-state row, which Phoenix only keys for an empty list.
        Slot::Native(channel + usize::from(self.ids.is_empty() && !self.headings.is_empty()))
    }

    pub(super) fn slot(&self, channel: usize) -> usize {
        let mut slot = channel;
        for heading in &self.headings {
            if heading.slot > slot {
                break;
            }
            slot += 1;
        }
        slot
    }

    pub(super) fn event(&self, click: &str, account: u64) -> Option<Value> {
        self.headings.iter().find_map(|heading| heading.event(click, account))
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Default)]
pub(crate) struct Frame {
    pub(super) projection: std::cell::OnceCell<Arc<Projection>>,
    pub(super) prefix: std::cell::Cell<Option<usize>>,
    selection: std::cell::Cell<u64>,
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Frame {
    pub(crate) fn ids(&self, native: &[u64]) -> (*const u64, usize) {
        let view = self.projection.get_or_init(|| {
            let selected = super::selected();
            self.selection.set(selected);
            super::orders().project_for(native, selected)
        });
        (view.ids.as_ptr(), view.ids.len())
    }

    // The route is resolved after key generation. If it changes which DM
    // a collapsed section reveals, the borrowed slice cannot be replaced.
    // Only the jump helper may take its native empty-list return this draw.
    pub(super) fn scroll_len(&self, data: *const u64, len: usize) -> usize {
        let Some(view) = self.projection.get() else {
            return len;
        };
        let next = super::selected();
        if data == view.ids.as_ptr()
            && len == view.ids.len()
            && next != 0
            && view.selection_changes_rows(self.selection.get(), next)
            && (view.reveal_selected.contains(&next) || view.ids.contains(&next))
        {
            return 0;
        }
        len
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn activate(click: &str, position: Option<[f32; 2]>) -> bool {
    super::list_sections::dispatch(super::List::Dm, click, position)
}

#[cfg(test)]
mod tests {
    use super::super::{MAX_SECTIONS, Orders, clear_owner, project, set};
    use super::*;

    const A: u64 = 123456789012345671;
    const B: u64 = A + (1 << 32);
    const C: u64 = A + 2;
    const D: u64 = A + 3;
    const E: u64 = A + 4;

    fn section(id: &str, channels: &[u64], collapsed: bool) -> Value {
        json!({
            "id": id, "label": id,
            "channels": channels.iter().map(u64::to_string).collect::<Vec<_>>(),
            "collapsed": collapsed, "collapsible": true,
        })
    }

    #[test]
    fn dm_sections_preserve_real_ids_and_scroll_through_headers() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let account = crate::api::state::account_generation();
        let first = Order::parse(&json!({
            "sections": [section("Open", &[B, A], false), section("Closed", &[C], true)]
        }))
        .unwrap();
        let second = Order::parse(&json!({
            "pinned": [A.to_string(), E.to_string()], "hidden": [B.to_string()],
            "sections": [section("Closed", &[C], false), section("Absent", &[E + 1], false)],
        }))
        .unwrap();
        let mut orders = Orders::default();
        orders.set("One", first);
        orders.set("Two", second);
        let native = [A, B, C, D, E];
        let view = orders.project(&native);
        assert_eq!(view.ids, [E, A, D]);
        assert_eq!(view.keys, [E, 0, A, 1, D]);
        assert_eq!(view.headings[0].label, "Open");
        assert!(view.headings[1].collapsed);
        assert_eq!(view.row(1), Slot::Heading(0));
        assert_eq!(view.row(3), Slot::Heading(1));
        assert_eq!(view.row(5), Slot::Native(3));
        for (i, slot) in [0, 2, 4].into_iter().enumerate() {
            assert_eq!(view.slot(i), slot);
            assert_eq!(view.channel_index(slot), i);
            assert_eq!(view.row(slot), Slot::Native(i));
        }
        let click = view.headings[1].toggle.as_deref().unwrap();
        assert_eq!(
            view.event(click, account),
            Some(json!({"owner":"One","id":"Closed","collapsed":false}))
        );
        assert!(view.event(click, account.wrapping_add(1)).is_none());
        orders.set("One", Order::default());
        let after = orders.project(&native);
        assert!(after.event(click, account).is_none());
        assert_eq!(after.ids, [A, E, C, D]);
    }

    #[test]
    fn dm_sections_keep_native_keys_through_hiding_reorder_and_owner_slot_reuse() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let account = crate::api::state::account_generation();
        let pair = |swap| {
            let mut sections = [section("One", &[A], false), section("Two", &[B], false)];
            if swap {
                sections.reverse();
            }
            Order::parse(&json!({ "sections": sections })).unwrap()
        };
        let single = || Order::parse(&json!({ "sections":[section("One", &[C], false)] })).unwrap();
        let mut orders = Orders::default();
        orders.set("First", pair(false));
        orders.set("Other", single());
        let input = [A, B, C];
        let old = orders.project(&input);
        assert_eq!(old.keys, [0, A, 1, B, 2, C]);
        // The first category is absent from this native frame.
        assert_eq!(orders.project(&[B, C]).keys, [1, B, 2, C]);
        orders.set("First", pair(true));
        assert_eq!(orders.project(&input).keys, [1, B, 0, A, 2, C]);
        orders.set("First", Order::default());
        assert_eq!(orders.project(&input).keys, [2, C, A, B]);
        orders.set("First", pair(false));
        let fresh = orders.project(&input);
        assert_eq!(fresh.keys, [2, C, 0, A, 1, B]);
        let old_click = old.headings[0].toggle.as_deref().unwrap();
        assert!(fresh.event(old_click, account).is_none());
        assert!(
            fresh
                .event(fresh.headings[1].toggle.as_deref().unwrap(), account)
                .is_some()
        );
    }

    #[test]
    fn dm_sections_keep_the_spacer_when_all_groups_are_collapsed() {
        let section = section("Closed", &[A, B], true);
        let order = Order::parse(&json!({ "sections": [section] })).unwrap();
        let mut orders = Orders::default();
        orders.set("One", order);
        let view = orders.project_for(&[A, B], A);
        assert!(view.ids.is_empty());
        assert_eq!(view.row(0), Slot::Heading(0));
        assert_eq!(view.row(1), Slot::Native(1));
        let empty = orders.project_for(&[], A);
        assert!(empty.keys.is_empty());
        assert_eq!(empty.row(0), Slot::Native(0));
    }

    #[test]
    fn dm_sections_edit_empty_categories_without_revealing_hidden_or_missing_rows() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let account = crate::api::state::account_generation();
        let mut orders = Orders::default();
        orders.set(
            "Categories",
            Order::parse(&json!({"sections":[
                {"id":"empty","label":"New","channels":[],"contextual":true,"showWhenEmpty":true},
                {"id":"closed","label":"Closed","channels":[A.to_string()],"showWhenEmpty":true},
                {"id":"absent","label":"Absent","channels":[D.to_string()],"showWhenEmpty":true},
                {"id":"silent","label":"Silent","channels":[]},
                {"id":"recent","label":"Recent","channels":[],"order":"native","showWhenEmpty":true}
            ]}))
            .unwrap(),
        );
        orders.set("Hidden", Order::parse(&json!({"hidden":[A.to_string()]})).unwrap());
        let view = orders.project(&[A, B]);
        assert_eq!(view.ids, [B]);
        assert_eq!(view.keys, [0, 4, B]);
        assert_eq!(view.headings[0].label, "New");
        assert_eq!(view.headings[1].label, "Recent");
        assert!(view.headings[0].toggle.is_none());
        assert!(view.headings[1].menu.is_none());
        let menu = view.headings[0].menu.as_deref().unwrap();
        assert_eq!(
            view.event(menu, account),
            Some(json!({"owner":"Categories","id":"empty","contextual":true}))
        );
        assert!(view.event(menu, account.wrapping_add(1)).is_none());
        let empty = orders.project(&[]);
        assert_eq!(empty.keys, [0, 4]);
        assert_eq!(empty.row(2), Slot::Native(1));
        orders.set("Categories", Order::default());
        assert!(orders.project(&[A, B]).event(menu, account).is_none());
    }

    #[test]
    fn dm_sections_follow_native_recency_and_only_keep_selected_eligible_rows() {
        let first = Order::parse(&json!({"sections":[
            {"id":"other","label":"Other","channels":"remaining","collapsed":true,"keepSelected":true},
            {"id":"recent","label":"Recent","channels":[C.to_string(),A.to_string(),B.to_string()],"order":"native"}
        ]}))
        .unwrap();
        let second = Order::parse(&json!({
            "pinned":[E.to_string(),B.to_string()], "hidden":[C.to_string()],
            "sections":[{"id":"one","label":"One","channels":[(E+1).to_string()],"collapsed":true,"keepSelected":true}]
        }))
        .unwrap();
        let mut orders = Orders::default();
        orders.set("First", first);
        orders.set("Second", second);
        let input = [A, B, C, D, E, E + 1];
        let other = orders.project_for(&input, D);
        assert_eq!(other.ids, [E, A, B, D]);
        assert_eq!(other.keys, [E, 1, A, B, 2, 0, D]);
        assert_eq!(other.headings[2].label, "Other");
        assert_eq!(orders.project_for(&input, E + 1).ids, [E, A, B, E + 1]);
        assert_eq!(orders.project_for(&input, C).ids, [E, A, B]);
        assert_eq!(orders.project_for(&input, E + 2).ids, [E, A, B]);
        let changed = orders.project_for(&[B, A, E], D);
        assert_eq!(changed.ids, [E, B, A]);
        assert_eq!(changed.headings.len(), 1);
        assert_eq!(other.ids, [E, A, B, D]);
    }

    #[test]
    fn dm_selection_rebuilds_only_for_visible_claims_in_collapsed_sections() {
        let input = [A, B, C, D, E];
        let mut orders = Orders::default();
        orders.set(
            "Pinned",
            Order::parse(&json!({"pinned":[A.to_string()],"hidden":[B.to_string()]})).unwrap(),
        );
        orders.set(
            "Grouped",
            Order::parse(&json!({"sections":[
                {"id":"open","label":"Open","channels":[C.to_string()],"keepSelected":true},
                {"id":"closed","label":"Closed","channels":"remaining","collapsed":true,"keepSelected":true}
            ]}))
            .unwrap(),
        );
        let original = orders.project_for(&input, 0);
        assert_eq!(original.ids, [A, C]);
        for selection in [A, B, C, E + 1] {
            assert!(std::sync::Arc::ptr_eq(
                &original,
                &orders.project_for(&input, selection)
            ));
        }
        let first = orders.project_for(&input, D);
        assert_eq!(first.ids, [A, C, D]);
        assert_eq!(orders.project_for(&input, E).ids, [A, C, E]);
        assert_eq!(orders.project_for(&input, 0).ids, [A, C]);
        assert_eq!(first.ids, [A, C, D]);
        orders.set("Grouped", Order::default());
        let ungrouped = orders.project_for(&input, D);
        assert_eq!(ungrouped.ids, [A, C, D, E]);
        assert!(std::sync::Arc::ptr_eq(&ungrouped, &orders.project_for(&input, E)));
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn dm_selection_defers_only_a_jump_using_a_stale_collapsed_section() {
        use super::super::{clear_account, selection};

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        clear_account();
        let register = |channels: &[u64]| {
            let mut group = section("Group", channels, true);
            group["keepSelected"] = json!(true);
            group["showWhenEmpty"] = json!(true);
            set("Grouped", &json!({"sections":[group], "hidden":[C.to_string()]})).unwrap();
        };
        let native = [D, A, B, C];
        register(&[]);
        selection::observe(A);
        let initial = Frame::default();
        let (data, len) = initial.ids(&native);
        assert_eq!(initial.scroll_len(data, len), 3);
        register(&[A, B]);
        // A saved section can be populated before or after its selected
        // channel arrives. Neither case needs a second selection event.
        let startup = Frame::default();
        assert_eq!(startup.ids(&[D]).1, 1);
        let loaded = Frame::default();
        let (data, len) = loaded.ids(&native);
        assert_eq!(loaded.scroll_len(data, len), 2);
        assert_eq!(loaded.projection.get().unwrap().ids, [A, D]);
        selection::observe(0);
        assert_eq!(loaded.scroll_len(data, len), len);
        let home = Frame::default();
        let (data, len) = home.ids(&native);
        assert_eq!(len, 1);
        selection::observe(B);
        assert_eq!(home.scroll_len(data, len), 0);
        assert_eq!(home.scroll_len(native.as_ptr(), native.len()), native.len());
        assert_eq!(home.ids(&native), (data, len));
        let fresh = Frame::default();
        let (data, len) = fresh.ids(&native);
        assert_eq!(fresh.scroll_len(data, len), 2);
        assert_eq!(fresh.projection.get().unwrap().ids, [B, D]);
        // Hiding the previously selected row also shifts a visible
        // ungrouped target. Hidden and absent targets never get a retry.
        selection::observe(D);
        assert_eq!(fresh.scroll_len(data, len), 0);
        for target in [C, E, B] {
            selection::observe(target);
            assert_eq!(fresh.scroll_len(data, len), len);
        }
        clear_account();
        assert_eq!(fresh.scroll_len(data, len), len);
        assert_eq!(Frame::default().ids(&native).1, native.len());
    }

    #[test]
    fn dm_sections_reserve_remaining_once_until_owner_or_account_cleanup() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let other = json!({"id":"other","label":"Other","channels":"remaining","collapsed":true});
        let order = json!({"sections":[other]});
        set("First", &order).unwrap();
        set("First", &order).unwrap();
        assert!(set("Second", &order).is_err());
        let another = json!({"id":"more","label":"More","channels":"remaining"});
        assert!(set("First", &json!({"sections":[other,another]})).is_err());
        assert!(project(&[A, B]).is_empty());
        clear_owner("First");
        set("Second", &order).unwrap();
        super::super::clear_account();
        assert_eq!(project(&[A, B]), [A, B]);
        set("First", &order).unwrap();
        clear_owner("First");
    }

    #[test]
    fn dm_sections_validate_all_owners_before_replacing_any_order() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let group = section("Group", &[A], true);
        set("GroupOne", &json!({"sections":[group]})).unwrap();
        let too_many: Vec<_> = (0..MAX_SECTIONS).map(|i| section(&i.to_string(), &[], false)).collect();
        assert!(set("GroupTwo", &json!({"sections":too_many})).is_err());
        for invalid in [
            json!({"pinned":[A.to_string()],"sections":[group]}),
            json!({"sections":[group, section("Group", &[B], false)]}),
            json!({"sections":[section("", &[B], false)]}),
            json!({"sections":[section(&"x".repeat(129), &[B], false)]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"collapsed":"yes"}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"keepSelected":1}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"contextual":"yes"}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"showWhenEmpty":1}]}),
            json!({"sections":[{"id":"A","label":"a","channels":"remaining","showWhenEmpty":true}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"order":null}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"keyboardNavigation":null}]}),
            json!({"sections":[{"id":"A","label":"a","channels":[],"keyboardNavigation":true}]}),
            json!({"sections":[{"id":"A","label":"a","channels":"remaining","order":"custom"}]}),
            json!({"sections":[{"id":"A","label":"a","channels":"other"}]}),
        ] {
            assert!(set("GroupOne", &invalid).is_err());
            assert_eq!(project(&[A, B]), [B]);
        }
        clear_owner("GroupOne");
        assert_eq!(project(&[A, B]), [A, B]);
    }
}
