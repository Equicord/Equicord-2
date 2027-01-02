//! Change the painted glyph of an ordinary channel, after the client has
//! chosen its native role, label, tooltip and action. Never edit SidebarRow.

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod locate;

pub(crate) fn resolve(path: &str) -> Option<u16> {
    #[cfg(all(windows, target_arch = "x86_64", not(test)))]
    if win64::ready() {
        return super::Gpui::icon_id(path);
    }
    let _ = path;
    None
}

#[cfg(any(test, all(windows, target_arch = "x86_64")))]
mod paint {
    use std::cell::Cell;
    use std::mem::MaybeUninit;

    // An allowlist is intentional. Locked, restricted, warning, spoiler,
    // media and future channel variants must always keep their own glyphs.
    pub(super) const PLAIN: [&str; 6] = [
        "icons/Text.svg",
        "icons/VoiceNormal.svg",
        "icons/Announcements.svg",
        "icons/Forum.svg",
        "icons/Stage.svg",
        "icons/Thread.svg",
    ];

    #[derive(Clone, Copy)]
    #[repr(C)]
    pub(super) struct Icon {
        pub(super) appearance: [MaybeUninit<u32>; 6],
        pub(super) glyph: u16,
        pub(super) flags: [MaybeUninit<u8>; 2],
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    pub(super) struct Wrapped {
        pub(super) prefix: [MaybeUninit<u64>; 4],
        pub(super) icon: Icon,
        pub(super) tail: MaybeUninit<u32>,
    }

