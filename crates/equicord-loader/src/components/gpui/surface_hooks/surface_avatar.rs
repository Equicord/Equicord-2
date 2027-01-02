//! Read the avatar URL chosen by Phoenix before the child requests layout.
//! Only native avatar surfaces and explicitly referenced CSS variables participate.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use super::super::{surface_identity, surface_layers, surface_resolver};
use super::Div;
use super::locate::{StyleSites, body, target};
use crate::utils::image::{Image, Survivors};

const SIZES: [&str; 6] = ["128", "256", "512", "1024", "2048", "4096"];

pub(in super::super) fn requested(value: &str) -> u8 {
    value.split("--avatar-url-").skip(1).fold(0, |mask, suffix| {
        let size = suffix.split([',', ')']).next().unwrap_or_default().trim_end();
        match SIZES.iter().position(|s| *s == size) {
            Some(index) => mask | (1 << index),
            None => mask,
        }
    })
}

#[derive(Clone, Copy, PartialEq)]
struct Tables {
    media: usize,
    live: usize,
    picture: usize,
    profile: usize,
    motion: usize,
    url: usize,
}

static TABLES: OnceLock<Tables> = OnceLock::new();

fn only(mut items: impl Iterator<Item = usize>) -> Option<usize> {
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

fn calls(code: &[Instruction]) -> BTreeSet<usize> {
    code.iter().filter_map(target).collect()
}

fn field(i: &Instruction, offset: u64) -> bool {
    i.memory_base() != Register::None && i.memory_index() == Register::None && i.memory_displacement64() == offset
}

// A native trait object stores its table immediately after its data pointer.
// Verify the object layout in the table as well as the actual store.
fn table(image: &Image, code: &[Instruction], size: usize, offset: u64) -> Option<usize> {
    only(code.windows(2).filter_map(|w| {
        let [lea, store] = w else { return None };
        if lea.mnemonic() != Mnemonic::Lea
            || !lea.is_ip_rel_memory_operand()
            || store.code() != Code::Mov_rm64_r64
            || store.op1_register() != lea.op0_register()
            || !field(store, offset)
        {
            return None;
        }
        let table = lea.ip_rel_memory_address() as usize;
        (image.read_uint(table + 8, 8)? == size && image.read_uint(table + 16, 8)? == 8).then_some(table)
    }))
}

fn drawable(image: &Image, builder: &[Instruction], layout_state: u64, size: usize) -> Option<usize> {
    only(calls(builder).into_iter().filter_map(|call| {
        let code = body(image, call)?;
        let table = table(image, &code, size, 16)?;
        let layout = surface_resolver::drawable_method(image, table, 4)?;
        let drop = body(image, image.read_uint(table, 8)?)?;
        let layout = body(image, layout)?;
        let value = body(image, drop.iter().find_map(target)?)?;
        let source = match layout_state {
            0x568 => value.iter().any(|i| i.mnemonic() == Mnemonic::Lea && field(i, 0x4f8)),
            0x618 => {
                let live = body(image, value.iter().find_map(target)?)?;
                value
                    .iter()
                    .any(|i| i.code() == Code::Cmp_rm32_imm8 && field(i, 0x10) && i.immediate8() == 2)
                    && live.iter().any(|i| i.code() == Code::Mov_r64_rm64 && field(i, 0x2a8))
            }
            _ => false,
        };
        // The state after the owned value starts at zero. A child which has
        // already requested layout must never be treated as fresh content.
        (source
            && layout
                .iter()
                .any(|i| i.code() == Code::Mov_rm8_imm8 && field(i, layout_state) && i.immediate8() == 0)
            && drop.iter().any(|i| {
                i.mnemonic() == Mnemonic::Add
                    && i.op1_kind() == OpKind::Immediate32to64
                    && i.immediate32to64() == layout_state as i64
            }))
        .then_some(table)
    }))
}

fn source_tables(image: &Image, builder: &[Instruction]) -> Option<(usize, usize)> {
    // The Leyline media builder creates its Media in two branches, using
    // the same URL conversion for the static and animated forms.
    let media = only(
        calls(builder)
            .into_iter()
            .filter(|&call| builder.iter().filter_map(target).filter(|&t| t == call).count() == 2),
    )?;
    for convert in calls(&body(image, media)?) {
        let Some(code) = body(image, convert) else { continue };
        if !code.iter().any(|i| i.mnemonic() == Mnemonic::Lea && field(i, 0x68)) {
            continue;
        }
        let mut motion = None;
        let mut url = None;
        for make in calls(&code) {
            let Some(wrap) = body(image, make) else { continue };
            if !wrap
                .iter()
                .any(|i| i.code() == Code::Mov_rm64_imm32 && field(i, 0) && i.immediate32to64() == 4)
            {
                continue;
            }
            if let Some(pair) = table(image, &wrap, 0x28, 16)
                && wrap.iter().any(|i| i.code() == Code::Movups_xmm_xmmm128 && field(i, 8))
            {
                motion = Some(pair);
            }
            if let Some(source) = table(image, &wrap, 0x90, 16) {
                let drop = body(image, image.read_uint(source, 8)?)?;
                // The ref-counted URL owns a SharedString at +0x40 after
                // both Arc counts. Its destructor tests the owned-string tag.
                if drop
                    .iter()
                    .any(|i| i.code() == Code::Cmp_rm8_imm8 && field(i, 0x40) && i.immediate8() == 25)
                {
                    url = Some(source);
                }
            }
        }
        if let Some(tables) = motion.zip(url) {
            return Some(tables);
        }
    }
    None
}

fn locate(image: &Image) -> Result<Tables, String> {
    let (make, into_live, live, picture) = image
        .choose_in_file(&[b"mana-image/src/media/live.rs"], 6, Survivors::One, |(make, _)| {
            let code = body(image, make).ok_or("live image constructor unavailable")?;
            let picture = table(image, &code, 0x150, 0x4d8).ok_or("live Leyline pictures unavailable")?;
            let drop = image
                .read_uint(picture, 8)
                .and_then(|drop| body(image, drop))
                .ok_or("no picture drop")?;
            let second = drop
                .iter()
                .find(|i| i.mnemonic() == Mnemonic::Jmp)
                .and_then(|i| body(image, i.near_branch_target() as usize))
                .ok_or("missing second picture")?;
            if !drop.iter().any(|i| {
                i.mnemonic() == Mnemonic::Add && i.op1_kind() == OpKind::Immediate32to64 && i.immediate32to64() == 0xa8
            }) || !second
                .iter()
                .any(|i| i.code() == Code::Cmp_rm8_imm8 && field(i, 0x68) && i.immediate8() == 25)
            {
                return Err("unsupported Leyline picture source".into());
            }
            let into_live = only(calls(&code).into_iter().filter_map(|call| {
                let boxed = body(image, call)?;
                if !boxed.iter().any(|i| {
                    i.is_ip_rel_memory_operand()
                        && image.read(i.ip_rel_memory_address() as usize, 41)
                            == Some(b"mana_image::media::live::LiveImageElement")
                }) {
                    return None;
                }
                Some(call)
            }))
            .ok_or("LiveImageElement constructor unavailable")?;
            let live = drawable(
                image,
                &body(image, into_live).ok_or("missing live builder")?,
                0x618,
                0x690,
            )
            .ok_or("LiveImageElement drawable unavailable")?;
            Ok((make, into_live, live, picture))
        })
        .named("Leyline live image")?;
    // The profile uses the same LiveImageElement but owns Mana's avatar
    // renderer, not a Leyline picture. Verify its face id and the drop of
    // the MediaSource at the front of the 0x180-byte render state.
    let profile = image
        .choose_in_file(&[b"mana-image/src/media/live.rs"], 6, Survivors::One, |(render, _)| {
            let code = body(image, render).ok_or("no avatar renderer")?;
            let profile = table(image, &code, 0x180, 0xe40).ok_or("no avatar render state")?;
            let drop = image
                .read_uint(profile, 8)
                .and_then(|drop| body(image, drop))
                .ok_or("no avatar drop")?;
            if !code.iter().any(|i| target(i) == Some(into_live))
                || !code.iter().any(|i| {
                    i.is_ip_rel_memory_operand() && image.read(i.ip_rel_memory_address() as usize, 4) == Some(b"face")
                })
                || !code.iter().any(|i| {
                    i.is_ip_rel_memory_operand()
                        && image.read(i.ip_rel_memory_address() as usize, 11) == Some(b"mana-avatar")
                })
                || !drop
                    .iter()
                    .find_map(target)
                    .is_some_and(|source| code.iter().any(|i| target(i) == Some(source)))
            {
                return Err("unknown avatar source".into());
            }
            Ok(profile)
        })
        .named("Mana avatar")?;
    let parents: BTreeSet<_> = image
        .callers(make)
        .into_iter()
        .filter_map(|call| image.function_start(call))
        .collect();
    let backend = only(parents.into_iter()).ok_or("Leyline image backend is ambiguous")?;
    let targets = calls(&body(image, backend).ok_or("Leyline image backend unavailable")?);
    image
        .choose_in_file(&[b"leyline/src/gpui_media.rs"], 47, Survivors::One, |(make, _)| {
            if !targets.contains(&make) {
                return Err("not the image backend".into());
            }
            let code = body(image, make).ok_or("unsupported media builder")?;
            let media = drawable(image, &code, 0x568, 0x5f8).ok_or("Media drawable unavailable")?;
            let (motion, url) = source_tables(image, &code).ok_or("Media URL sources unavailable")?;
            Ok(Tables {
                media,
                live,
                picture,
                profile,
                motion,
                url,
            })
        })
        .named("Leyline avatar images")
}

pub(super) fn prepare(image: &Image) -> Result<(), String> {
    TABLES
        .set(locate(image)?)
        .map_err(|_| "avatar images already prepared".to_owned())
}

impl Tables {
    // Only inspect a live, freshly constructed Drawable. GPUI moves the
    // RenderOnce contents during layout and sets the trailing state tag.
    unsafe fn resource(&self, drawable: *const u8, kind: usize) -> Option<*const [u8; 24]> {
        if kind == self.media && unsafe { *drawable.add(0x568) } == 0 {
            // Media stores its source after the Div.
            return unsafe { self.media_url(drawable.add(0x4f8)) };
        }
        if kind != self.live
            || unsafe { *drawable.add(0x618) } != 0
            || unsafe { drawable.add(0x10).cast::<u32>().read() } == 2
        {
            return None;
        }
        let ptr = unsafe { drawable.add(0x10 + 0x2a8).cast::<*const u8>().read() };
        if ptr.is_null() || !ptr.cast::<usize>().is_aligned() {
            return None;
        }
        let table = unsafe { drawable.add(0x10 + 0x2b0).cast::<usize>().read() };
        if table == self.profile {
            return unsafe { self.media_url(ptr.add(0x10)) };
        }
        // Leyline stores two 0xa8-byte pictures after the Arc header.
        // The latter owns the actual override.
        (table == self.picture).then(|| unsafe { ptr.add(0x10 + 0xa8 + 0x68).cast() })
    }

    unsafe fn media_url(&self, media: *const u8) -> Option<*const [u8; 24]> {
        match unsafe { media.cast::<usize>().read() } {
            0 => return Some(unsafe { media.add(8).cast() }),
            4 => {}
            _ => return None,
        }
        let ptr = unsafe { media.add(8).cast::<*const u8>().read() };
        if ptr.is_null() || !ptr.cast::<usize>().is_aligned() {
            return None;
        }
        let tag = unsafe { media.add(16).cast::<usize>().read() };
        let source = if tag == self.motion {
            // The animated and static variants are built from the same
            // Picture.src. Keep its native URL and animation flags.
            if unsafe { ptr.add(0x18).cast::<usize>().read() } != self.url {
                return None;
            }
            unsafe { ptr.add(0x10).cast::<*const u8>().read() }
        } else if tag == self.url {
            ptr
        } else {
            return None;
        };
        if source.is_null() || !source.cast::<usize>().is_aligned() {
            return None;
        }
        Some(unsafe { source.add(0x10 + 0x40).cast() })
    }

    unsafe fn avatar<'a>(
        &self,
        div: &'a Div,
        children: usize,
        image: &'a Image,
        wrapper: Option<(usize, usize)>,
    ) -> Option<&'a str> {
        let mut result = None;
        // SAFETY: caller borrows the parent before its child layout. Only
        // the verified child array and freshly constructed Drawables are read.
        for (drawable, kind) in unsafe { surface_layers::child_drawables(div, children) }? {
            if drawable.is_null() || !drawable.cast::<usize>().is_aligned() {
                continue;
            }
            let source = if let Some(text) = unsafe { self.resource(drawable, kind) } {
                unsafe { surface_identity::read_shared_text(&*text, 512, Some(image)) }
            } else if let Some((layout, offset)) = wrapper
                && surface_resolver::drawable_method(image, kind, 4) == Some(layout)
            {
                // Leyline can wrap the avatar in a single plain box to
                // contain a decoration. Never walk other subtrees.
                let div = unsafe { &*drawable.add(offset).cast::<Div>() };
                unsafe { self.avatar(div, children, image, None) }
            } else {
                None
            };
            if let Some(url) = source.filter(|url| avatar_url(url))
                && result.replace(url).is_some()
            {
                return None;
            }
        }
        result
    }
}

