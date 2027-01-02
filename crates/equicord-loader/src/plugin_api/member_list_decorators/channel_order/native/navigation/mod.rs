//! The guild keybinds collect eligible channels from SidebarRow before
//! computing the next index. Keep their fixed prefix and eligibility,
//! reusing the order already produced by the visual list builder.

use std::mem::MaybeUninit;
use std::sync::Mutex;

use super::categories::Output;
use super::{Layout, List, Source};
use crate::plugin_api::member_list_decorators::MOST_ROWS;

mod locate;
mod unread;

trait Candidate: Copy {
    fn prefix(&self) -> Option<usize>;
    fn channel(&self) -> Option<u64>;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Destination {
    kind: u64,
    value: MaybeUninit<u64>,
}

impl Candidate for Destination {
    fn prefix(&self) -> Option<usize> {
        Some(usize::from(self.kind == 0))
    }

    fn channel(&self) -> Option<u64> {
        // SAFETY: both loops copy a live channel ID into this variant.
        (self.kind == 1).then(|| unsafe { self.value.assume_init() })
    }
}

// Indexed by the original source position. A channel can be visible in
// both a suggested run and its home category. Use its first visible slot.
#[derive(Default)]
pub(in super::super) struct Navigation(Mutex<Vec<(u64, usize)>>);

impl Navigation {
    #[cfg(test)]
    pub(super) fn traverse(&self, input: &[(u64, u64)]) -> Vec<(u64, u64)> {
        let mut rows: Vec<_> = input
            .iter()
            .map(|&(kind, id)| Destination {
                kind,
                value: MaybeUninit::new(id),
            })
            .collect();
        let mut output = List {
            capacity: rows.capacity(),
            data: rows.as_mut_ptr(),
            len: rows.len(),
        };
        // SAFETY: this test owns the initialized buffer, including its prefix.
        let _ = unsafe { self.apply(&mut output) };
        assert_eq!(output.data, rows.as_mut_ptr());
        assert_eq!(output.capacity, rows.capacity());
        rows[..output.len]
            .iter()
            .map(|item| (item.kind, unsafe { item.value.assume_init() }))
            .collect()
    }

    pub(super) unsafe fn project(
        &self,
        output: &mut Output,
        source: &Source,
        layout: &Layout,
        project: impl FnOnce(&mut Output),
    ) {
        // Reuse a single buffer. No lock or borrowed output may survive
        // across Phoenix's own vector growth during heading insertion.
        let mut slots = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        slots.clear();
        if source.len > MOST_ROWS {
            project(output);
            return;
        }
        slots.resize(source.len, (0, usize::MAX));
        // SAFETY: the original builder owns the paired vectors and each
        // channel row contains a checked source index in word one.
        let collect = |output: &mut Output, slots: &mut [(u64, usize)], visible| {
            for (rank, row) in unsafe { output.rows.contents()? }.iter().enumerate() {
                if row.tag() != layout.channel {
                    continue;
                }
                let index = unsafe { row.0[1].assume_init() };
                let (id, first) = slots.get_mut(index)?;
                if visible {
                    if *id == 0 {
                        return None;
                    }
                    *first = (*first).min(rank);
                } else {
                    *id = unsafe { layout.channel_id(source, index)? };
                }
            }
            Some(())
        };
        let before = collect(output, &mut slots, false);
        project(output);
        if before.is_some() && collect(output, &mut slots, true).is_some() {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = slots;
        }
    }

    unsafe fn apply<T: Candidate>(&self, output: &mut List<T>) -> Option<()> {
        let slots = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slots.is_empty() || output.len > slots.len() + 1 || output.capacity > isize::MAX as usize / size_of::<T>() {
            return None;
        }
        // SAFETY: the collector just returned an owned vector, still
        // private to the workspace. Leave fixed destinations intact.
        let rows = unsafe { output.contents()? };
        let fixed = rows.first()?.prefix()?;
        let mut source = slots.iter();
        // A cross-guild jump can check many other guilds first. Leave
        // those vectors untouched without allocating any scratch space.
        let mut keep = Vec::new();
        for row in &rows[fixed..] {
            let id = row.channel()?;
            if id == 0 {
                return None;
            }
            // The native voice predicate can omit rows. Any unknown ID or
            // out-of-order result invalidates the entire projection.
            let &(_, rank) = source.find(|&&(seen, _)| seen == id)?;
            if rank != usize::MAX {
                keep.push((rank, *row));
            }
        }
        keep.sort_unstable_by_key(|&(rank, _)| rank);
        let count = fixed + keep.len();
        for (slot, (_, row)) in rows[fixed..].iter_mut().zip(keep) {
            *slot = row;
        }
        output.len = count;
        Some(())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
unsafe fn project_result<T: Candidate>(out: *mut List<T>, result: *mut List<T>) {
    if out == result
        && !out.is_null()
        && out.is_aligned()
        && let Some(order) = super::super::priorities()
    {
        // SAFETY: the caller supplies the exclusive, just-returned vector.
        let _ = unsafe { order.navigation.apply(&mut *out) };
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn install(image: &super::Image, layout: &Layout) -> Result<(), String> {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    type Collect = extern "C-unwind" fn(*mut List<Destination>, *mut u8) -> *mut List<Destination>;
    static NATIVE: OnceLock<Collect> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    extern "C-unwind" fn collect(out: *mut List<Destination>, iter: *mut u8) -> *mut List<Destination> {
        let result = NATIVE.get().unwrap()(out, iter);
        if INSTALLED.load(Ordering::Acquire) {
            // SAFETY: both calls return the same exclusive destination
            // vector. No borrowed model or iterator state is retained.
            unsafe { project_result(out, result) };
        }
        result
    }

    if let Err(error) = unread::install(image) {
        crate::log(&format!("channel unread traversal unavailable: {error}"));
    }
    let (target, sites) = locate::collector(image, layout).ok_or("guild destination collector unavailable")?;
    // SAFETY: the verified builder takes the output and its iterator.
    NATIVE
        .set(unsafe { std::mem::transmute::<usize, Collect>(target) })
        .map_err(|_| "guild destination collector already installed")?;
    for site in sites {
        crate::utils::hook::replace_direct_call(image, site, target, collect as *const () as usize, || Ok(()))?;
    }
    INSTALLED.store(true, Ordering::Release);
    Ok(())
}
