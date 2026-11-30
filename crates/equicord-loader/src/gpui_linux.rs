/*
 * Vencord, a Discord client mod
 * Copyright (c) 2026 Vendicated and contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 */

use core::ffi::c_void;
use core::mem::transmute;

#[repr(C)]
struct Callback {
    strong: usize,
    weak: usize,
    action: usize,
}

#[repr(C)]
struct CallbackVtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

unsafe impl Sync for CallbackVtable {}

impl CallbackVtable {
    const fn new(call: *const c_void) -> Self {
        Self {
            drop: 0,
            size: size_of::<usize>(),
            align: align_of::<usize>(),
            call_once: call,
            call_mut: call,
            call,
        }
    }
}

static SWITCH_CALLBACK: CallbackVtable = CallbackVtable::new(on_switch as *const c_void);
static BUTTON_CALLBACK: CallbackVtable = CallbackVtable::new(on_button as *const c_void);

unsafe extern "C" fn on_switch(action: *const usize, checked: bool, _window: *mut c_void, _app: *mut c_void) {
    let change: fn(bool) = unsafe { transmute(*action) };
    change(checked);
}

unsafe extern "C" fn on_button(action: *const usize, _event: *const c_void, _window: *mut c_void, _app: *mut c_void) {
    let click: fn() = unsafe { transmute(*action) };
    click();
}

const FONT_SIZE: usize = 0x38;

struct Style {
    ptr: *mut u8,
}

impl Style {
    fn put<T>(&self, at: usize, value: T) {
        unsafe { self.ptr.add(at).cast::<T>().write_unaligned(value) }
    }

    fn px<const N: usize>(&self, at: usize, value: f32) {
        self.put(at, [u64::from(value.to_bits()) << 32; N]);
    }

    fn width(&self, width: f32) {
        self.put(0x1e8, (u64::from(width.to_bits()) << 32) | 2);
    }

    fn border(&self) {
        self.px::<4>(0x110, 1.0);
        self.put(0x250, 1u32);
        self.put(0x250 + 4, [0.65f32, 0.05, 0.65, 0.18]);
    }

    fn background(&self, color: [f32; 4]) {
        let at = 0x150;
        self.put(at, 0u64);
        self.put(at + 8, color);
        self.put(at + 0x18, [0u64; 6]);
    }
}

#[repr(C, align(16))]
pub struct Div([u8; 0x88]);

#[repr(C, align(16))]
struct Button([u8; 0x328]);

#[repr(C, align(16))]
struct Switch([u8; 0x248]);

#[repr(C, align(16))]
struct Svg([u8; 0x558]);

#[repr(C, align(16))]
struct Img([u8; 0x558]);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SharedString {
    tag: usize,
    ptr: *const u8,
    len: usize,
}

impl SharedString {
    pub fn new(text: &'static str) -> Self {
        Self {
            tag: 0x18,
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }
}

type Action = (&'static str, &'static str, f32, fn());

pub struct Gpui {
    base: usize,
}

impl Gpui {
    pub fn new(base: usize) -> Self {
        Self { base }
    }

    pub fn div(&self) -> Div {
        let mut out = Div([0; 0x88]);
        unsafe {
            let new: extern "C" fn(*mut Div, *const u8) = std::mem::transmute(self.base + 0x15446f60);
            new(&mut out, (self.base + 0x19372700) as *const u8);
        }
        out
    }

    pub fn flex(&self, mut div: Div) -> Div {
        let mut out = Div([0; 0x88]);
        unsafe {
            let flex: extern "C" fn(*mut Div, *mut Div) = std::mem::transmute(self.base + 0x1547e1f0);
            flex(&mut out, &mut div);
        }
        out
    }

    pub fn flex_col(&self, mut div: Div) -> Div {
        let mut out = Div([0; 0x88]);
        unsafe {
            let flex_col: extern "C" fn(*mut Div, *mut Div) = std::mem::transmute(self.base + 0x1547e510);
            flex_col(&mut out, &mut div);
        }
        out
    }

    pub fn gap(&self, mut div: Div, gap: f32) -> Div {
        unsafe {
            let state = div.0.as_mut_ptr().add(8).cast::<*mut u8>().read_unaligned();
            let style = state.add(0x410).cast::<*mut u8>().read_unaligned();
            style
                .add(0x1b8)
                .cast::<[u64; 2]>()
                .write_unaligned([u64::from(gap.to_bits()) << 32; 2]);
        }
        div
    }

