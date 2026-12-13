// A copy of a text handed to Phoenix as a pointer and a length inside a closure it owns, freed by the closure's drop.

pub fn leak(text: &str) -> [usize; 2] {
    let text: &mut str = Box::leak(text.into());
    [text.as_ptr() as usize, text.len()]
}

/// # Safety
/// `text` came from `leak` and is freed once.
pub unsafe fn free([text, len]: [usize; 2]) {
    #[cfg(test)]
    FREED.set(FREED.get() + 1);
    // SAFETY: `leak` boxed exactly these bytes.
    drop(unsafe { Box::from_raw(core::ptr::slice_from_raw_parts_mut(text as *mut u8, len) as *mut str) });
}

#[cfg(test)]
thread_local! {
    static FREED: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn freed() -> usize {
    FREED.get()
}
