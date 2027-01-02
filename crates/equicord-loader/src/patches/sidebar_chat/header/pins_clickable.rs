use std::ops::ControlFlow;
use std::{ffi::c_void, mem::MaybeUninit};

use iced_x86::{Mnemonic, Register};

use crate::api::SharedString;
use crate::components::gpui::Gpui;
use crate::patches::locate::{functions_referencing, x86_code};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Target};

const ID: &[u8] = b"app-chat-pins";
const LABEL: &[u8] = b"PINNED_MESSAGES";
const WORKSPACE: &[u8] = b"discord_desktop_workspace::workspace::Workspace";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Build {
    tooltip: usize,
    tooltip_key: u64,
    builder: usize,
    installer: usize,
    install_site: usize,
    size: usize,
    icon: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Listener {
    offset: usize,
    release: usize,
    allocator: usize,
    borrowed: usize,
    consuming: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Dispatch {
    anchor: usize,
    site: usize,
    target: usize,
}

fn exact_id(image: &Image, address: usize) -> bool {
    let badge = b"app-chat-pins-badge";
    image.read(address, ID.len()) == Some(ID) && image.read(address, badge.len()) != Some(badge.as_slice())
}

fn stock_build(image: &Image, header: usize) -> Result<Build, String> {
    let (start, end) = image.function_bounds(header).ok_or("missing sidebar header bounds")?;
    let mut tooltips = Vec::new();
    let mut buttons = Vec::new();
    let mut copies = Vec::new();
    let mut found = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        let Op::Call(Target::Direct(target)) = ins.op else {
            return ControlFlow::Continue(());
        };
        let [Value::Stack(out), second, third, fourth] = [0, 1, 2, 3].map(|n| state.argument(n)) else {
            return ControlFlow::Continue(());
        };
        match (second, third, fourth) {
            (Value::Address(key), Value::Constant(len), Value::Constant(hash))
                if len == LABEL.len() as u64 && image.read(key, LABEL.len()) == Some(LABEL) =>
            {
                tooltips.push((ins.at, out, target, hash));
            }
            (Value::Address(id), Value::Constant(len), Value::Constant(icon))
                if len == ID.len() as u64 && exact_id(image, id) =>
            {
                let app = Value::Loaded {
                    from: Holder::Argument(3),
                    offset: 0,
                    size: 8,
                };
                if state.argument(8) != app || icon > u16::MAX as u64 {
                    return ControlFlow::Continue(());
                }
                if let Some(&(_, _, tooltip, hash)) = tooltips
                    .iter()
                    .rev()
                    .find(|&&(at, label, ..)| at < ins.at && state.argument(4) == Value::Stack(label))
                {
                    buttons.push((ins.at, out, target, tooltip, hash, icon as usize));
                }
            }
            (Value::Stack(src), Value::Constant(size), _) if out != src && (0x100..=0x800).contains(&size) => {
                if let Some(&(_, _, builder, tooltip, hash, icon)) = buttons
                    .iter()
                    .rev()
                    .find(|&&(at, storage, ..)| at < ins.at && storage == src)
                {
                    copies.push((ins.at, out, builder, tooltip, hash, icon, size as usize));
                }
            }
            (Value::Stack(button), Value::Stack(capture), _)
                if out != button && out != capture && button != capture =>
            {
                if let Some(&(_, _, builder, tooltip, hash, icon, size)) = copies
                    .iter()
                    .rev()
                    .find(|&&(at, copy, ..)| at < ins.at && copy == button)
                    && listener(image, target, size).is_some()
                {
                    found.push(Build {
                        tooltip,
                        tooltip_key: hash,
                        builder,
                        installer: target,
                        install_site: ins.at,
                        size,
                        icon,
                    });
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    found.sort_unstable_by_key(|build| (build.builder, build.installer));
    found.dedup();
    choose(found, Survivors::One, Ok).named("stock sidebar Pins Clickable")
}

fn listener(image: &Image, installer: usize, size: usize) -> Option<Listener> {
    let (start, end) = image.function_bounds(installer)?;
    let mut allocations = Vec::new();
    let mut releases = Vec::new();
    let mut data = Vec::new();
    let mut tables = Vec::new();
    let mut copies = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        match ins.op {
            Op::Call(Target::Direct(call)) => {
                if state.argument(0) == Value::Constant(48) && state.argument(1) == Value::Constant(8) {
                    allocations.push(call);
                }
                if let Value::Offset {
                    from: Holder::Argument(1),
                    offset,
                } = state.argument(0)
                {
                    releases.push((ins.at, offset, call));
                }
                if [0, 1, 2].map(|n| state.argument(n))
                    == [Value::Argument(0), Value::Argument(1), Value::Constant(size as u64)]
                {
                    copies.push(ins.at);
                }
            }
            Op::Store { src, mem, size: 8, .. }
                if mem.base.is_some_and(|base| state.value(base) == Value::Argument(1)) =>
            {
                let offset = mem.accessed();
                match state.operand(src) {
                    Value::Returned(Some(call)) if allocations.contains(&call) => data.push((ins.at, offset, call)),
                    Value::Address(address) => tables.push((ins.at, offset, address)),
                    _ => {}
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });

    releases.sort_unstable();
    releases.dedup();
    data.sort_unstable();
    data.dedup();
    let mut found = Vec::new();
    for (at, slot, table) in tables {
        let offset = slot.checked_sub(8)?;
        let allocators: Vec<_> = data
            .iter()
            .filter(|&&(site, field, _)| site < at && field == offset)
            .collect();
        let [&(_, _, allocator)] = allocators[..] else { continue };
        if offset < 0 || offset as usize + 16 > size || !copies.iter().any(|&site| site > at) {
            continue;
        }
        let mut release = releases
            .iter()
            .filter(|&&(site, field, _)| site < at && field == offset);
        let Some(&(_, _, release_fn)) = release.next() else {
            continue;
        };
        if release.next().is_some()
            || image.read_uint(table + 8, 8) != Some(32)
            || image.read_uint(table + 16, 8) != Some(8)
        {
            continue;
        }
        let consuming = image.slot(table + 24, Slots::InCode)?;
        let borrowed = image.slot(table + 32, Slots::InCode)?;
        if image.slot(table + 40, Slots::InCode) != Some(borrowed)
            || !image.callees(consuming, Callees::DIRECT).contains(&borrowed)
        {
            continue;
        }
        found.push(Listener {
            offset: offset as usize,
            release: release_fn,
            allocator,
            borrowed,
            consuming,
        });
    }
    found.dedup();
    choose(found, Survivors::One, Ok)
        .named("native Pins Bounds listener")
        .ok()
}

fn bounds_consumer(image: &Image, anchor: usize) -> bool {
    let (max_x, max_y) = match image.callees(anchor, Callees::DIRECT).as_slice() {
        [x, y, ..] => (*x, *y),
        _ => return false,
    };
    [(max_x, 0, 8), (max_y, 4, 12)]
        .into_iter()
        .all(|(entry, origin, length)| {
            let body = x86_code(image, entry, entry + 16);
            [(Mnemonic::Movss, origin), (Mnemonic::Addss, length)]
                .into_iter()
                .all(|(mnemonic, offset)| {
                    body.iter().any(|ins| {
                        ins.mnemonic() == mnemonic
                            && ins.memory_base() == Register::RCX
                            && ins.memory_displacement64() == offset
                    })
                })
        })
}

fn inner_dispatch(image: &Image, borrowed: usize) -> Option<Dispatch> {
    let (start, end) = image.function_bounds(borrowed)?;
    let mut anchors = Vec::new();
    let mut updates = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op {
            if state.argument(0) == Value::Argument(1) && bounds_consumer(image, target) {
                anchors.push(target);
            }
            if state.argument(0) == Value::Argument(4)
                && let Value::Address(name) = state.argument(2)
                && image.read(name, WORKSPACE.len()) == Some(WORKSPACE)
                && state.argument(3) == Value::Constant(WORKSPACE.len() as u64)
                && let Value::Address(vtable) = state.argument(5)
                && image.read_uint(vtable + 8, 8) == Some(24)
                && image.read_uint(vtable + 16, 8) == Some(8)
                && let Some(callback) = image.slot(vtable + 32, Slots::InCode)
            {
                updates.push(callback);
            }
        }
        ControlFlow::Continue(())
    });
    anchors.dedup();
    updates.dedup();
    let [anchor] = anchors[..] else { return None };
    let [callback] = updates[..] else { return None };
    let (start, end) = image.function_bounds(callback)?;
    flow::walk(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op
            && state.argument(0) == Value::Argument(1)
            && let Value::Loaded {
                from:
                    Holder::Loaded {
                        from: Root::Argument(0),
                        offset: 0,
                    },
                offset: 16,
                size: 8,
            } = state.argument(3)
            && matches!(state.argument(4), Value::Stack(_))
        {
            // The stock call receives the Window resolved by the native update.
            // Keep this producer and do not infer an incoming Window register.
            return ControlFlow::Break(Dispatch {
                anchor,
                site: ins.at,
                target,
            });
        }
        ControlFlow::Continue(())
    })
}

fn native_eraser(image: &Image, header: usize, size: usize) -> Result<usize, String> {
    let mut visible = image.callees(header, Callees::DIRECT);
    for _ in 0..2 {
        let more: Vec<_> = visible
            .iter()
            .flat_map(|&entry| image.callees(entry, Callees::DIRECT))
            .collect();
        visible.extend(more);
        visible.sort_unstable();
        visible.dedup();
    }
    let candidates = functions_referencing(image, b"mana_gpui::components::clickable::ClickableUrl");
    choose(
        candidates
            .into_iter()
            .filter(|target| visible.binary_search(target).is_ok()),
        Survivors::One,
        |entry| {
            let (start, end) = image.function_bounds(entry).ok_or("missing Clickable eraser bounds")?;
            flow::walk(image, start, end, |ins, state| {
                if let Op::Call(Target::Direct(_)) = ins.op
                    && matches!(state.argument(0), Value::Stack(_))
                    && state.argument(1) == Value::Argument(1)
                    && state.argument(2) == Value::Constant(size as u64)
                {
                    return ControlFlow::Break(entry);
                }
                ControlFlow::Continue(())
            })
            .ok_or_else(|| "missing concrete Clickable move into type erasure".to_owned())
        },
    )
    .named("native side-header Clickable eraser")
}

#[repr(C, align(16))]
struct Clickable([u8; 0x2d8]);

pub(super) struct StockButton {
    build: Build,
    listener: Listener,
    erase: usize,
    scale: usize,
    scale_key: usize,
}

pub(super) fn stock(image: &Image, header: usize) -> Result<StockButton, String> {
    let build = stock_build(image, header)?;
    if build.size != size_of::<[u8; 0x2d8]>() {
        return Err("native Pins button size changed".into());
    }
    let listener = listener(image, build.installer, build.size).ok_or("native Pins listener unavailable")?;
    if listener
        .offset
        .checked_add(2 * size_of::<usize>())
        .is_none_or(|end| end > build.size)
    {
        return Err("native Pins listener exceeds its button".into());
    }
    let dispatch = inner_dispatch(image, listener.borrowed).ok_or("native Pins anchor unavailable")?;
    let erase = native_eraser(image, header, build.size)?;
    let (start, end) = image
        .function_bounds(dispatch.anchor)
        .ok_or("missing Pins anchor bounds")?;
    let code = x86_code(image, start, end);
    let (scale, scale_key) = choose(code.windows(4), Survivors::One, |ops| {
        let [key, call, mul, add] = ops else {
            return Err("short scale lookup".into());
        };
        if key.mnemonic() != Mnemonic::Lea
            || key.op0_register() != Register::RCX
            || !key.is_ip_rel_memory_operand()
            || !call.is_call_near()
            || mul.mnemonic() != Mnemonic::Mulss
            || mul.op0_register() != Register::XMM0
            || !mul.is_ip_rel_memory_operand()
            || image.read_uint(mul.ip_rel_memory_address() as usize, 4) != Some(8f32.to_bits() as usize)
            || add.mnemonic() != Mnemonic::Addss
            || add.op1_register() != Register::XMM0
        {
            return Err("not the Pins anchor gap".into());
        }
        Ok((call.near_branch_target() as usize, key.ip_rel_memory_address() as usize))
    })
    .named("native Pins anchor scale")?;
    for (entry, arity) in [
        (build.tooltip, 5),
        (build.builder, 9),
        (build.installer, 3),
        (erase, 2),
        (listener.release, 1),
        (scale, 1),
    ] {
        arguments::forwards(image, entry, arity).map_err(|error| error.describe("native Pins button ABI"))?;
    }
    Ok(StockButton {
        build,
        listener,
        erase,
        scale,
        scale_key,
    })
}

impl StockButton {
    pub(super) fn installer(&self) -> (usize, usize) {
        (self.build.install_site, self.build.installer)
    }

    pub(super) unsafe fn replace_listener(
        &self,
        button: *mut u8,
        ids: [u64; 2],
        activate: fn([u64; 2], [f32; 4], *mut c_void, *mut c_void),
    ) {
        // SAFETY: the caller owns the initialized stock Clickable, and the locator verifies the native Rc field and release.
        unsafe {
            let field = button.add(self.listener.offset);
            let previous = field.cast::<*mut usize>().read_unaligned();
            if !previous.is_null() {
                let remaining = previous.read() - 1;
                previous.write(remaining);
                if remaining == 0 {
                    let release: extern "C-unwind" fn(*mut u8) = std::mem::transmute(self.listener.release);
                    release(field);
                }
            }
            Gpui.bounds_click_handler(field, ids, activate);
        }
    }

    pub(super) unsafe fn compact_button(
        &self,
        app: *mut c_void,
        ids: [u64; 2],
        activate: fn([u64; 2], [f32; 4], *mut c_void, *mut c_void),
    ) -> [u64; 4] {
        type Tooltip = extern "C-unwind" fn(*mut SharedString, *const u8, usize, u64, *const [usize; 4]);
        type Create = extern "C-unwind" fn(*mut u8, *const u8, usize, u16, *mut SharedString, u8, u8, u8, *mut c_void);
        type Erase = extern "C-unwind" fn(*mut [u64; 4], *mut u8);
        let mut title = MaybeUninit::<SharedString>::uninit();
        let mut clickable = MaybeUninit::<Clickable>::uninit();
        let mut any = MaybeUninit::<[u64; 4]>::uninit();
        let fallback = "Pinned Messages";
        let label = [fallback.as_ptr() as usize, fallback.len(), 1, 0];
        // SAFETY: the caller borrows the live App and has checked eligibility.
        // The constructor moves the tooltip; the eraser moves the Clickable.
        unsafe {
            let tooltip: Tooltip = std::mem::transmute(self.build.tooltip);
            let create: Create = std::mem::transmute(self.build.builder);
            let erase: Erase = std::mem::transmute(self.erase);
            tooltip(
                title.as_mut_ptr(),
                LABEL.as_ptr(),
                LABEL.len(),
                self.build.tooltip_key,
                &label,
            );
            let button = clickable.as_mut_ptr().cast::<u8>();
            create(
                button,
                ID.as_ptr(),
                ID.len(),
                self.build.icon as u16,
                title.as_mut_ptr(),
                2,
                0,
                0,
                app,
            );
            self.replace_listener(button, ids, activate);
            erase(any.as_mut_ptr(), button);
            any.assume_init()
        }
    }

    pub(super) unsafe fn anchor(&self, bounds: [f32; 4]) -> Option<[f32; 2]> {
        let [x, y, width, height] = bounds;
        if !bounds.into_iter().all(f32::is_finite) || width <= 0.0 || height <= 0.0 {
            return None;
        }
        // SAFETY: the native scale accessor reads the stock Pins key on this GUI thread.
        let scale: extern "C-unwind" fn(usize) -> f32 = unsafe { std::mem::transmute(self.scale) };
        let scale = scale(self.scale_key);
        let point = [x + width, y + height + 8.0 * scale];
        (scale > 0.0 && point.into_iter().all(f32::is_finite)).then_some(point)
    }
}

#[test]
fn locates_sidebar_pins_clickable_bounds_listener_and_dispatch() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let (header, ..) = super::locate_rows(&image).unwrap();
    stock(&image, header).unwrap();
    let build = stock_build(&image, header).unwrap();
    let field = listener(&image, build.installer, build.size).expect("stock Pins Rc field");
    let dispatch = inner_dispatch(&image, field.borrowed).expect("stock Pins Workspace dispatcher");
    let erase = native_eraser(&image, header, build.size).unwrap();
    use crate::utils::pins::{Id, Offset, Pins, Size};
    let mut pins = Pins::open(&image, "sidebar_pins_clickable");
    pins.address("tooltip", build.tooltip);
    pins.address("builder", build.builder);
    pins.address("installer", build.installer);
    pins.address("eraser", erase);
    pins.address("release", field.release);
    pins.address("allocator", field.allocator);
    pins.address("borrowed", field.borrowed);
    pins.address("consuming", field.consuming);
    pins.address("anchor", dispatch.anchor);
    pins.address("dispatch_site", dispatch.site);
    pins.address("dispatch_target", dispatch.target);
    pins.pin("size", Size(build.size));
    pins.pin("listener_offset", Offset(field.offset));
    pins.pin("icon", Id(build.icon));
}
