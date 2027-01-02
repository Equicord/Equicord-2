//! Local priorities for existing guild channel rows. Native category, pinned
//! and suggested sections keep their own boundaries and eligibility rules.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use serde_json::Value;

use super::list_sections::{self, List, MAX_SECTIONS, Section};
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
use super::list_sections::{Heading, Members};

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod native;
#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use native::install;

#[derive(Default, Eq, PartialEq)]
struct Order {
    pinned: Vec<u64>,
    hidden: Vec<u64>,
    sections: Vec<Section>,
}

impl Order {
    fn parse(value: &Value) -> Result<Self, String> {
        let mut order = Self::default();
        let mut seen = HashSet::new();
        for (field, value) in value.as_object().ok_or("expected a channel list order")? {
            match field.as_str() {
                "pinned" => order.pinned = super::channels(value, &mut seen)?,
                "hidden" => order.hidden = super::channels(value, &mut seen)?,
                "sections" => order.sections = list_sections::parse(List::Channel, value, &mut seen)?,
                _ => return Err(format!("unknown channel list field {field}")),
            }
        }
        Ok(order)
    }

    fn empty(&self) -> bool {
        self.pinned.is_empty() && self.hidden.is_empty() && self.sections.is_empty()
    }
}

#[derive(Default)]
struct Priorities {
    pinned: HashMap<u64, usize>,
    hidden: HashSet<u64>,
    placements: HashMap<u64, (usize, usize)>,
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    sections: Vec<Group>,
    #[cfg(any(test, all(windows, target_arch = "x86_64")))]
    navigation: native::navigation::Navigation,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
struct Group {
    key: u64,
    heading: Heading,
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
impl Priorities {
    fn add_sections(&mut self, owner: &str, order: &Order, revision: u64) {
        use std::hash::{DefaultHasher, Hash, Hasher};

        for section in &order.sections {
            let Members::Custom(ids) = &section.members else {
                continue;
            };
            let slot = self.sections.len();
            for (rank, &id) in ids.iter().enumerate() {
                if !self.pinned.contains_key(&id) {
                    self.placements.entry(id).or_insert((slot, rank));
                }
            }
            let mut hash = DefaultHasher::new();
            (
                "equicord-channel-section",
                owner,
                &section.id,
                section.created,
                crate::api::state::account_generation(),
            )
                .hash(&mut hash);
            let mut key = hash.finish();
            while self.heading(key).is_some() {
                key = key.wrapping_add(1);
            }
            self.sections.push(Group {
                key,
                heading: Heading::new(section, owner, revision, slot),
            });
        }
    }

    fn heading(&self, key: u64) -> Option<&Heading> {
        self.sections
            .iter()
            .find(|group| group.key == key)
            .map(|group| &group.heading)
    }

    fn event(&self, click: &str, account: u64) -> Option<Value> {
        self.sections
            .iter()
            .find_map(|group| group.heading.event(click, account))
    }
}

#[derive(Default)]
struct Orders {
    owners: Vec<(String, Order)>,
    priorities: Arc<Priorities>,
    revision: u64,
}

impl Orders {
    fn replace(&mut self, owner: &str, mut order: Order) -> bool {
        list_sections::assign_places(
            owner,
            &mut order.sections,
            self.revision.wrapping_add(1),
            self.owners
                .iter()
                .map(|(name, order)| (name.as_str(), order.sections.as_slice())),
        );
        match self.owners.iter().position(|(known, _)| known == owner) {
            Some(i) if self.owners[i].1 == order && !order.sections.iter().any(Section::interactive) => return false,
            Some(i) if order.empty() => {
                self.owners.remove(i);
            }
            Some(i) => self.owners[i].1 = order,
            None if order.empty() => return false,
            None => self.owners.push((owner.to_owned(), order)),
        }
        let mut priorities = Priorities::default();
        self.revision = self.revision.wrapping_add(1);
        for (_owner, order) in &self.owners {
            priorities.hidden.extend(&order.hidden);
            for id in &order.pinned {
                if !priorities.placements.contains_key(id) {
                    let next = priorities.pinned.len();
                    priorities.pinned.entry(*id).or_insert(next);
                }
            }
            #[cfg(any(test, all(windows, target_arch = "x86_64")))]
            priorities.add_sections(_owner, order, self.revision);
        }
        self.priorities = Arc::new(priorities);
        true
    }
}

static ORDERS: LazyLock<Mutex<Orders>> = LazyLock::new(Mutex::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);

fn orders() -> MutexGuard<'static, Orders> {
    ORDERS.lock().unwrap_or_else(|err| err.into_inner())
}

fn changed(orders: MutexGuard<'_, Orders>) {
    ACTIVE.store(!orders.owners.is_empty(), Ordering::Release);
    drop(orders);
    super::invalidate_channels();
    super::registry().scope_changed(Some(super::OnlyIn::Channels));
    super::queue_redraw();
}

pub(crate) fn set(owner: &str, payload: &Value) -> Result<(), String> {
    let order = Order::parse(payload)?;
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    let ready = native::ready();
    #[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
    let ready = cfg!(test);
    if !order.empty() && !ready {
        return Err("native channel list order is unavailable".into());
    }
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    if !order.sections.is_empty() && !native::sections_ready() {
        return Err("native channel sections are unavailable".into());
    }
    let mut orders = orders();
    let others: usize = orders
        .owners
        .iter()
        .filter(|(known, _)| known != owner)
        .map(|(_, other)| other.sections.len())
        .sum();
    if order.sections.len() + others > MAX_SECTIONS {
        return Err(format!("the channel list supports at most {MAX_SECTIONS} sections"));
    }
    if orders.replace(owner, order) {
        changed(orders);
    }
    Ok(())
}

pub(crate) fn clear_owner(owner: &str) {
    let mut orders = orders();
    if orders.replace(owner, Order::default()) {
        changed(orders);
    }
}

pub(super) fn clear_account() {
    let mut orders = orders();
    if !orders.owners.is_empty() {
        *orders = Orders::default();
        changed(orders);
    }
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn priorities() -> Option<Arc<Priorities>> {
    ACTIVE.load(Ordering::Acquire).then(|| Arc::clone(&orders().priorities))
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
pub(super) fn section_event(click: &str, account: u64) -> Option<Value> {
    orders().priorities.event(click, account)
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
pub(crate) fn section_click(point: Option<[f32; 2]>) -> String {
    orders().priorities.sections[0].heading.queued(point)
}

#[cfg(test)]
pub(crate) fn project(ids: &[u64]) -> Vec<u64> {
    native::tests::project_groups(ids, &[], &[])
}
