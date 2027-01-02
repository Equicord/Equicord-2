use std::io::Read;

use ab_glyph::{Font, FontVec, Glyph, PxScaleFont, ScaleFont};
use read_fonts::tables::{glyf, kern::Kern, loca::Loca};
use read_fonts::{FontRef, TableProvider, types::GlyphId};

pub(super) const BYTES: usize = 4 << 20;
pub(super) const COUNT: usize = 2;

pub enum Source {
    System(usize),
    Supplied(Vec<Vec<u8>>),
}

impl Source {
    pub(super) fn system(name: &str) -> Result<Self, &'static str> {
        match name {
            "sans-serif" => Ok(Self::System(0)),
            "serif" => Ok(Self::System(1)),
            "monospace" => Ok(Self::System(2)),
            _ => Err("Unknown font family."),
        }
    }

    pub(super) fn load(self, px: f32, text: &str) -> Result<Vec<PxScaleFont<FontVec>>, &'static str> {
        let supplied = matches!(self, Self::Supplied(_));
        let data = match self {
            Self::System(index) => vec![system_file(index)?],
            Self::Supplied(files) => files,
        };
        if !(1..=COUNT).contains(&data.len()) || data.iter().map(Vec::len).sum::<usize>() > BYTES {
            return Err("Invalid font count or size.");
        }
        let mut fonts = Vec::with_capacity(data.len());
        let mut budget = 1 << 20;
        for bytes in data {
            #[cfg(windows)]
            let bytes = if supplied && bytes.starts_with(b"wOF2") {
                super::woff2::unpack(&bytes).ok_or("Invalid or unsupported WOFF2 font.")?
            } else {
                bytes
            };
            if supplied {
                check_tables(&bytes).ok_or("Invalid or unsupported TrueType tables.")?;
            }
            let face = FontVec::try_from_vec(bytes).map_err(|_| "Invalid font data.")?;
            let height = face.height_unscaled();
            if height <= 0.0 {
                return Err("Invalid font metrics.");
            }
            if supplied {
                check_outlines(&face, text, &mut budget).ok_or("Invalid or unsupported TrueType outlines.")?;
            }
            let scale = px * height / face.units_per_em().ok_or("Missing font metrics.")?;
            fonts.push(face.into_scaled(scale));
        }
        Ok(fonts)
    }
}

pub(super) fn glyph(fonts: &[PxScaleFont<FontVec>], c: char) -> (usize, Glyph) {
    let primary = fonts[0].scaled_glyph(c);
    if primary.id.0 == 0
        && let Some(next) = fonts.get(1)
    {
        let alternate = next.scaled_glyph(c);
        if alternate.id.0 != 0 {
            return (1, alternate);
        }
    }
    (0, primary)
}

// FontVec eagerly parses Unicode maps and kerning subtables, then consults maps per character.
fn check_tables(bytes: &[u8]) -> Option<()> {
    let font = FontRef::new(bytes).ok()?;
    let tables = font.table_directory().table_records();
    if tables.len() > 128
        || tables.windows(2).any(|pair| pair[0].tag() >= pair[1].tag())
        || tables
            .iter()
            .any(|entry| matches!(&entry.tag().to_be_bytes(), b"CFF " | b"CFF2"))
        || font.cmap().ok()?.num_tables() > 64
        || font.kern().is_ok_and(|table| match table {
            Kern::Ot(kern) => kern.n_tables() > 64,
            Kern::Aat(kern) => kern.n_tables() > 64,
        })
    {
        return None;
    }
    Some(())
}

// The rasterizer builds all curves of a composite before its pixel bounds are known.
// Count the expanded work, including repeated components, before allocating any curves.
fn check_outlines(face: &FontVec, text: &str, budget: &mut usize) -> Option<()> {
    let font = FontRef::new(face.as_slice()).ok()?;
    let loca = font.loca(None).ok()?;
    let outlines = font.glyf().ok()?;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        let id = GlyphId::new(face.glyph_id(c).0.into());
        let mut remaining = 1 << 16;
        count_points(&loca, &outlines, id, 0, &mut remaining)?;
        *budget = budget.checked_sub((1 << 16) - remaining)?;
    }
    Some(())
}

fn count_points(loca: &Loca<'_>, outlines: &glyf::Glyf<'_>, id: GlyphId, depth: u8, left: &mut usize) -> Option<()> {
    if depth > 16 {
        return None;
    }
    *left = left.checked_sub(1)?;
    match loca.get_glyf(id, outlines).ok()? {
        Some(glyf::Glyph::Simple(glyph)) => *left = left.checked_sub(glyph.num_points())?,
        Some(glyf::Glyph::Composite(glyph)) => {
            for part in glyph.components() {
                count_points(loca, outlines, part.glyph.into(), depth + 1, left)?;
            }
        }
        None => {}
    }
    Some(())
}

