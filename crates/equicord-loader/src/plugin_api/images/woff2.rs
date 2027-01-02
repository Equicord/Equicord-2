//! Windows 10 1703 and newer expose an in-memory WOFF2 decoder through DirectWrite.
//! The decoded bytes stay with the image worker. No font is registered with the OS.

use std::ffi::c_void;
use std::ptr;

const EXPANDED: usize = 12 << 20;

// WOFF2 §§3 and 4. The sfnt size in the header is only a hint. Bound both the
// uncompressed Brotli stream and reconstructed tables before entering DirectWrite.
fn base128(bytes: &mut &[u8]) -> Option<usize> {
    let mut value = 0_u32;
    for i in 0..5 {
        let byte = *bytes.split_off_first()?;
        if i == 0 && byte == 0x80 {
            return None;
        }
        value = value.checked_mul(128)?.checked_add(u32::from(byte & 127))?;
        if byte < 128 {
            return Some(value as usize);
        }
    }
    None
}

fn within_limits(file: &[u8]) -> Option<()> {
    let (header, mut bytes) = file.split_at_checked(48)?;
    let number = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?) as usize);
    let count = u16::from_be_bytes([header[12], header[13]]) as usize;
    if &header[..4] != b"wOF2"
        || number(4)? != 0x10000
        || number(8)? != file.len()
        || !(1..=128).contains(&count)
        || number(16)? > EXPANDED
        || number(36)? > EXPANDED
    {
        return None;
    }
    let mut sfnt = EXPANDED - 12 - count * 16;
    let mut stream = EXPANDED;
    for _ in 0..count {
        let flags = *bytes.split_off_first()?;
        let tag = match flags & 63 {
            63 => match bytes.split_off(..4)? {
                b"glyf" => 10,
                b"loca" => 11,
                b"hmtx" => 3,
                _ => 63,
            },
            tag => tag,
        };
        let original = base128(&mut bytes)?;
        let length = match (tag, flags >> 6) {
            (10 | 11, 0) | (3, 1) => base128(&mut bytes)?,
            (10 | 11, 3) | (_, 0) => original,
            _ => return None,
        };
        sfnt = sfnt.checked_sub(original.checked_next_multiple_of(4)?)?;
        stream = stream.checked_sub(length)?;
    }
    (1..=bytes.len()).contains(&number(20)?).then_some(())
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);

const FACTORY5: Guid = Guid(
    0x958db99a,
    0xbe2a,
    0x4f09,
    [0xaf, 0x7d, 0x65, 0x18, 0x98, 0x03, 0xd1, 0xd3],
);

#[link(name = "dwrite")]
unsafe extern "system" {
    fn DWriteCreateFactory(kind: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[repr(C)]
struct Unknown {
    _query_and_addref: [usize; 2],
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct Factory5 {
    _unknown: Unknown,
    _through_analyze_container_type: [usize; 44],
    unpack: unsafe extern "system" fn(*mut c_void, u32, *const u8, u32, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct FontFileStream {
    _unknown: Unknown,
    read: unsafe extern "system" fn(*mut c_void, *mut *const u8, u64, u64, *mut *mut c_void) -> i32,
    release_fragment: unsafe extern "system" fn(*mut c_void, *mut c_void),
    size: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
}

struct Com(*mut c_void);

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: each instance owns one non-null COM reference with an IUnknown prefix.
        unsafe { ((**self.0.cast::<*const Unknown>()).release)(self.0) };
    }
}

pub(super) fn unpack(file: &[u8]) -> Option<Vec<u8>> {
    within_limits(file)?;
    let mut factory = ptr::null_mut();
    let mut stream = ptr::null_mut();
    // SAFETY: the SDK's dwrite_3.h defines IDWriteFactory5::UnpackFontFile at slot 47.
    // The shared factory and its stream are each released once. The input stays alive
    // until the stream is dropped. dwrite.h keeps the fragment valid until its release.
    unsafe {
        if DWriteCreateFactory(0, &FACTORY5, &mut factory) < 0 || factory.is_null() {
            return None;
        }
        let factory = Com(factory);
        let methods = &**factory.0.cast::<*const Factory5>();
        const WOFF2: u32 = 2;
        if (methods.unpack)(factory.0, WOFF2, file.as_ptr(), file.len() as u32, &mut stream) < 0 || stream.is_null() {
            return None;
        }
        let stream = Com(stream);
        let methods = &**stream.0.cast::<*const FontFileStream>();
        let mut size = 0;
        if (methods.size)(stream.0, &mut size) < 0 || !(1..=EXPANDED as u64).contains(&size) {
            return None;
        }
        let mut bytes = ptr::null();
        let mut context = ptr::null_mut();
        if (methods.read)(stream.0, &mut bytes, 0, size, &mut context) < 0 {
            return None;
        }
        let output = (!bytes.is_null()).then(|| std::slice::from_raw_parts(bytes, size as usize).to_vec());
        (methods.release_fragment)(stream.0, context);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic two-glyph TrueType font. Only 'A' has an outline, a 500 x 750 rectangle.
    fn rectangle() -> Vec<u8> {
        crate::bridge::b64_decode(
            "d09GMgABAAAAAADUAAoAAAAAAgAAAACQAAEAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACwBNgIkAwgEIAUUBk4HIMoYywYbTQEYjtRZzY2L8fz/3/9+rn1Ovy9QAWZhV+xaQBpGGEU9fOMWD6RTTjAwDawtwADbVY92Mz045LZLlmQQB4gdEU2w1V3QdcEwTfrS00tAEOB58Ke1DwAA5FdfLBUI7TLdqRHyEwBA1UiNCEoXEAAAxFmTvhKFgRrTjBHmRh4eBkNPFt4alEE3bqfrKfN/Zgw=",
        )
    }

    #[test]
    fn image_font_unpacks_a_woff2_face_without_installing_it() {
        use super::super::font::{Source, glyph};
        use ab_glyph::ScaleFont;

        let face = Source::Supplied(vec![rectangle()]).load(20.0, "A").unwrap();
        let (_, a) = glyph(&face, 'A');
        assert_eq!(a.id.0, 1);
        let bounds = face[0].outline_glyph(a).unwrap().px_bounds();
        assert_eq!((bounds.width(), bounds.height()), (10.0, 15.0));
    }

    #[test]
    fn image_font_bounds_woff2_tables_independently_of_the_header_hint() {
        let mut data = rectangle();
        assert!(within_limits(&data).is_some());
        for end in [0, 16, 47, 49, data.len() - 1] {
            assert!(within_limits(&data[..end]).is_none());
        }
        data[49..53].copy_from_slice(&[0x88, 0x80, 0x80, 0]);
        assert!(within_limits(&data).is_none());
        data[48] = 10;
        data[49] = 1;
        data[50..54].copy_from_slice(&[0x88, 0x80, 0x80, 0]);
        assert!(within_limits(&data).is_none());
        assert!(base128(&mut &[0x80, 0][..]).is_none());
        assert!(base128(&mut &[0xff; 5][..]).is_none());
    }
}
