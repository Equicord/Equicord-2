//! Project the completed pair of native entry and key vectors before list
//! layout. The builder appends thread rows after the parent and its details.

use std::mem::MaybeUninit;

use crate::utils::image::Image;

mod categories;
mod locate;
pub(super) mod navigation;
mod sections;

#[repr(C)]
struct Source {
    data: *const u8,
    len: usize,
}

#[repr(C)]
struct List<T> {
    capacity: usize,
    data: *mut T,
    len: usize,
}

#[repr(C)]
struct Entry([MaybeUninit<usize>; 3]);

struct Layout {
    stride: usize,
    id: usize,
    channel: u8,
    children: Vec<u8>,
}

impl Layout {
    unsafe fn record(&self, source: &Source, index: usize) -> Option<*const u8> {
        if index >= source.len || source.data.is_null() {
            return None;
        }
        let offset = index.checked_mul(self.stride)?;
        // SAFETY: the verified builder borrows the same source slice.
        Some(unsafe { source.data.add(offset) })
    }

    unsafe fn channel_id(&self, source: &Source, index: usize) -> Option<u64> {
        let record = unsafe { self.record(source, index)? };
        // SAFETY: the appender hashes the ID field of this source record.
        let id = unsafe { record.add(self.id).cast::<u64>().read_unaligned() };
        crate::plugin_api::extensions::is_snowflake(id).then_some(id)
    }
}

impl<T> List<T> {
    unsafe fn contents(&mut self) -> Option<&mut [T]> {
        if self.len > self.capacity
            || self.len > isize::MAX as usize / size_of::<T>()
            || self.data.is_null()
            || !self.data.is_aligned()
        {
            return None;
        }
        // SAFETY: the caller owns the two native vectors until this call
        // returns. Entry keeps all padding and variant-specific words opaque.
        Some(unsafe { std::slice::from_raw_parts_mut(self.data, self.len) })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::categories::{Categories, Output};
    use super::{Image, Layout, Source};
    use crate::utils::hook::replace_direct_call;

    // Forward all other words verbatim. The stack includes optional data.
    type Word = MaybeUninit<usize>;
    type Build = unsafe extern "C-unwind" fn(
        *mut Output,
        Word,
        Word,
        *const u8,
        usize,
        Word,
        Word,
        Word,
        Word,
        Word,
        Word,
    ) -> *mut Output;
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static BUILD: OnceLock<(Build, Categories, Layout)> = OnceLock::new();

    unsafe extern "C-unwind" fn build(
        out: *mut Output,
        a: Word,
        b: Word,
        data: *const u8,
        len: usize,
        c: Word,
        d: Word,
        e: Word,
        f: Word,
        g: Word,
        h: Word,
    ) -> *mut Output {
        let (native, categories, layout) = BUILD.get().unwrap();
        // SAFETY: the single builder call forwards all eleven words including
        // the original output and the channel records borrowed by the caller.
        let result = unsafe { native(out, a, b, data, len, c, d, e, f, g, h) };
        if result == out
            && !out.is_null()
            && let Some(order) = super::super::priorities()
        {
            // SAFETY: the verified output is two initialized, independent
            // vectors, still exclusively owned by this call's caller.
            let source = Source { data, len };
            unsafe {
                order.navigation.project(&mut *out, &source, layout, |output| {
                    categories.apply(output, &source, layout, &order);
                    super::sections::apply(categories, output, &source, layout, &order);
                });
            }
        }
        result
    }

    #[cfg(not(test))]
    pub(crate) fn sections_ready() -> bool {
        INSTALLED.load(Ordering::Acquire) && super::sections::ready()
    }

    #[cfg(not(test))]
    pub(crate) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire) && crate::components::gpui::surface_hooks::channel_rows_ready()
    }

    pub(crate) fn install(image: &Image) -> Result<usize, String> {
        if !crate::patches::declutter::channel_refresh_ready() {
            return Err("channel cache refresh unavailable".into());
        }
        let (append, layout) = super::locate::appender(image).ok_or("native channel entry groups unavailable")?;
        let (site, target, categories) =
            super::locate::categories(image, append, &layout).ok_or("native category or thread runs unavailable")?;
        if let Err(error) = super::sections::install(image, append, target, &categories) {
            crate::log(&format!("channel list sections: {error}"));
        }
        if let Err(error) = super::navigation::install(image, &layout) {
            crate::log(&format!("channel keyboard traversal unavailable: {error}"));
        }
        // SAFETY: the locator checks the direct call, source and output ABI.
        let original: Build = unsafe { std::mem::transmute(target) };
        replace_direct_call(image, site, target, build as *const () as usize, || {
            BUILD
                .set((original, categories, layout))
                .map_err(|_| "channel list builder already installed")
        })?;
        INSTALLED.store(true, Ordering::Release);
        Ok(target)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use win64::install;
#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(crate) use win64::{ready, sections_ready};

#[cfg(test)]
#[test]
fn locates_only_native_channel_and_suggestion_appends() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let (target, layout) = locate::appender(&image).expect("native guild channel list entries");
    assert_eq!(image.callers(target).len(), 3);
    assert!(!layout.children.is_empty());
    assert!(!layout.children.contains(&layout.channel));
    // A thread uses the same decorated GPUI row as its parent. Verify the
    // thread classifier used in the native accessibility list also reaches
    // that row before both ch-wrap identity writes.
    let (_, _, categories) = locate::categories(&image, target, &layout).unwrap();
    let rows = crate::patches::locate::functions_referencing(&image, b"ch-wrap");
    assert_eq!(rows.len(), 1);
    let row = *rows.first().unwrap();
    let (_, end) = image.function_bounds(row).unwrap();
    let predicate = image
        .calls_in(row, end)
        .into_iter()
        .find(|call| call.1 == categories.thread)
        .unwrap()
        .0;
    let keys: Vec<_> = image
        .find(b"ch-wrap")
        .into_iter()
        .flat_map(|label| image.lea_refs(label))
        .filter(|&site| image.function_start(site) == Some(row))
        .collect();
    assert!(keys.len() >= 2 && keys.iter().all(|&site| site > predicate));
}

