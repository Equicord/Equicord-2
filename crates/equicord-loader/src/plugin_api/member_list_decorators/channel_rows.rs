//! Phoenix's retained channel list builds its rows in Leyline. The channel
//! key and the row interaction key carry the same snowflake. Attach the
//! hosted content once, when the fully assembled row receives that key.

use std::ops::ControlFlow;

use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

fn writes_key(image: &Image, setter: usize) -> bool {
    let Some((start, end)) = image.function_bounds(setter) else {
        return false;
    };
    let mut writes = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Store { src, mem, size: 8, .. } = ins.op
            && let Value::Argument(arg @ 1..=3) = state.operand(src)
        {
            writes.push((arg, mem.base, mem.accessed()));
        }
        ControlFlow::Continue(())
    });
    // Interactivity retains the key as a string slice followed by its ID.
    writes.windows(3).any(|parts| {
        let [(1, Some(a), name), (2, Some(b), len), (3, Some(c), id)] = parts else {
            return false;
        };
        a == b && b == c && *len == name + 8 && *id == len + 8
    })
}

pub(super) fn locate(image: &Image) -> Result<(usize, usize, usize), String> {
    let rows = functions_referencing(image, b"channel-row");
    let actions = functions_referencing(image, b"ch-actions-line");
    let mut builders = rows.intersection(&actions);
    let &builder = builders.next().ok_or("no retained channel row")?;
    if builders.next().is_some() {
        return Err("ambiguous retained channel row".into());
    }
    let (start, end) = image.function_bounds(builder).ok_or("no channel row bounds")?;
    let mut keys = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        let Op::Call(Target::Direct(target)) = ins.op else {
            return ControlFlow::Continue(());
        };
        if let Value::Address(name) = state.argument(1)
            && let Value::Constant(len @ 2..=3) = state.argument(2)
            && let id @ Value::Loaded {
                from: Holder::Argument(0),
                size: 8,
                ..
            } = state.argument(3)
            && let Some(key @ (b"ch" | b"row")) = image.read(name, len as usize)
        {
            keys.push((key, id, ins.at, target));
        }
        ControlFlow::Continue(())
    });
    let [(b"ch", channel, _, identity), (b"row", row, site, setter)] = keys[..] else {
        return Err("no unique channel and row key pair".into());
    };
    let calls = image.callees(setter, Callees::CALLS);
    // Both setters first make the same Leyline box unique before modifying it.
    if channel != row
        || !calls
            .first()
            .is_some_and(|unique| image.callees(identity, Callees::CALLS).contains(unique))
        || !writes_key(image, setter)
    {
        return Err("unverified channel row key setter".into());
    }
    arguments::forwards(image, setter, 4).map_err(|why| why.describe("channel row key setter"))?;
    let Value::Loaded { offset, .. } = channel else {
        return Err("no channel key field".into());
    };
    Ok((
        site,
        setter,
        usize::try_from(offset).map_err(|_| "invalid channel key field")?,
    ))
}

