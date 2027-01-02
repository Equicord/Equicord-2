//! Category headings can carry their own voice summary. Keep the entire
//! native run together and stop at every fixed or unrecognized row.

use std::ops::Range;

use super::super::Priorities;
use super::{Entry, Layout, List, Source};

pub(super) struct Categories {
    pub(super) heading: u8,
    pub(super) summary: u8,
    pub(super) thread: usize,
}

// Phoenix maps a thread to the preceding channel in its source slice.
// A pinned or suggested group can also start with an isolated thread.
pub(super) struct Family {
    pub(super) id: u64,
    pub(super) isolated_thread: bool,
    head: Range<usize>,
    threads: Vec<(u64, Range<usize>)>,
}

impl Family {
    pub(super) fn range(&self) -> Range<usize> {
        self.head.start..self.threads.last().map_or(self.head.end, |(_, run)| run.end)
    }
}

#[repr(C)]
pub(super) struct Output {
    pub(super) rows: List<Entry>,
    pub(super) keys: List<u64>,
}

impl Entry {
    pub(super) fn tag(&self) -> u8 {
        // SAFETY: every row variant initializes at least its discriminant.
        unsafe { self.0.as_ptr().cast::<u8>().read() }
    }
}

impl Categories {
    pub(super) unsafe fn families(
        &self,
        source: &Source,
        layout: &Layout,
        rows: &[Entry],
        at: &mut usize,
    ) -> Option<Vec<Family>> {
        // SAFETY: the native accessibility mapper uses this one-argument
        // predicate on the same channel records as the list builder.
        let is_thread: unsafe extern "C-unwind" fn(*const u8) -> u8 = unsafe { std::mem::transmute(self.thread) };
        let mut families: Vec<Family> = Vec::new();
        while let Some(row) = rows.get(*at).filter(|r| r.tag() == layout.channel) {
            // SAFETY: the channel variant contains its source index in word one.
            let index = unsafe { row.0[1].assume_init() };
            let id = unsafe { layout.channel_id(source, index)? };
            let thread = match unsafe { is_thread(layout.record(source, index)?) } {
                0 => false,
                1 => true,
                _ => return None,
            };
            let start = *at;
            *at += 1;
            while rows.get(*at).is_some_and(|r| layout.children.contains(&r.tag())) {
                *at += 1;
            }
            if thread && let Some(parent) = families.last_mut().filter(|p| !p.isolated_thread) {
                parent.threads.push((id, start..*at));
            } else {
                families.push(Family {
                    id,
                    isolated_thread: thread,
                    head: start..*at,
                    threads: Vec::new(),
                });
            }
        }
        Some(families)
    }

    unsafe fn project(
        &self,
        source: &Source,
        layout: &Layout,
        rows: &[Entry],
        order: &Priorities,
    ) -> Option<Vec<usize>> {
        let rank = |id: &u64| order.pinned.get(id).copied().unwrap_or(usize::MAX);
        let channels = |at: &mut usize, output: &mut Vec<usize>| {
            let mut families = unsafe { self.families(source, layout, rows, at)? };
            // Leave standalone thread entries at the start of fixed groups.
            families.sort_by_key(|f| (!f.isolated_thread, rank(&f.id)));
            for mut family in families {
                if order.hidden.contains(&family.id) {
                    continue;
                }
                output.extend(family.head);
                family.threads.sort_by_key(|(id, _)| rank(id));
                for (id, run) in family.threads {
                    if !order.hidden.contains(&id) {
                        output.extend(run);
                    }
                }
            }
            Some(())
        };
        let mut projection = Vec::with_capacity(rows.len());
        let mut runs = Vec::new();
        let mut i = 0;
        while i < rows.len() {
            let tag = rows[i].tag();
            if tag == layout.channel {
                channels(&mut i, &mut projection)?;
                continue;
            }
            if tag != self.heading {
                projection.push(i);
                i += 1;
                continue;
            }
            while i < rows.len() && rows[i].tag() == self.heading {
                // SAFETY: only the confirmed heading and summary variants
                // use this field as the original category's source index.
                let index = unsafe { rows[i].0[1].assume_init() };
                let id = unsafe { layout.channel_id(source, index)? };
                let mut category = vec![i];
                i += 1;
                channels(&mut i, &mut category)?;
                if let Some(summary) = rows.get(i).filter(|r| r.tag() == self.summary) {
                    if unsafe { summary.0[1].assume_init() } != index {
                        return None;
                    }
                    category.push(i);
                    i += 1;
                }
                if !order.hidden.contains(&id) {
                    runs.push((rank(&id), category));
                }
            }
            runs.sort_by_key(|(rank, _)| *rank);
            for (_, run) in runs.drain(..) {
                projection.extend(run);
            }
        }
        (!projection.iter().copied().eq(0..rows.len())).then_some(projection)
    }

