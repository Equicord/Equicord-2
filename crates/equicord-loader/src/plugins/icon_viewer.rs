use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use ruzstd::decoding::{Dictionary, FrameDecoder};
use serde_json::{Value, json};

use crate::utils::image::Image;

static BUNDLE: OnceLock<usize> = OnceLock::new();
type Sources = BTreeMap<String, Arc<str>>;

fn bundle(image: &Image) -> Option<usize> {
    let first = b"icons/A.svg";
    let bundles: Vec<_> = image
        .find(first)
        .into_iter()
        .flat_map(|path| image.pointer_refs(path))
        .filter(|&slot| image.read_uint(slot + 8, 8) == Some(first.len()) && image.read_uint(slot + 16, 8) == Some(0))
        .flat_map(|record| image.pointer_refs(record))
        .filter(|&at| image.read_uint(at + 40, 8) == Some(1))
        .collect();
    let [at] = bundles[..] else { return None };
    Some(at)
}

pub(crate) fn prepare(image: &Image) {
    if let Some(at) = bundle(image) {
        let _ = BUNDLE.set(at);
    }
}

fn sources(image: &Image, at: usize) -> Option<Sources> {
    let table = |offset, stride: usize| {
        let address = image.read_uint(at + offset, 8)?;
        let count = image.read_uint(at + offset + 8, 8)?;
        image.read(address, count.checked_mul(stride)?)
    };
    let paths = table(0, 24)?;
    let blocks = table(16, 16)?;
    let dict = table(32, 8)?;
    let data = table(48, 1)?;
    let word = |bytes: &[u8]| Some(u32::from_le_bytes(*bytes.first_chunk()?) as usize);
    let range = |record: &[u8]| data.get(word(record)?..word(&record[4..])?);
    let mut decoder = FrameDecoder::new();
    decoder.add_dict(Dictionary::decode_dict(range(dict)?).ok()?).ok()?;
    let mut svg = Vec::<Arc<str>>::new();
    for block in blocks.as_chunks::<16>().0 {
        let len = word(&block[8..])?;
        if len > 1024 * 1024 || word(&block[12..])? != 0x101 {
            return None;
        }
        let mut bytes = vec![0; len];
        if decoder.decode_all(range(block)?, &mut bytes).ok()? != len || !bytes.starts_with(b"<svg ") {
            return None;
        }
        svg.push(String::from_utf8(bytes).ok()?.into());
    }
    let mut result = BTreeMap::new();
    for path in paths.as_chunks::<24>().0 {
        let ptr = usize::from_le_bytes(*path.first_chunk()?);
        let len = usize::from_le_bytes(*path[8..].first_chunk()?);
        let id = usize::from_le_bytes(*path[16..].first_chunk()?);
        let name = std::str::from_utf8(image.read(ptr, len)?).ok()?;
        if !name.starts_with("icons/") || !name.ends_with(".svg") {
            return None;
        }
        result.insert(name.to_owned(), svg.get(id)?.clone());
    }
    Some(result)
}

pub(super) fn search(args: &Value) -> Result<Value, String> {
    static SOURCES: OnceLock<Option<Sources>> = OnceLock::new();
    let Some(&at) = BUNDLE.get() else {
        return Ok(Value::Null);
    };
    let Some(icons) = SOURCES.get_or_init(|| sources(&Image::host()?, at)) else {
        return Ok(Value::Null);
    };
    let query = args[0].as_str().ok_or("Missing search text")?;
    Ok(json!(
        icons
            .iter()
            .filter_map(|(name, svg)| svg.contains(query).then_some(name))
            .collect::<Vec<_>>()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::Pins;

    #[test]
    fn reads_the_bundled_icon_sources() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = bundle(&image).unwrap();
            let icons = sources(&image, at).unwrap();
            let names = crate::components::gpui::locate::icon_names(&image, "icons/Settings.svg").unwrap();
            assert!(icons["icons/Settings.svg"].contains("<path "));
            assert!(icons.values().all(|svg| svg.trim_end().ends_with("</svg>")));
            for (name, _) in names {
                assert!(icons.contains_key(&name), "{variable} missing {name}");
            }
            let mut pins = Pins::open(&image, "icon_viewer");
            pins.address("bundle", at);
        }
    }
}