fn system_file(index: usize) -> Result<Vec<u8>, &'static str> {
    #[cfg(windows)]
    let path = std::path::PathBuf::from(std::env::var_os("WINDIR").ok_or("Missing Windows directory.")?)
        .join("Fonts")
        .join(["arial.ttf", "times.ttf", "cour.ttf"][index]);
    #[cfg(target_os = "macos")]
    let path = std::path::Path::new("/System/Library/Fonts/Supplemental")
        .join(["Arial.ttf", "Times New Roman.ttf", "Courier New.ttf"][index]);
    #[cfg(target_os = "linux")]
    let path = [
        "/usr/share/fonts/truetype/dejavu",
        "/usr/share/fonts/dejavu",
        "/usr/share/fonts/dejavu-sans-fonts",
    ]
    .iter()
    .map(|dir| std::path::Path::new(dir).join(["DejaVuSans.ttf", "DejaVuSerif.ttf", "DejaVuSansMono.ttf"][index]))
    .find(|path| path.is_file())
    .ok_or("DejaVu font unavailable.")?;
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(BYTES as u64 + 1).read_to_end(&mut data))
        .map_err(|_| "System font unavailable.")?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::super::{Job, Output};
    use super::*;

    fn render(font: Source) -> Vec<u8> {
        let image = Job::Text {
            text: "ÀÉ xyz\nword".to_owned(),
            width: 96,
            font,
            px: 16.0,
            padding: 4,
            color: 0xffff_ffff,
            background: 0,
        };
        let Output::Frames(mut frames) = image.run().unwrap() else {
            panic!()
        };
        frames.remove(0).into_buffer().into_raw()
    }

    #[test]
    fn image_font_preserves_layout_and_uses_the_second_face_only_for_missing_glyphs() {
        let data = system_file(0).unwrap();
        let expected = render(Source::system("sans-serif").unwrap());
        assert!(expected.iter().any(|&v| v > 0));
        assert_eq!(render(Source::Supplied(vec![data.clone()])), expected);

        // Leave metrics and outlines intact but remove Unicode mappings from the first face.
        let mut no_map = data.clone();
        let face = FontRef::new(&no_map).unwrap();
        let cmap = face
            .table_directory()
            .table_records()
            .iter()
            .find(|table| table.tag() == read_fonts::types::Tag::new(b"cmap"))
            .unwrap()
            .offset() as usize;
        no_map[cmap + 2..cmap + 4].copy_from_slice(&65_u16.to_be_bytes());
        assert!(check_tables(&no_map).is_none());
        no_map[cmap + 2..cmap + 4].fill(0);
        let pair = Source::Supplied(vec![no_map, data.clone()]);
        let fonts = pair.load(16.0, "x").unwrap();
        assert_eq!(glyph(&fonts, 'x').0, 1);
        let pair = Source::Supplied(vec![data.clone(), data]);
        let fonts = pair.load(16.0, "x").unwrap();
        assert_eq!(glyph(&fonts, 'x').0, 0);
    }

    #[test]
    fn image_font_rejects_invalid_data_and_excessive_glyph_work() {
        for files in [
            vec![],
            vec![vec![1]; 3],
            vec![vec![]],
            vec![vec![1; BYTES], vec![1]],
            vec![vec![0; 48]],
        ] {
            assert!(Source::Supplied(files).load(16.0, "x").is_err());
        }
        assert!(Source::system("../file").is_err());
        let face = FontVec::try_from_vec(system_file(0).unwrap()).unwrap();
        assert!(check_outlines(&face, "é", &mut 0).is_none());
        assert!(check_outlines(&face, "é", &mut 4096).is_some());
    }

    #[cfg(feature = "quickjs")]
    #[test]
    fn image_font_copies_typed_array_views_before_returning_to_quickjs() {
        use rquickjs::{Array, Context, Runtime};

        let runtime = Runtime::new().unwrap();
        let context = Context::full(&runtime).unwrap();
        context.with(|ctx| {
            let args: Array = ctx
                .eval(
                    r#"[
                { text: "A", size: 16, padding: 0, color: 1, background: 0,
                  font: [new Uint8Array([1, 2, 3]).subarray(1), new Uint8Array([4])] }
            ]"#,
                )
                .unwrap();
            let (_slot, job) = Job::read(&ctx, "text", args.clone(), 40, 0).unwrap();
            let Job::Text {
                font: Source::Supplied(files),
                ..
            } = job
            else {
                panic!()
            };
            assert_eq!(files, [vec![2, 3], vec![4]]);
            let item: rquickjs::Object = args.get(0).unwrap();
            let too_big: Array = ctx.eval("[new Uint8Array(4 << 20), new Uint8Array(1)]").unwrap();
            item.set("font", too_big).unwrap();
            assert!(Job::read(&ctx, "text", args, 40, 0).is_err());
        });
    }

    #[cfg(not(feature = "quickjs"))]
    #[test]
    fn image_font_preserves_order_and_limits_in_stardust() {
        use super::super::stardust::prepare;
        use serde_json::json;

        let request = json!({"text":"A","size":16,"padding":0,"color":1,"background":0,"font":["AgM=", "BA=="]});
        let (_slot, job) = prepare("text", std::slice::from_ref(&request), 40, 0).unwrap();
        let Job::Text {
            font: Source::Supplied(files),
            ..
        } = job
        else {
            panic!()
        };
        assert_eq!(files, [vec![2, 3], vec![4]]);
        for invalid in [
            json!([]),
            json!(["AgM=", "BA==", "AA=="]),
            json!(["!"]),
            json!(["A".repeat(BYTES.div_ceil(3) * 4 + 1)]),
        ] {
            let mut input = request.clone();
            input["font"] = invalid;
            assert!(prepare("text", &[input], 40, 0).is_err());
        }
    }
}