    pub fn child(&self, mut parent: Div, mut child: Div) -> Div {
        let mut out = Div([0; 0x88]);
        unsafe {
            let add: extern "C" fn(*mut Div, *mut Div, *mut Div) = std::mem::transmute(self.base + 0x15331d60);
            add(&mut out, &mut parent, &mut child);
        }
        out
    }

    pub fn text_block(&self, title: &SharedString, subtitle: &SharedString) -> Div {
        let mut parent = self.flex_col(self.flex(self.div()));
        for text in [title, subtitle] {
            let mut out = Div([0; 0x88]);
            let mut text = *text;
            unsafe {
                let add: extern "C" fn(*mut Div, *mut Div, *mut SharedString) =
                    std::mem::transmute(self.base + 0x15331dd0);
                add(&mut out, &mut parent, &mut text);
            }
            parent = out;
        }
        parent
    }

    pub fn stack(&self, gap: f32) -> Div {
        let div = self.flex_col(self.flex(self.div()));
        self.style(self.gap(div, gap), |style| style.width(1.0))
    }

    pub fn center(&self, content: Div) -> Div {
        let content = self.style(content, |style| {
            style.width(1.0);
            style.px::<1>(0x208, 640.0);
        });
        let root = self.style(self.stack(0.0), |style| {
            style.width(1.0);
            style.put(0x279, 4u8);
        });
        self.child(root, content)
    }

    pub fn card(&self, gap: f32, padding: f32, color: [f32; 4], bordered: bool) -> Div {
        self.style(self.stack(gap), |style| {
            style.px::<4>(0x198, padding);
            style.px::<4>(0x130, 6.0);
            if bordered {
                style.border();
            }
            style.background(color);
        })
    }

    pub fn divider(&self) -> Div {
        self.style(self.div(), |style| {
            style.px::<1>(0x1e8 + 8, 1.0);
            style.background([0.65, 0.05, 0.65, 0.18]);
        })
    }