    pub(super) unsafe fn apply(&self, output: &mut Output, source: &Source, layout: &Layout, order: &Priorities) {
        if output.rows.len != output.keys.len {
            return;
        }
        // SAFETY: Phoenix returned both allocations to the caller and has
        // not consumed either one. Each key belongs to the row at its index.
        let (Some(rows), Some(keys)) = (unsafe { (output.rows.contents(), output.keys.contents()) }) else {
            return;
        };
        let Some(indices) = (unsafe { self.project(source, layout, rows, order) }) else {
            return;
        };
        // Entries hold indices and variant-specific flags. Leave padding
        // uninitialized and preserve the original, separate allocations.
        let kept: Vec<_> = indices.into_iter().map(|i| (rows[i].0, keys[i])).collect();
        let len = kept.len();
        for (i, (entry, key)) in kept.into_iter().enumerate() {
            rows[i].0 = entry;
            keys[i] = key;
        }
        output.rows.len = len;
        output.keys.len = len;
    }
}

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use super::*;

    #[test]
    fn channel_order_locates_the_category_builder_and_parallel_output() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let (append, layout) = super::super::locate::appender(&image).unwrap();
        let (site, target, tags) = super::super::locate::categories(&image, append, &layout).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "channel_categories");
        pins.address("builder", target);
        pins.address("thread_predicate", tags.thread);
        pins.address("call", site);
        pins.pin("heading", crate::utils::pins::Index(tags.heading as usize));
        pins.pin("summary", crate::utils::pins::Index(tags.summary as usize));
    }

    #[test]
    fn channel_order_moves_complete_categories_without_crossing_pinned_suggested_or_active_groups() {
        const HEADING: usize = 1;
        const CHANNEL: usize = 2;
        const DETAIL: usize = 3;
        const SUMMARY: usize = 4;
        const FIXED: usize = 5;
        let categories = Categories {
            heading: HEADING as u8,
            summary: SUMMARY as u8,
            thread: super::super::tests::plain_channel as *const () as usize,
        };
        let layout = Layout {
            stride: 8,
            id: 0,
            channel: CHANNEL as u8,
            children: vec![DETAIL as u8],
        };
        let a = 123456789012345670u64;
        // The completed list includes category and channel entries. Their
        // IDs must be distinct, even when both occur in multiple groups.
        let ids = [a, a + (1 << 32), a + 2, a + 3, a + 4, a + 5, a + 6, a + 7];
        let source = Source {
            data: ids.as_ptr().cast(),
            len: ids.len(),
        };
        let input = [
            (FIXED, 0),
            (CHANNEL, 4),
            (HEADING, 0),
            (CHANNEL, 5),
            (DETAIL, 5),
            (SUMMARY, 0),
            (HEADING, 1),
            (CHANNEL, 6),
            (HEADING, 2),
            (CHANNEL, 7),
            (DETAIL, 7),
            (FIXED, 0),
            (CHANNEL, 5),
            (FIXED, 0),
            (HEADING, 3),
            (FIXED, 0),
            (CHANNEL, 4),
        ];
        let mut rows = input.map(|(kind, index)| {
            Entry([
                MaybeUninit::new(kind.to_le()),
                MaybeUninit::new(index),
                MaybeUninit::uninit(),
            ])
        });
        let mut keys: Vec<_> = (0..rows.len() as u64).collect();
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
        let order = Priorities {
            pinned: [(ids[3], 0), (ids[1], 1), (ids[2], 2)].into(),
            hidden: [ids[2]].into(),
            ..Priorities::default()
        };
        // SAFETY: the test owns both vector buffers and the checked source.
        unsafe { categories.apply(&mut output, &source, &layout, &order) };
        assert_eq!(output.rows.len, output.keys.len);
        assert_eq!(
            &keys[..output.keys.len],
            &[0, 1, 6, 7, 2, 3, 4, 5, 11, 12, 13, 14, 15, 16]
        );
        for (i, key) in keys.iter().take(output.keys.len).enumerate() {
            let (tag, index) = input[*key as usize];
            assert_eq!(rows[i].tag(), tag as u8);
            // SAFETY: both words were initialized in each test row.
            assert_eq!(unsafe { rows[i].0[1].assume_init() }, index);
        }
        rows[7].0[1] = MaybeUninit::new(1);
        let broken = &rows[..output.rows.len];
        assert!(unsafe { categories.project(&source, &layout, broken, &order) }.is_none());
    }
}