pub(super) unsafe fn capture(div: &Div, identity: usize, name: &str, key: Option<u64>, sites: &StyleSites) {
    if !(message_avatar(name) || name == "profile-avatar-face" && key.is_some()) {
        return;
    }
    let requested = super::surface_css::avatar_sizes();
    if requested == 0 {
        return;
    }
    let (Some(tables), Some(image), Some(field)) =
        (TABLES.get(), super::IMAGE.get(), surface_layers::prepared_children())
    else {
        return;
    };
    let wrapper = sites
        .request_layout
        .and_then(|(layout, field)| Some((layout, field.checked_sub(sites.div_field)?)));
    // SAFETY: the current Div and its children are borrowed during layout.
    if let Some(url) = unsafe { tables.avatar(div, field, image, wrapper) } {
        super::surface_css::record_avatar(identity, name, key, variables(url, requested));
    }
}

fn snowflake(text: &str) -> bool {
    !text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit()) && text.parse::<u64>().is_ok()
}

fn message_avatar(id: &str) -> bool {
    id.strip_prefix("message-avatar-trigger-")
        .or_else(|| id.strip_prefix("message-avatar-"))
        .is_some_and(snowflake)
}

fn image_hash(file: &str) -> bool {
    let Some((hash, ext)) = file.rsplit_once('.') else {
        return false;
    };
    let hash = hash.strip_prefix("a_").unwrap_or(hash);
    matches!(ext, "png" | "gif" | "jpg" | "jpeg" | "webp" | "avif")
        && hash.len() == 32
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

// Only public Discord avatar resources can become CSS. Preserve the native
// file and animation policy. Never synthesize an avatar from the current user.
fn avatar_url(source: &str) -> bool {
    let Some(path) = source.strip_prefix("https://cdn.discordapp.com/") else {
        return false;
    };
    let path = if let Some((path, query)) = path.split_once('?') {
        let mut size = false;
        let mut animated = false;
        for field in query.split('&') {
            match field.split_once('=') {
                Some(("size", n)) if !size && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u16>().is_ok() => {
                    size = true;
                }
                Some(("animated", "true" | "false")) if !animated => animated = true,
                _ => return false,
            }
        }
        path
    } else {
        path
    };
    let mut segments = path.split('/');
    let supported = match segments.next() {
        Some("avatars") => segments.next().is_some_and(snowflake) && segments.next().is_some_and(image_hash),
        Some("guilds") => {
            segments.next().is_some_and(snowflake)
                && segments.next() == Some("users")
                && segments.next().is_some_and(snowflake)
                && segments.next() == Some("avatars")
                && segments.next().is_some_and(image_hash)
        }
        Some("embed") => {
            segments.next() == Some("avatars")
                && matches!(
                    segments.next(),
                    Some("0.png" | "1.png" | "2.png" | "3.png" | "4.png" | "5.png")
                )
        }
        _ => false,
    };
    supported && segments.next().is_none()
}

fn variables(source: &str, requested: u8) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    if requested == 0 || !avatar_url(source) {
        return values;
    }
    let size_start = source.find("size=").map(|at| at + "size=".len());
    for (index, size) in SIZES.iter().enumerate() {
        if requested & (1 << index) != 0 {
            let mut url = source.to_owned();
            if let Some(start) = size_start {
                let len = source[start..].find('&').unwrap_or(source.len() - start);
                url.replace_range(start..start + len, size);
            }
            values.insert(format!("--avatar-url-{size}"), format!(r#"url("{url}")"#));
        }
    }
    values
}

#[test]
fn avatar_css_locates_native_media_and_live_picture_owners() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let tables = locate(&image).expect("Leyline and Mana image types");
    let all = [
        tables.media,
        tables.live,
        tables.picture,
        tables.profile,
        tables.motion,
        tables.url,
    ];
    assert_eq!(all.into_iter().collect::<BTreeSet<_>>().len(), all.len());
}

#[test]
fn avatar_css_keeps_the_displayed_asset_and_only_changes_requested_sizes() {
    let sizes = requested("var(--avatar-url-128, var(--avatar-url-4096))");
    assert_eq!(sizes, 0b100001);
    assert_eq!(requested("var(--avatar-url-128x) var(--avatar-url-64)"), 0);
    let url = "https://cdn.discordapp.com/guilds/123/users/456/avatars/a_0123456789abcdef0123456789abcdef.webp?size=80&animated=true";
    let vars = variables(url, sizes);
    assert_eq!(vars.len(), 2);
    assert_eq!(
        vars["--avatar-url-128"],
        format!(r#"url("{}")"#, url.replace("size=80", "size=128"))
    );
    assert_eq!(
        vars["--avatar-url-4096"],
        format!(r#"url("{}")"#, url.replace("size=80", "size=4096"))
    );
    let fallback = "https://cdn.discordapp.com/embed/avatars/3.png";
    assert_eq!(
        variables(fallback, 1)["--avatar-url-128"],
        format!(r#"url("{fallback}")"#)
    );
    for invalid in [
        "https://cdn.discordapp.com/embed/avatars/3.png?secret=1",
        "https://cdn.discordapp.com/embed/avatars/3.png?size=128&size=512",
        "https://cdn.discordapp.com/embed/avatars/3.png?size=64\")",
        "https://cdn.discordapp.com/attachments/1/2/file.png",
        "https://cdn.discordapp.com.example.org/embed/avatars/0.png",
        "data:image/png;base64,test",
    ] {
        assert!(variables(invalid, sizes).is_empty());
    }
    assert!(message_avatar("message-avatar-1234567890123456789"));
    assert!(message_avatar("message-avatar-trigger-1234567890123456789"));
    assert!(!message_avatar("message-avatar-0"));
    assert!(!message_avatar("message-avatar-42-decoration"));
}

#[test]
fn avatar_css_rejects_moved_and_unrelated_children() {
    let tables = Tables {
        media: 1,
        live: 2,
        picture: 3,
        profile: 7,
        motion: 4,
        url: 5,
    };
    let mut child = [0usize; 0x690 / 8];
    let mut pair = [0usize; 0x38 / 8];
    let url = [0usize; 0xa0 / 8];
    let pictures = [0usize; 0x160 / 8];
    let profile = [0usize; 0x190 / 8];
    let read = |child: &[usize], kind| {
        // SAFETY: all fixtures above own the full constructor allocation and
        // every pointer below is live until the last read.
        unsafe { tables.resource(child.as_ptr().cast(), kind) }.map(|ptr| ptr as usize)
    };
    assert_eq!(read(&child, 6), None);
    assert_eq!(read(&child, tables.media), Some(child.as_ptr() as usize + 0x500));
    child[0x4f8 / 8] = 4;
    child[0x508 / 8] = tables.motion;
    pair[2] = url.as_ptr() as usize;
    child[0x500 / 8] = pair.as_ptr() as usize;
    assert_eq!(read(&child, tables.media), None);
    pair[3] = tables.url;
    child[0x500 / 8] = pair.as_ptr() as usize;
    assert_eq!(read(&child, tables.media), Some(url.as_ptr() as usize + 0x50));
    child[0x568 / 8] = 1;
    assert_eq!(read(&child, tables.media), None);
    child[0x2b8 / 8] = pictures.as_ptr() as usize;
    assert_eq!(read(&child, tables.live), None);
    child[0x2b8 / 8] = profile.as_ptr() as usize;
    child[0x2c0 / 8] = tables.profile;
    assert_eq!(read(&child, tables.live), Some(profile.as_ptr() as usize + 0x18));
    child[0x2b8 / 8] = pictures.as_ptr() as usize;
    child[0x2c0 / 8] = tables.picture;
    assert_eq!(read(&child, tables.live), Some(pictures.as_ptr() as usize + 0x120));
    child[0x10 / 8] = 2;
    assert_eq!(read(&child, tables.live), None);
    child[0x10 / 8] = 0;
    child[0x618 / 8] = 1;
    assert_eq!(read(&child, tables.live), None);
}