    fn svg_layer(&self, mut div: Div, asset: &'static str, layout: impl FnOnce(&Style)) -> Div {
        let mut initial = Svg([0; 0x558]);
        let mut art = Svg([0; 0x558]);
        let mut element = [0u64; 4];
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8) = transmute(self.base + 0x154470e0);
            let path: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(self.base + 0x14016ea0);
            let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(self.base + 0x14658a10);
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(self.base + 0x1532de10);
            new(initial.0.as_mut_ptr(), (self.base + 0x19372700) as *const u8);
            path(art.0.as_mut_ptr(), initial.0.as_mut_ptr(), asset.as_ptr(), asset.len());
            let ptr = art.0.as_ptr().add(0x410).cast::<*mut u8>().read_unaligned();
            let style = Style { ptr };
            style.put(0x275, 1u8);
            style.put(0x88, 1u32);
            style.put(0x88 + 4, [0.0f32, 0.0, 1.0, 1.0]);
            layout(&style);
            into_any(element.as_mut_ptr(), art.0.as_mut_ptr());
            push(div.0.as_mut_ptr().add(0x40), element.as_mut_ptr());
        }
        div
    }

    pub fn recognition_card(&self, pattern: &'static str, mascot: &'static str, height: f32, color: [f32; 4]) -> Div {
        let donations = pattern == crate::components::artwork::DONATIONS;
        let card = self.style(self.card(7.0, 18.0, color, !donations), |style| {
            style.px::<1>(0x1f8 + 8, height);
            style.put(0x270, [2u8; 2]);
        });
        let card = self.svg_layer(card, pattern, |style| {
            let percent = |fraction: f32| (u64::from(fraction.to_bits()) << 32) | 2;
            if donations {
                style.put(0x1c8, [percent(-0.05); 4]);
                style.put(0x1e8, [percent(1.1); 2]);
            } else {
                style.px::<4>(0x1c8, 0.0);
                style.put(0x1e8, [percent(1.0); 2]);
            }
            style.put(0x88 + 4, [0.0f32, 0.0, 1.0, 0.70]);
        });
        let mut layer = self.style(self.div(), |style| {
            style.put(0x275, 1u8);
            style.px::<1>(0x1c8, 24.0);
            style.px::<1>(0x1c8 + 8, 22.0);
            style.px::<2>(0x1e8, 56.0);
        });
        let mut img = Img([0; 0x558]);
        let mut out = Div([0; 0x88]);
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, *const u8) = transmute(self.base + 0x14180890);
            let add: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(self.base + 0x150d96b0);
            new(
                img.0.as_mut_ptr(),
                mascot.as_ptr(),
                mascot.len(),
                (self.base + 0x19372700) as *const u8,
            );
            let ptr = img.0.as_ptr().add(0x410).cast::<*mut u8>().read_unaligned();
            Style { ptr }.px::<2>(0x1e8, 56.0);
            add(out.0.as_mut_ptr(), layer.0.as_mut_ptr(), img.0.as_mut_ptr());
        }
        self.child(card, out)
    }

    pub fn card_text(&self, text: &'static str, size: f32, bold: bool, dark: bool) -> Div {
        let mut line = self.style(self.div(), |style| {
            style.width(0.80);
            style.px::<1>(FONT_SIZE, size + 3.0);
            if bold {
                style.put(0x30, 1u32);
                style.put(0x30 + 4, 700.0f32);
            }
            style.put(0x88, 1u32);
            style.put(0x88 + 4, [0.0f32, 0.0, if dark { 0.10 } else { 1.0 }, 1.0]);
        });
        let mut out = Div([0; 0x88]);
        let mut child = SharedString::new(text);
        unsafe {
            let add: extern "C" fn(*mut u8, *mut u8, *mut SharedString) = transmute(self.base + 0x15331dd0);
            add(out.0.as_mut_ptr(), line.0.as_mut_ptr(), &mut child);
        }
        out
    }

    pub fn action_row(&self, equal_width: bool, backplate: Option<[f32; 4]>, actions: &[Action]) -> Div {
        let mut row = self.style(self.flex(self.div()), |style| {
            style.px::<2>(0x1b8, 6.0);
            if equal_width {
                style.put(0x276, 1u8);
            }
        });
        for &(label, icon, label_width, click) in actions {
            let mut cell = self.div();
            if equal_width {
                cell = self.style(cell, |style| {
                    style.px::<1>(0x238, 0.0);
                    style.put(0xf0, (u64::from(1.0f32.to_bits()) << 32) | 1);
                    style.px::<1>(0x1f8, 200.0);
                });
            }
            if let Some(color) = backplate {
                cell = self.style(cell, |style| {
                    style.px::<4>(0x130, 6.0);
                    style.background(color);
                });
            }
            let button = self.button(cell, label, click);
            let layer = self.style(self.flex(self.div()), |style| {
                style.put(0x275, 1u8);
                style.px::<4>(0x1c8, 0.0);
                style.put(0x279, 4u8);
                style.put(0x27c, 4u8);
            });
            let group = self.style(self.div(), |style| {
                style.px::<1>(0x1e8, label_width + 20.0);
                style.px::<1>(0x1e8 + 8, 14.0);
            });
            let glyph = self.svg_layer(group, icon, |style| {
                style.px::<4>(0x1c8, 0.0);
                style.px::<2>(0x1e8, 14.0);
                if icon == "icons/HeartOutline.svg" {
                    style.put(0x88 + 4, [0.91f32, 0.75, 0.71, 1.0]);
                }
            });
            row = self.child(row, self.child(button, self.child(layer, glyph)));
        }
        row
    }

    fn style(&self, mut div: Div, apply: impl FnOnce(Style)) -> Div {
        unsafe {
            let state = div.0.as_mut_ptr().add(8).cast::<*mut u8>().read_unaligned();
            let ptr = state.add(0x410).cast::<*mut u8>().read_unaligned();
            apply(Style { ptr });
        }
        div
    }

    fn callback(&self, target: *mut u8, action: usize, vtable: &'static CallbackVtable) {
        unsafe {
            let allocate: extern "C" fn(usize, usize) -> *mut Callback = transmute(self.base + 0x95b523b);
            let rc = allocate(align_of::<Callback>(), size_of::<Callback>());
            rc.write(Callback {
                strong: 1,
                weak: 1,
                action,
            });
            target.cast::<*mut Callback>().write_unaligned(rc);
            target
                .add(size_of::<usize>())
                .cast::<*const CallbackVtable>()
                .write_unaligned(vtable);
        }
    }

    fn button(&self, mut parent: Div, label: &'static str, click: fn()) -> Div {
        let mut button = Button([0; 0x328]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new(label);
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(self.base + 0x13481af2);
            let id = label.trim_start();
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            button.0[0x323] = 1;
            button.0[0x30d] = u8::from(std::ptr::fn_addr_eq(click, request as fn()));
            self.callback(button.0.as_mut_ptr().add(0x298), click as usize, &BUTTON_CALLBACK);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(self.base + 0x133b9368);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        out
    }

    pub fn switch_row(
        &self,
        id: &'static str,
        title: &'static str,
        description: &'static str,
        checked: bool,
        change: fn(bool),
    ) -> Div {
        let mut switch = Switch([0; 0x248]);
        let mut out = Div([0; 0x88]);
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, bool) = transmute(self.base + 0x132e1ec7);
            new(switch.0.as_mut_ptr(), id.as_ptr(), id.len(), checked);
            self.callback(switch.0.as_mut_ptr().add(0x230), change as usize, &SWITCH_CALLBACK);
            let into_div: extern "C" fn(*mut u8, *mut u8) = transmute(self.base + 0x946dd6b);
            into_div(out.0.as_mut_ptr(), switch.0.as_mut_ptr());
        }
        let text = self.style(
            self.text_block(&SharedString::new(title), &SharedString::new(description)),
            |style| {
                style.width(1.0);
                style.px::<1>(0x1f8, 0.0);
            },
        );
        let out = self.style(out, |style| {
            style.px::<1>(0x1e8, 66.0);
            style.put(0xf8, 1u64);
        });
        let row = self.style(self.flex(self.div()), |style| {
            style.width(1.0);
            style.put(0x279, 4u8);
            style.px::<2>(0x1b8, 16.0);
        });
        self.child(self.child(row, text), out)
    }

    pub fn write_any(&self, mut div: Div, out: *mut u8) {
        unsafe {
            let into_any: extern "C" fn(*mut u8, *mut Div) = std::mem::transmute(self.base + 0x15285e60);
            into_any(out, &mut div);
        }
    }
}