    thread_local! {
        static ROW: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn with_row<T>(channel: u64, render: impl FnOnce() -> T) -> T {
        struct Restore(u64);
        impl Drop for Restore {
            fn drop(&mut self) {
                ROW.set(self.0);
            }
        }
        let _restore = Restore(ROW.replace(channel));
        render()
    }

    pub(super) fn replacement(icon: &Icon, plain: &[u16], lookup: impl FnOnce(u64) -> Option<u16>) -> Option<Icon> {
        let channel = ROW.get();
        if !crate::plugin_api::extensions::is_snowflake(channel) || !plain.contains(&icon.glyph) {
            return None;
        }
        let glyph = lookup(channel)?;
        (glyph != icon.glyph).then_some(Icon { glyph, ..*icon })
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
mod win64 {
    use std::mem::MaybeUninit;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::super::{Gpui, LEADING_ICONS, Row, registry};
    use super::locate::Targets;
    use super::paint::{self, Icon, Wrapped};
    use crate::utils::hook::replace_direct_call;
    use crate::utils::image::Image;

    static TARGETS: OnceLock<Targets> = OnceLock::new();
    static INSTALLED: AtomicBool = AtomicBool::new(false);

    pub(super) fn ready() -> bool {
        INSTALLED.load(Ordering::Acquire)
    }

    fn active() -> bool {
        ready() && LEADING_ICONS.load(Ordering::Acquire)
    }

    type Word = MaybeUninit<usize>;
    type GpuiRow = unsafe extern "C-unwind" fn(usize, *const u8, Word, Word) -> usize;
    type RetainedRow = unsafe extern "C-unwind" fn(*const u8, Word, Word, Word, Word, Word, Word) -> usize;

    unsafe fn channel(row: *const u8) -> u64 {
        if !active() || row.is_null() {
            return 0;
        }
        // SAFETY: the two channel-key writers read this same word from
        // their respective row arguments. No model pointer outlives the call.
        unsafe { row.add(TARGETS.get().unwrap().id).cast::<u64>().read_unaligned() }
    }

    unsafe extern "C-unwind" fn gpui_row(out: usize, row: *const u8, a: Word, b: Word) -> usize {
        // SAFETY: locate checks both calls to the same four-argument renderer.
        let original: GpuiRow = unsafe { std::mem::transmute(TARGETS.get().unwrap().gpui) };
        paint::with_row(unsafe { channel(row) }, || unsafe { original(out, row, a, b) })
    }

    unsafe extern "C-unwind" fn retained_row(
        row: *const u8,
        a: Word,
        b: Word,
        c: Word,
        d: Word,
        e: Word,
        f: Word,
    ) -> usize {
        // SAFETY: the retained builder takes the keyed row followed by six
        // opaque native arguments and returns one owned Leyline box.
        let original: RetainedRow = unsafe { std::mem::transmute(TARGETS.get().unwrap().retained) };
        paint::with_row(unsafe { channel(row) }, || unsafe { original(row, a, b, c, d, e, f) })
    }

    fn replace(icon: &Icon) -> Option<Icon> {
        paint::replacement(icon, &TARGETS.get()?.plain, |channel| {
            registry().leading_icon(Row::Channel { channel })
        })
    }

    unsafe extern "C-unwind" fn retained_icon(node: usize, data: *const Icon) -> usize {
        type Push = unsafe extern "C-unwind" fn(usize, *const Icon) -> usize;
        // SAFETY: both direct calls pass the same complete 28-byte icon
        // by address. The appender copies it before returning.
        let original: Push = unsafe { std::mem::transmute(TARGETS.get().unwrap().push) };
        if !active() {
            return unsafe { original(node, data) };
        }
        let changed = unsafe { data.as_ref() }.and_then(replace);
        unsafe { original(node, changed.as_ref().map_or(data, std::ptr::from_ref)) }
    }

    unsafe extern "C-unwind" fn gpui_icon(out: usize, data: *const Wrapped, location: usize) -> usize {
        type Build = unsafe extern "C-unwind" fn(usize, *const Wrapped, usize) -> usize;
        // SAFETY: this converter copies all 64 input bytes. Only the glyph
        // inside the standard Icon variant is replaced in the outgoing copy.
        let original: Build = unsafe { std::mem::transmute(TARGETS.get().unwrap().wrap) };
        if !active() {
            return unsafe { original(out, data, location) };
        }
        let changed = unsafe { data.as_ref() }.and_then(|row| {
            Some(Wrapped {
                icon: replace(&row.icon)?,
                ..*row
            })
        });
        unsafe { original(out, changed.as_ref().map_or(data, std::ptr::from_ref), location) }
    }

    pub(crate) fn install(image: &Image, retained: usize, id: usize) -> Result<(), String> {
        let targets = super::locate::targets(image, retained, id, Gpui::icon_id)?;
        TARGETS.set(targets).map_err(|_| "channel icons already installed")?;
        let t = TARGETS.get().unwrap();
        for (sites, original, detour) in [
            (&t.gpui_calls[..], t.gpui, gpui_row as *const () as usize),
            (&t.retained_calls[..], t.retained, retained_row as *const () as usize),
            (&t.push_calls[..], t.push, retained_icon as *const () as usize),
            (&t.wrap_calls[..], t.wrap, gpui_icon as *const () as usize),
        ] {
            for &site in sites {
                replace_direct_call(image, site, original, detour, || Ok(()))?;
            }
        }
        INSTALLED.store(true, Ordering::Release);
        Ok(())
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) use win64::install;

#[cfg(test)]
mod tests {
    use std::mem::MaybeUninit;

    use super::paint::{Icon, Wrapped, replacement, with_row};

    fn icon(glyph: u16) -> Icon {
        Icon {
            appearance: [MaybeUninit::new(123); 6],
            glyph,
            flags: [MaybeUninit::new(7); 2],
        }
    }

    #[test]
    fn channel_leading_icon_preserves_nested_rows_and_all_other_payload_fields() {
        assert_eq!(size_of::<Icon>(), 28);
        assert_eq!(size_of::<Wrapped>(), 64);
        let id = 123456789012345678;
        let original = icon(8);
        let read = || replacement(&original, &[8], |row| (row == id).then_some(13));
        assert!(read().is_none());
        with_row(id, || {
            let item = read().unwrap();
            assert_eq!(item.glyph, 13);
            assert_eq!(original.glyph, 8);
            // SAFETY: icon() initializes all fields of this fixture.
            assert_eq!(item.appearance.map(|word| unsafe { word.assume_init() }), [123; 6]);
            assert_eq!(item.flags.map(|word| unsafe { word.assume_init() }), [7; 2]);
            with_row(id + 1, || assert!(read().is_none()));
            assert!(read().is_some());
            assert!(replacement(&icon(9), &[8], |_| panic!("unexpected lookup")).is_none());
        });
        assert!(read().is_none());
    }

    #[test]
    fn channel_leading_icon_locates_both_paint_paths_and_preserves_native_indicators() {
        use crate::utils::pins::{Offset, Pins};

        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let icons = crate::components::gpui::locate::icon_names(&image, "icons/Settings.svg").unwrap();
        let find = |path: &str| icons.iter().find_map(|(name, id)| (name == path).then_some(*id));
        let (key, _, id) = super::super::channel_rows::locate(&image).unwrap();
        let row = image.function_start(key).unwrap();
        let t = super::locate::targets(&image, row, id, find).unwrap();
        let lock = find("icons/Lock.svg").unwrap();
        with_row(123456789012345678, || {
            let choose = |name: &str| replacement(&icon(find(name).unwrap()), &t.plain, |_| Some(lock));
            assert_eq!(choose("icons/Text.svg").unwrap().glyph, lock);
            for path in [
                "icons/TextLock.svg",
                "icons/VoiceLock.svg",
                "icons/ThreadWarning.svg",
                "icons/TextSpoiler.svg",
                "icons/Lock.svg",
                "icons/Eye.svg",
            ] {
                assert!(choose(path).is_none());
            }
        });
        let mut pins = Pins::open(&image, "channel_leading_icon");
        pins.pin("channel_offset", Offset(t.id));
        pins.address("retained", t.retained);
        pins.address("retained_call", t.retained_calls[0]);
        pins.address("gpui", t.gpui);
        pins.addresses("gpui_calls", t.gpui_calls);
        pins.address("push", t.push);
        pins.addresses("push_calls", t.push_calls);
        pins.address("wrap", t.wrap);
        pins.address("wrap_call", t.wrap_calls[0]);
    }
}
