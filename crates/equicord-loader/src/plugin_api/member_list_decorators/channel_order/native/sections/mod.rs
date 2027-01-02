//! Extra headings use the native list's standalone section variant. The
//! parallel key identifies each heading. No channel or category ID is made up.

use std::ops::Range;

use super::super::Priorities;
use super::categories::{Categories, Output};
use super::{Entry, Layout, List, Source};

mod locate;
#[cfg(all(windows, target_arch = "x86_64"))]
mod render;
#[cfg(test)]
mod tests;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use render::install;
#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(super) use render::ready;

#[derive(Debug, PartialEq, Eq)]
enum Slot {
    Native(usize),
    Heading(usize),
}

#[derive(Default)]
struct Group {
    parent: Option<usize>,
    children: Vec<(usize, Range<usize>)>,
    conflict: bool,
}

impl Group {
    fn add(&mut self, parent: usize, rank: usize, child: Range<usize>) {
        if *self.parent.get_or_insert(parent) != parent || self.children.iter().any(|(r, _)| *r == rank) {
            self.conflict = true;
        }
        self.children.push((rank, child));
    }
}

unsafe fn project(
    categories: &Categories,
    rows: &[Entry],
    keys: &[u64],
    source: &Source,
    layout: &Layout,
    order: &Priorities,
) -> Option<Vec<Slot>> {
    if rows.len() != keys.len() || order.sections.is_empty() {
        return None;
    }
    let mut groups: Vec<_> = order.sections.iter().map(|_| Group::default()).collect();
    let mut insertions = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if rows[i].tag() != categories.heading {
            i += 1;
            continue;
        }
        let parent = i;
        i += 1;
        let mut insert = i;
        for family in unsafe { categories.families(source, layout, rows, &mut i)? } {
            if family.isolated_thread {
                continue;
            }
            let range = family.range();
            if order.pinned.contains_key(&family.id) {
                insert = range.end;
            } else if let Some(&(group, rank)) = order.placements.get(&family.id) {
                groups[group].add(parent, rank, range);
            }
        }
        insertions.push((parent, insert));
    }
    // Group only siblings. If a request spans native categories, leave
    // every affected run in place. A voice summary or fixed row ends a run.
    let mut moved = vec![false; rows.len()];
    let mut additions = Vec::new();
    for (parent, at) in insertions {
        for (index, group) in groups.iter_mut().enumerate() {
            if group.conflict || group.parent != Some(parent) {
                continue;
            }
            let section = &order.sections[index];
            if keys.contains(&section.key) {
                continue;
            }
            additions.push((at, Slot::Heading(index)));
            group.children.sort_unstable_by_key(|(rank, _)| *rank);
            for (_, child) in group.children.drain(..) {
                moved[child.clone()].fill(true);
                if !section.heading.collapsed {
                    additions.extend(child.map(|i| (at, Slot::Native(i))));
                }
            }
        }
    }
    if additions.is_empty() {
        return None;
    }
    let mut additions = additions.into_iter().peekable();
    let mut slots = Vec::with_capacity(rows.len() + groups.len());
    for (i, taken) in moved.into_iter().enumerate() {
        while let Some((_, slot)) = additions.next_if(|(at, _)| *at == i) {
            slots.push(slot);
        }
        if !taken {
            slots.push(Slot::Native(i));
        }
    }
    additions.next().is_none().then_some(slots)
}

impl Entry {
    fn heading(tag: u8) -> Self {
        let mut words = [std::mem::MaybeUninit::new(0); 3];
        words[0].write(usize::from(tag).to_le());
        Self(words)
    }
}

impl<T> List<T> {
    unsafe fn push_native(&mut self, value: T, grow: usize) {
        if self.len == self.capacity {
            // SAFETY: the original appender calls this vector's own grow_one
            // with its header, exactly when the current allocation is full.
            let reserve: unsafe extern "C-unwind" fn(*mut Self) = unsafe { std::mem::transmute(grow) };
            unsafe { reserve(self) };
        }
        // SAFETY: the fresh pointer has room for at least one more entry.
        unsafe { self.data.add(self.len).write(value) };
        self.len += 1;
    }
}

unsafe fn replace(output: &mut Output, slots: &[Slot], order: &Priorities, tag: u8, grow: [usize; 2]) {
    // SAFETY: these are the two parallel, exclusively borrowed vectors.
    let (Some(rows), Some(keys)) = (unsafe { (output.rows.contents(), output.keys.contents()) }) else {
        return;
    };
    let mut next = Vec::with_capacity(slots.len());
    for slot in slots {
        next.push(match *slot {
            Slot::Native(i) => (Entry(rows[i].0), keys[i]),
            Slot::Heading(i) => (Entry::heading(tag), order.sections[i].key),
        });
    }
    // The entries and keys contain no owned data. Copy them before growing
    // either vector, then leave both allocations under Phoenix's ownership.
    output.rows.len = 0;
    output.keys.len = 0;
    for (row, key) in next {
        unsafe {
            output.rows.push_native(row, grow[0]);
            output.keys.push_native(key, grow[1]);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) unsafe fn apply(
    categories: &Categories,
    output: &mut Output,
    source: &Source,
    layout: &Layout,
    order: &Priorities,
) {
    if order.sections.is_empty() {
        return;
    }
    let Some(slots) = render::slots() else { return };
    // SAFETY: the builder still owns both buffers and the source is
    // borrowed until it hands the final output back to its caller.
    let (Some(rows), Some(keys)) = (unsafe { (output.rows.contents(), output.keys.contents()) }) else {
        return;
    };
    if let Some(projection) = unsafe { project(categories, rows, keys, source, layout, order) } {
        unsafe { replace(output, &projection, order, slots.tag, slots.grow) };
    }
}