fn category(image: &Image) -> Result<(usize, usize), String> {
    let rows = functions_referencing(image, b"cat-row");
    let items = functions_referencing(image, b"cat-item");
    let add = functions_referencing(image, b"cat-add-glyph");
    let builders: Vec<_> = rows.intersection(&items).copied().filter(|f| add.contains(f)).collect();
    let [start] = builders[..] else {
        return Err("no unique retained category row".into());
    };
    let (_, end) = image.function_bounds(start).ok_or("no category bounds")?;
    let mut keys = Vec::new();
    let mut rows = Vec::new();
    // The heading and its add button use the same category snowflake. The
    // finished row passes a reference to it into the cat:{id} formatter.
    flow::walk::<()>(image, start, end, |ins, state| {
        let Op::Call(Target::Direct(target)) = ins.op else {
            return ControlFlow::Continue(());
        };
        if let Value::Address(name) = state.argument(1)
            && let Value::Constant(len @ (3 | 7)) = state.argument(2)
            && let Some(label @ (b"cat" | b"cat-add")) = image.read(name, len as usize)
        {
            keys.push((label, state.argument(3), target));
        }
        if let id @ Value::Loaded {
            from: Holder::Argument(0),
            size: 8,
            ..
        } = state.pointee(state.argument(1))
            && let Some((first, last)) = image.function_bounds(target)
            && flow::references(image, first, last)
                .iter()
                .any(|&(_, at)| image.read(at + 1, 4) == Some(b"cat:"))
        {
            rows.push((id, ins.at, target));
        }
        ControlFlow::Continue(())
    });
    let ([(b"cat", heading, first), (b"cat-add", button, second)], [(id, site, setter)]) = (&keys[..], &rows[..])
    else {
        return Err("missing category heading or row identity".into());
    };
    if heading != button || heading != id || first != second || image.only_caller(*setter) != Some(*site) {
        return Err("unverified category row identity".into());
    }
    arguments::forwards(image, *setter, 2).map_err(|why| why.describe("category row setter"))?;
    Ok((*site, *setter))
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use crate::components::gpui;
    use crate::plugin_api::{extensions, member_list_decorators::rows, message_decorations};
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::Image;

    static SETTER: AtomicUsize = AtomicUsize::new(0);
    static CATEGORY: AtomicUsize = AtomicUsize::new(0);
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    #[cfg(not(test))]
    pub(crate) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire)
    }

    extern "C-unwind" fn keyed(node: usize, name: *const u8, len: usize, channel: u64) -> usize {
        type SetKey = extern "C-unwind" fn(usize, *const u8, usize, u64) -> usize;
        // SAFETY: the verified call consumes one Leyline box and returns the
        // owned box after setting its (name, channel) interaction key.
        let original: SetKey = unsafe { std::mem::transmute(SETTER.load(Ordering::Acquire)) };
        let node = original(node, name, len, channel);
        decorate(node, channel)
    }

    extern "C-unwind" fn category(node: usize, id: *const u64) -> usize {
        type SetKey = extern "C-unwind" fn(usize, *const u64) -> usize;
        // SAFETY: the verified category row formatter borrows this ID on
        // its caller's stack and returns the owned row with its key set.
        let channel = unsafe { id.read_unaligned() };
        let original: SetKey = unsafe { std::mem::transmute(CATEGORY.load(Ordering::Acquire)) };
        decorate(original(node, id), channel)
    }

    fn decorate(node: usize, channel: u64) -> usize {
        if node == 0 || !rows::channels_active() || !gpui::is_ready() || !extensions::is_snowflake(channel) {
            return node;
        }
        message_decorations::append_keyed_view(node, channel, rows::render_channel)
    }

    pub(crate) fn install(image: &Image) -> Result<usize, String> {
        if !message_decorations::hosts_views() {
            return Err("Leyline view hosting unavailable".into());
        }
        if !crate::patches::declutter::channel_refresh_ready() {
            return Err("retained channel refresh unavailable".into());
        }
        let (site, setter, id) = super::locate(image)?;
        if let Some(row) = image.function_start(site)
            && let Err(error) = super::super::channel_icons::install(image, row, id)
        {
            crate::log(&format!("channel leading icons unavailable: {error}"));
        }
        replace_direct_call(image, site, setter, keyed as *const () as usize, || {
            SETTER.store(setter, Ordering::Release);
            Ok(())
        })?;
        let category_hook = super::category(image).and_then(|(site, setter)| {
            replace_direct_call(image, site, setter, category as *const () as usize, || {
                CATEGORY.store(setter, Ordering::Release);
                Ok(())
            })
        });
        if let Err(error) = category_hook {
            crate::log(&format!("channel list category decorations: {error}"));
        }
        INSTALLED.store(true, Ordering::Release);
        Ok(site)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use win64::install;
#[cfg(all(windows, target_arch = "x86_64", not(test)))]
pub(super) use win64::ready;

#[cfg(test)]
#[test]
fn retained_channel_actions_use_the_same_id_as_the_row() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let (site, setter, _) = locate(&image).expect("retained channel row");
    assert!(image.callers(setter).contains(&site));
    let builder = image.function_start(site).unwrap();
    assert!(functions_referencing(&image, b"ch-actions-slot").contains(&builder));
    assert!(!functions_referencing(&image, b"cat-item").contains(&builder));
}

#[cfg(test)]
#[test]
fn retained_category_actions_use_the_same_id_as_the_heading() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (site, setter) = category(&image).expect("retained category row");
    assert_eq!(image.only_caller(setter), Some(site));
    assert_ne!(
        image.function_start(site),
        image.function_start(locate(&image).unwrap().0)
    );
    let mut pins = crate::utils::pins::Pins::open(&image, "category_heading");
    pins.address("key_call", site);
    pins.address("key", setter);
}
