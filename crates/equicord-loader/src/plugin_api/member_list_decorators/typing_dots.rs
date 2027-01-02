//! Use the typing bar's own animated GPUI leaf, including its pulse settings.

pub(crate) fn ready() -> bool {
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    return super::rows::channel_rows_ready() && native::RENDER.get().is_some();
    #[cfg(not(all(windows, target_arch = "x86_64", not(test))))]
    cfg!(test)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use native::{append, install};

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use native::leaf;

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn leaf_ready() -> bool {
    native::RENDER.get().is_some()
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod native {
    use std::collections::BTreeSet;
    use std::mem::offset_of;

    use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

    use crate::patches::locate::functions_referencing;
    use crate::utils::arguments;
    use crate::utils::image::{Callees, Image};

    #[repr(C)]
    struct Props {
        key: u64,
        color: u32,
        diameter: f32,
        opacity: f32,
    }

    pub(super) struct Renderer {
        render: usize,
        diameter: f32,
    }

    fn code(image: &Image, function: usize) -> Option<Vec<Instruction>> {
        let (start, end) = image.function_bounds(function)?;
        let bytes = image.read(start, end - start)?;
        Some(
            Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
                .into_iter()
                .collect(),
        )
    }

    // The typing bar passes the native dot diameter in the third argument
    // to the Leyline constructor. Both text layouts must agree on its value.
    fn diameter(image: &Image, dots: &BTreeSet<usize>) -> Option<f32> {
        let mut sizes = BTreeSet::new();
        for bar in functions_referencing(image, b"typing-users-dots") {
            let code = code(image, bar)?;
            let call = code
                .iter()
                .position(|ins| ins.is_call_near() && dots.contains(&(ins.near_branch_target() as usize)))?;
            let load = code[..call]
                .iter()
                .rev()
                .find(|ins| ins.op0_register() == Register::XMM2)?;
            if load.mnemonic() != Mnemonic::Movss || !load.is_ip_rel_memory_operand() {
                return None;
            }
            sizes.insert(image.read_uint(load.ip_rel_memory_address() as usize, size_of::<f32>())?);
        }
        let value = f32::from_bits(sizes.pop_first()? as u32);
        (sizes.is_empty() && value.is_finite() && value > 0.0).then_some(value)
    }

    fn reads_props(code: &[Instruction]) -> bool {
        let saved = code.iter().take_while(|ins| !ins.is_call_near()).find(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op1_register() == Register::RDX && ins.op0_register().is_gpr64()
        });
        let Some(saved) = saved else { return false };
        let field = |base, offset: usize, size, op| {
            code.iter().any(|ins| {
                ins.mnemonic() == op
                    && ins.op1_kind() == OpKind::Memory
                    && ins.memory_base() == base
                    && ins.memory_displacement64() == offset as u64
                    && ins.memory_size().size() == size
            })
        };
        let base = saved.op0_register();
        field(Register::RDX, offset_of!(Props, key), size_of::<u64>(), Mnemonic::Mov)
            && field(base, offset_of!(Props, color), size_of::<u32>(), Mnemonic::Mov)
            && field(base, offset_of!(Props, diameter), size_of::<f32>(), Mnemonic::Movss)
            && field(base, offset_of!(Props, opacity), size_of::<f32>(), Mnemonic::Maxss)
    }

    // Mana's Leaf conversion is usable here only when it writes an
    // arena-backed GPUI AnyElement directly into the caller's four words.
    fn writes_any(image: &Image, erase: usize) -> Option<()> {
        let arena = image.callees(erase, Callees::CALLS).pop()?;
        let body = code(image, arena)?;
        let out = body
            .iter()
            .take_while(|ins| !ins.is_call_near())
            .find(|ins| {
                ins.mnemonic() == Mnemonic::Mov && ins.op1_register() == Register::RCX && ins.op0_register().is_gpr64()
            })?
            .op0_register();
        let marker = b"arena callback produces a result";
        if !body.iter().any(|ins| {
            ins.is_ip_rel_memory_operand()
                && image.read(ins.ip_rel_memory_address() as usize, marker.len()) == Some(marker)
        }) {
            return None;
        }
        let writes = body
            .iter()
            .filter(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.memory_base() == out
                    && ins.memory_size().size() == size_of::<u64>()
            })
            .map(|ins| ins.memory_displacement64() as usize);
        writes
            .eq((0..size_of::<[u64; 4]>()).step_by(size_of::<u64>()))
            .then_some(())
    }

    fn locate(image: &Image) -> Option<Renderer> {
        let dots = functions_referencing(image, b"typing-dots");
        let leaves = functions_referencing(image, b"mana_foundation::leaf::Leaf");
        let native: BTreeSet<_> = image
            .functions_in_file(b"src/typing_dots_native.rs")
            .into_iter()
            .map(|(start, _)| start)
            .collect();
        let mut renderers = dots.iter().copied().filter(|&candidate| {
            let calls = image.callees(candidate, Callees::CALLS);
            // The native component is immediately erased to a GPUI AnyElement.
            matches!(calls.as_slice(), [.., build, erase] if native.contains(build) && leaves.contains(erase) && writes_any(image, *erase).is_some())
        });
        let render = renderers.next()?;
        if renderers.next().is_some() || !reads_props(&code(image, render)?) {
            return None;
        }
        arguments::forwards(image, render, 2).ok()?;
        Some(Renderer {
            render,
            diameter: diameter(image, &dots)?,
        })
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(super) static RENDER: std::sync::OnceLock<Renderer> = std::sync::OnceLock::new();

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn install(image: &Image) -> Result<usize, String> {
        let renderer = locate(image).ok_or("native typing dots unavailable")?;
        let render = renderer.render;
        RENDER.set(renderer).map_err(|_| "typing dots already initialized")?;
        Ok(render)
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn append(
        g: &crate::components::gpui::Gpui,
        item: crate::components::gpui::Div,
        index: usize,
        color: u32,
    ) -> crate::components::gpui::Div {
        let Some(dots) = leaf(index, color) else { return item };
        g.push_any(item, dots)
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    pub(crate) fn leaf(index: usize, color: u32) -> Option<[u64; 4]> {
        let renderer = RENDER.get()?;
        let props = Props {
            key: index as u64,
            color,
            diameter: renderer.diameter,
            opacity: 1.0,
        };
        let mut out = [0u64; 4];
        // SAFETY: the locator verifies the native renderer's input fields
        // and its GPUI Leaf conversion. It reads these props synchronously.
        unsafe {
            let render: unsafe extern "C-unwind" fn(*mut [u64; 4], *const Props) -> *mut [u64; 4] =
                std::mem::transmute(renderer.render);
            render(&mut out, &props);
        }
        if out[0] == 0 {
            static WARN: std::sync::Once = std::sync::Once::new();
            WARN.call_once(|| crate::log("typing dots could not acquire the GPUI arena"));
            return None;
        }
        Some(out)
    }

    #[cfg(test)]
    #[test]
    fn uses_the_native_typing_bar_leaf_and_diameter() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let renderer = locate(&image).expect("native typing dots");
        assert!(renderer.diameter.is_finite() && renderer.diameter > 0.0);
        assert!(!image.callers(renderer.render).is_empty());
    }
}