#[cfg(test)]
pub(super) mod tests {
    use serde_json::json;

    use super::super::{clear_account, clear_owner, project, set};
    use super::*;

    pub(super) extern "C-unwind" fn plain_channel(_: *const u8) -> u8 {
        0
    }

    impl<T> List<T> {
        fn storage(space: &mut [T]) -> Self {
            Self {
                capacity: space.len(),
                data: space.as_mut_ptr(),
                len: 0,
            }
        }

        fn push(&mut self, item: T) {
            assert!(self.len < self.capacity);
            // SAFETY: these tests own the preallocated storage through the last read.
            unsafe { self.data.add(self.len).write(item) };
            self.len += 1;
        }
    }

    pub(in super::super) fn project_groups(ids: &[u64], starts: &[usize], details: &[usize]) -> Vec<u64> {
        let layout = Layout {
            stride: 8,
            id: 0,
            channel: 2,
            children: vec![3],
        };
        let source = Source {
            data: ids.as_ptr().cast(),
            len: ids.len(),
        };
        let count = ids.len() + starts.len() + details.len();
        let mut entries: Vec<_> = (0..count).map(|_| Entry([MaybeUninit::uninit(); 3])).collect();
        let mut hashes = vec![0; count];
        let mut rows = List::storage(&mut entries);
        let mut keys = List::storage(&mut hashes);
        let row = |kind: usize, index| {
            Entry([
                MaybeUninit::new(kind.to_le()),
                MaybeUninit::new(index),
                MaybeUninit::uninit(),
            ])
        };
        for (i, &id) in ids.iter().enumerate() {
            if starts.contains(&i) {
                rows.push(row(1, i));
                keys.push(0);
            }
            rows.push(row(2, i));
            keys.push(id);
            if details.contains(&i) {
                rows.push(row(3, i));
                keys.push(id + 1);
            }
        }
        let mut output = categories::Output { rows, keys };
        let categories = categories::Categories {
            heading: 4,
            summary: 5,
            thread: plain_channel as *const () as usize,
        };
        if let Some(order) = super::super::priorities() {
            // SAFETY: this fixture owns the initialized rows, keys and source.
            unsafe { categories.apply(&mut output, &source, &layout, &order) };
        }
        assert_eq!(output.rows.len, output.keys.len);
        hashes.truncate(output.keys.len);
        for (entry, &key) in entries.iter().zip(&hashes) {
            // SAFETY: the test initialized both words of each written entry.
            let [kind, index] = unsafe { [entry.0[0].assume_init(), entry.0[1].assume_init()] };
            assert_eq!(
                key,
                match usize::from_le(kind) {
                    1 => 0,
                    2 => ids[index],
                    3 => ids[index] + 1,
                    _ => unreachable!(),
                }
            );
        }
        hashes
    }

    #[test]
    fn channel_order_keeps_details_keys_and_category_boundaries() {
        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        let a = 123456789012345670u64;
        let [b, c, d, e] = [a + (1 << 32), a + 4, a + 6, a + 8];
        let ids = [a, b, c, d, e];
        let pin = |ids: &[u64]| json!({"pinned":ids.iter().map(u64::to_string).collect::<Vec<_>>()});
        set("One", &pin(&[e, c])).unwrap();
        set("Two", &pin(&[d, c, b])).unwrap();
        assert_eq!(project(&ids), [e, c, d, b, a]);
        assert_eq!(
            project_groups(&ids, &[3], &[0, 2, 4]),
            [c, c + 1, b, a, a + 1, 0, e, e + 1, d]
        );
        set("Two", &json!({"hidden":[c.to_string()]})).unwrap();
        assert_eq!(project_groups(&ids, &[3], &[0, 2, 4]), [a, a + 1, b, 0, e, e + 1, d]);
        assert!(set("One", &pin(&[a, a])).is_err());
        assert!(set("Two", &json!({"sections":[{}]})).is_err());
        assert_eq!(project(&ids), [e, a, b, d]);
        clear_owner("Two");
        assert_eq!(project(&ids), [e, c, a, b, d]);
        clear_account();
        assert_eq!(project(&ids), ids);
    }
}