pub fn request() {
    crate::log("relaunch: native Linux restart is unavailable in this build");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static SWITCH: AtomicUsize = AtomicUsize::new(0);
    static CLICKS: AtomicUsize = AtomicUsize::new(0);

    fn change(checked: bool) {
        SWITCH.store(usize::from(checked), Ordering::Relaxed);
    }

    fn click() {
        CLICKS.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    #[ignore = "Requires EQUICORD_PHOENIX_BINARY pointing to the supported local executable."]
    fn font_size_matches_the_native_text_formatter() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic, Register};
        use std::io::{Read, Seek, SeekFrom};

        let path = std::env::var_os("EQUICORD_PHOENIX_BINARY").expect("Set EQUICORD_PHOENIX_BINARY.");
        let mut file = std::fs::File::open(path).unwrap();
        let mut code = [0; 0x3d4];
        file.seek(SeekFrom::Start(0x15458890)).unwrap();
        file.read_exact(&mut code).unwrap();
        let mut offset = None;
        let mut name = None;
        let mut font_size = None;
        let mut underline = None;
        for instruction in Decoder::with_ip(64, &code, 0x15458890, DecoderOptions::NONE) {
            match (instruction.mnemonic(), instruction.op0_register()) {
                (Mnemonic::Lea, Register::RCX) if instruction.memory_base() == Register::RBX => {
                    offset = Some(instruction.memory_displacement64() as usize);
                }
                (Mnemonic::Lea, Register::RSI) if instruction.is_ip_rel_memory_operand() => {
                    name = Some(instruction.ip_rel_memory_address());
                }
                (Mnemonic::Mov, Register::EDX) if instruction.immediate32() == 9 => {
                    if let (Some(offset), Some(name)) = (offset, name) {
                        let mut field = [0; 9];
                        file.seek(SeekFrom::Start(name)).unwrap();
                        file.read_exact(&mut field).unwrap();
                        match &field {
                            b"font_size" => font_size = Some(offset),
                            b"underline" => underline = Some(offset),
                            _ => {}
                        }
                    }
                }
                (Mnemonic::Call, _) => {
                    offset = None;
                    name = None;
                }
                _ => {}
            }
        }
        assert_eq!(font_size, Some(FONT_SIZE));
        assert_ne!(font_size, underline);
        assert!(underline.is_some());
    }

    #[test]
    fn native_callback_vtables_forward_switch_values_and_clicks() {
        let action = change as fn(bool) as usize;
        let invoke: unsafe extern "C" fn(*const usize, bool, *mut c_void, *mut c_void) =
            unsafe { transmute(SWITCH_CALLBACK.call_mut) };
        unsafe { invoke(&action, true, std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(SWITCH.load(Ordering::Relaxed), 1);
        unsafe { invoke(&action, false, std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(SWITCH.load(Ordering::Relaxed), 0);
        let action = click as fn() as usize;
        let invoke: unsafe extern "C" fn(*const usize, *const c_void, *mut c_void, *mut c_void) =
            unsafe { transmute(BUTTON_CALLBACK.call_mut) };
        unsafe { invoke(&action, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()) };
        assert_eq!(CLICKS.load(Ordering::Relaxed), 1);
    }
}
