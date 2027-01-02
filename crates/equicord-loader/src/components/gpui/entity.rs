//! Read-only, generation-checked lookup of an existing GPUI entity.
//! Phoenix's typing path supplies both the map offset and the getter.

/// # Safety
/// Pass the located lookup, a live EntityMap and its native ID on the UI thread.
pub(crate) unsafe fn state_in(method: usize, map: usize, id: u64) -> *mut u8 {
    // SAFETY: the getter takes both halves of the ID and returns null for
    // a released generation or a currently leased entity.
    unsafe {
        let lookup: extern "C-unwind" fn(usize, u32, u32) -> *mut u8 = std::mem::transmute(method);
        lookup(map, id as u32, (id >> 32) as u32)
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) use shared::*;

#[cfg(all(windows, target_arch = "x86_64"))]
mod shared {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind};

    use crate::utils::image::Image;

    /// Match GPUI's sized entity insertion to a specific Any vtable. Both
    /// the copied allocation size and the type returned by type_id must agree.
    pub(crate) fn allocation(image: &Image, target: usize, id: usize) -> Option<(usize, usize)> {
        let type_id = image.read(id, 16)?;
        let (start, end) = image.function_bounds(target).filter(|&(start, _)| start == target)?;
        let code: Vec<_> = Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let mut matches = code.iter().filter_map(|ins| {
            if ins.mnemonic() != Mnemonic::Lea || !ins.is_ip_rel_memory_operand() {
                return None;
            }
            let table = ins.ip_rel_memory_address() as usize;
            let drop = image.read_uint(table, 8)?;
            let size = image.read_uint(table + 8, 8)?;
            if image.read_uint(table + 16, 8) != Some(8)
                || !(256..=16384).contains(&size)
                || image.function_start(drop) != Some(drop)
                || !code.iter().any(|i| {
                    i.mnemonic() == Mnemonic::Mov
                        && i.op1_kind() == OpKind::Immediate32
                        && i.immediate32() as usize == size
                })
            {
                return None;
            }
            let getter = image.read_uint(table + 24, 8)?;
            Decoder::with_ip(64, image.read(getter, 24)?, getter as u64, DecoderOptions::NONE)
                .into_iter()
                .any(|ins| {
                    ins.mnemonic() == Mnemonic::Movups
                        && ins.is_ip_rel_memory_operand()
                        && image.read(ins.ip_rel_memory_address() as usize, 16) == Some(type_id)
                })
                .then_some((drop, size))
        });
        let result = matches.next()?;
        matches.next().is_none().then_some(result)
    }

    struct Lookup {
        method: usize,
        offset: usize,
    }

    static LOOKUP: OnceLock<Lookup> = OnceLock::new();

    pub(crate) fn install(method: usize, offset: usize) {
        LOOKUP.get_or_init(|| Lookup { method, offset });
    }

    pub(crate) fn ready() -> bool {
        LOOKUP.get().is_some()
    }

    /// # Safety
    /// Pass the live EntityMap on the UI thread. Only compare the address
    /// against the view's later render and drop arguments.
    pub(crate) unsafe fn address_in(map: *mut c_void, id: u64) -> Option<usize> {
        let lookup = LOOKUP.get()?;
        if map.is_null() || id == 0 {
            return None;
        }
        // SAFETY: the caller supplies the current entity map.
        let entity = unsafe { super::state_in(lookup.method, map.addr(), id) };
        (!entity.is_null()).then_some(entity.addr())
    }

    /// # Safety
    /// Pass the live App on its own thread. The caller must know the entity's
    /// type. Only read it during the borrow, without re-entering GPUI.
    pub(crate) unsafe fn inspect(app: *mut c_void, id: u64, read: impl FnOnce(*const u8) -> bool) -> bool {
        let Some(lookup) = LOOKUP.get() else { return false };
        if app.is_null() || id == 0 {
            return false;
        }
        // SAFETY: the caller supplies the current App.
        let entity = unsafe { super::state_in(lookup.method, app.addr() + lookup.offset, id) };
        !entity.is_null() && read(entity)
    }

    /// # Safety
    /// Pass the live App on its own thread.
    pub(crate) unsafe fn available(app: *mut c_void, id: u64) -> bool {
        // SAFETY: no entity data is read.
        unsafe { inspect(app, id, |_| true) }
    }
}
