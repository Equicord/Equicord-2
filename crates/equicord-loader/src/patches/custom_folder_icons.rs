use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::functions_referencing;
use crate::api::settings_model;
use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::notifications::loaded_image;
#[cfg(all(windows, target_arch = "x86_64"))]
use crate::plugin_api::server_list;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{self, Op, Target};

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "custom_folder_face.rs"]
mod face;

#[repr(C)]
struct Element([u64; 4]);

type Render = unsafe extern "C-unwind" fn(usize, usize, *const u8, usize, usize, usize, usize) -> Element;
type Child = unsafe extern "C-unwind" fn(*mut Div, *const [u64; 4]) -> Div;

static RENDER: AtomicUsize = AtomicUsize::new(0);
static FIELD: AtomicUsize = AtomicUsize::new(0);
static CHILD: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static INSTALLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn ready() -> bool {
    INSTALLED.load(Ordering::Acquire) && gpui::is_ready()
}

thread_local! {
    static FOLDER: Cell<u64> = const { Cell::new(0) };
}

struct Restore(u64);

impl Drop for Restore {
    fn drop(&mut self) {
        FOLDER.set(self.0);
    }
}

unsafe extern "C-unwind" fn render_detour(
    rail: usize,
    index: usize,
    item: *const u8,
    a: usize,
    b: usize,
    c: usize,
    cx: usize,
) -> Element {
    // SAFETY: the renderer checks the item tag before using this field for the folder, menu and items keys.
    let id = unsafe {
        if item.cast::<u64>().read_unaligned() == u64::MAX {
            0
        } else {
            item.add(FIELD.load(Ordering::Relaxed)).cast::<u64>().read_unaligned()
        }
    };
    let _restore = Restore(FOLDER.replace(id));
    let render = || unsafe {
        // SAFETY: the trampoline takes the same seven arguments and returns the renderer's AnyElement.
        let original: Render = std::mem::transmute(RENDER.load(Ordering::Acquire));
        original(rail, index, item, a, b, c, cx)
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    if id != 0 && cx != 0 {
        // SAFETY: the renderer borrows its App through the last Context argument.
        let app = unsafe { (cx as *const *mut std::ffi::c_void).read() };
        // Check membership before the stock renderer consumes the record.
        // SAFETY: this is the folder variant verified above, still live.
        let hide = ready() && unsafe { server_list::hide_folder(id, item) };
        if hide {
            FOLDER.set(0);
        }
        return gpui::render_with_app(app, || {
            let mut tile = render();
            if hide && tile.0[0] != 0 {
                server_list::hide_tile(&mut tile.0);
            }
            tile
        });
    }
    render()
}

fn folder_background(id: u64, solid: bool) -> Option<[f32; 4]> {
    let Some(rgb) = crate::plugin_api::user_settings::folder_color(id) else {
        return solid.then_some([0.0, 0.0, 0.2, 1.0]);
    };
    let (h, s, l, _) = crate::components::theme_engine::rgba_u32_to_hsl(rgb << 8);
    Some([h / 360.0, s, l, if solid { 1.0 } else { 0.4 }])
}

struct Cover {
    url: String,
    size: f32,
    background: Option<[f32; 4]>,
}

fn configured_icon(id: u64) -> Option<Cover> {
    let (url, size, solid) = settings_model::with_read(|settings| {
        if !settings.get("plugins.CustomFolderIcons.enabled")?.as_bool()? {
            return None;
        }
        // CustomFolderIcons saves keys via BigInt.asUintN(64, id).
        // Only the shared rail API uses signed decimal targets.
        let entry = settings
            .get("plugins.CustomFolderIcons.folderIcons")?
            .get(id.to_string())?;
        let url = entry["url"].as_str()?.trim();
        if !url.starts_with("https://") {
            return None;
        }
        let size = entry["size"].as_f64().unwrap_or(100.0).clamp(25.0, 200.0) as f32;
        let solid = settings
            .get("plugins.CustomFolderIcons.solidIcon")
            .is_some_and(|v| v == true);
        Some((url.to_owned(), size, solid))
    })?;
    Some(Cover {
        url,
        size: 40.0 * size / 100.0,
        background: folder_background(id, solid),
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn slot_icon(id: u64, entries: &[crate::plugin_api::extensions::ExtensionEntry]) -> Option<Cover> {
    entries.iter().find_map(|entry| {
        let url = entry.meta["imageUrl"].as_str()?.trim();
        if !url.starts_with("https://") || url.len() > 8192 {
            return None;
        }
        let size = entry.meta["iconSize"].as_f64().unwrap_or(40.0).clamp(10.0, 80.0) as f32;
        let background = Gpui::slot_icon_colors(&entry.meta).2.or_else(|| {
            let rgb = server_list::folder_color(id)?;
            let (h, s, l, _) = crate::components::theme_engine::rgba_u32_to_hsl(rgb << 8);
            Some([h / 360.0, s, l, 0.4])
        });
        Some(Cover {
            url: url.to_owned(),
            size,
            background,
        })
    })
}

fn picture(id: u64, cover: Cover) -> Option<(Div, Div)> {
    let (asset, _) = loaded_image(&cover.url)?;
    let g = Gpui;
    let frame = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.size, 40.0);
        style.px::<4>(style.layout.corner_radii, 12.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 4u8);
        style.put(style.layout.overflow, [2u8; 2]);
        if let Some(background) = cover.background {
            style.background(background);
        }
    });
    let image = g.animated_cover_image(asset, cover.size, 0.0, id);
    let hidden = g.style(g.div(), |style| style.put(style.layout.display, 3u8));
    Some((g.child(frame, image), hidden))
}

unsafe extern "C-unwind" fn child_detour(parent: *mut Div, icon: *const [u64; 4]) -> Div {
    // SAFETY: the call target is saved before replacement.
    let original: Child = unsafe { std::mem::transmute(CHILD.load(Ordering::Acquire)) };
    let id = FOLDER.take();
    let replacement = std::panic::catch_unwind(|| {
        if id == 0 || !gpui::is_ready() {
            return None;
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        let entries = server_list::folder_entries(id);
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let entries = Vec::<crate::plugin_api::extensions::ExtensionEntry>::new();
        #[cfg(all(windows, target_arch = "x86_64"))]
        let cover = slot_icon(id, &entries).or_else(|| configured_icon(id));
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let cover = configured_icon(id);
        let picture = cover
            .filter(|_| Gpui.raster_ready())
            .and_then(|cover| picture(id, cover));
        (picture.is_some() || !entries.is_empty()).then_some((picture, entries))
    });
    let Ok(Some((picture, _entries))) = replacement else {
        // SAFETY: both arguments still belong to the native call.
        return unsafe { original(parent, icon) };
    };
    // SAFETY: ownership transfers once, either to the visible wrapper or
    // to a hidden child when the native face is replaced.
    let mut tile = unsafe { icon.read() };
    if let Some((frame, hidden)) = picture {
        let hidden = Gpui.push_any(hidden, tile);
        Gpui.into_any(Gpui.child(frame, hidden), tile.as_mut_ptr().cast());
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    server_list::attach_folder_badges(&mut tile, &_entries);
    // SAFETY: the native child consumes the original parent and prepared face.
    unsafe { original(parent, &tile) }
}

#[derive(Clone, Debug)]
struct Targets {
    render: usize,
    field: usize,
    site: usize,
    child: usize,
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn folder_layout(image: &Image) -> Result<(usize, usize), String> {
    let targets = targets(image)?;
    Ok((targets.render, targets.field))
}

fn targets(image: &Image) -> Result<Targets, String> {
    // The process installs against one host. Locate the renderer only once
    // before either the rail observer or the icon hook patches live code.
    #[cfg(not(test))]
    {
        static FOUND: std::sync::OnceLock<Result<Targets, String>> = std::sync::OnceLock::new();
        FOUND.get_or_init(|| locate(image)).clone()
    }
    #[cfg(test)]
    locate(image)
}

fn locate(image: &Image) -> Result<Targets, String> {
    let folders = functions_referencing(image, b"rail-folder");
    let menus = functions_referencing(image, b"folder-menu");
    let mut renderers = folders.intersection(&menus);
    let Some(&render) = renderers.next().filter(|_| renderers.next().is_none()) else {
        return Err("folder renderer missing or ambiguous".into());
    };
    let (_, end) = image.function_bounds(render).ok_or("folder renderer bounds missing")?;
    let calls = image.branches_of(render, Callees::DIRECT_AND_SLOT_CALLS);
    let pills = functions_referencing(image, b"{}-pill");
    let mut rails = calls.iter().filter(|(_, to)| pills.contains(to));
    let Some(&(rail_site, rail)) = rails.next().filter(|_| rails.next().is_none()) else {
        return Err("folder rail item missing or ambiguous".into());
    };
    let abi = arguments::abi(image).map_err(|_| "unknown folder ABI")?;
    arguments::forwards(image, render, if image.arm64 { 7 } else { 8 })
        .map_err(|err| err.describe("folder renderer"))?;
    let mut ids = BTreeMap::<(usize, i64), Vec<usize>>::new();
    let mut folder_end = 0;
    let mut folder_fields = BTreeSet::new();
    let mut result = None;
    flow::walk_with_output::<()>(image, render, end, |ins, state| {
        if let Op::Branch(otherwise) = ins.op
            && let Some(test) = state.test(ins)
            && test.cond == ops::Cond::Equal
            && test.size == 8
            && test.lhs
                == (Value::Loaded {
                    from: Holder::Argument(2),
                    offset: 0,
                    size: 8,
                })
            && test.rhs == Value::Constant(u64::MAX)
            && !test.and
        {
            folder_end = otherwise;
        }
        if ins.at < folder_end
            && let Op::Load { mem, pair, size: 8, .. } = ins.op
            && let Value::Offset {
                from: Holder::Argument(2),
                offset,
            } = state.address(mem, 0)
        {
            folder_fields.insert(offset);
            if pair.is_some() {
                folder_fields.insert(offset + 8);
            }
        }
        if let Op::Call(_) = ins.op
            && let Some(&(_, to)) = calls.iter().find(|&&(at, _)| at == ins.at)
        {
            if state.value(flow::output_register(abi)) == Value::Output {
                result = Some(to);
            }
            if let Value::Loaded {
                from: Holder::Argument(2),
                offset,
                size: 8,
            } = state.argument(1)
                && offset > 0
                && folder_fields.contains(&offset)
            {
                ids.entry((to, offset)).or_default().push(ins.at);
            }
        }
        ControlFlow::Continue(())
    });
    let mut output = result.ok_or("folder return missing")?;
    for _ in 0..3 {
        output = match ops::code(image, output, output + 8).first().map(|i| i.op) {
            Some(Op::Jump(Target::Direct(to))) => to,
            Some(Op::Jump(Target::Slot(slot))) => {
                image.slot(slot, Slots::InCode).ok_or("folder return thunk missing")?
            }
            _ => break,
        };
    }
    if output != gpui::locate::basics(image)?.into_any {
        return Err("folder return is not an AnyElement".into());
    }
    let mut fields = ids.iter().filter_map(|(&(_, offset), uses)| {
        matches!(uses.as_slice(), &[key,menu,items] if key<rail_site && rail_site<menu && menu<items)
            .then_some(offset as usize)
    });
    let Some(field) = fields.next().filter(|_| fields.next().is_none()) else {
        return Err("folder ID missing or ambiguous".into());
    };
    let rail_calls = image.branches_of(rail, Callees::DIRECT_AND_SLOT_CALLS);
    let mut children = rail_calls.windows(3).filter_map(|window| {
        let [(site, child), _, (_, again)] = window else {
            return None;
        };
        (child == again
            && calls.iter().filter(|(_, to)| to == child).count() >= 2
            && rail_calls.iter().filter(|(_, to)| to == child).count() == 2)
            .then_some((*site, *child))
    });
    let Some((site, child)) = children.next().filter(|_| children.next().is_none()) else {
        return Err("folder icon child missing or ambiguous".into());
    };
    arguments::forwards(image, child, if image.arm64 { 2 } else { 3 }).map_err(|err| err.describe("rail child"))?;
    Ok(Targets {
        render,
        field,
        site,
        child,
    })
}

pub fn install(image: &Image) -> String {
    let found = match targets(image) {
        Ok(found) => found,
        Err(err) => return format!("custom_folder_icons: {err}"),
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    let site = match face::install(image, &found) {
        Ok(site) => site,
        Err(err) => return format!("custom_folder_icons: {err}"),
    };
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let site = found.site;
    FIELD.store(found.field, Ordering::Relaxed);
    // SAFETY: the locator checks the folder item argument, forwarded arguments and return type.
    let hook = match unsafe { Hook::install(found.render, render_detour as *const () as usize, &RENDER) } {
        Ok(hook) => hook,
        Err(err) => return format!("custom_folder_icons: {err}"),
    };
    let detour = child_detour as *const () as usize;
    if let Err(err) = replace_direct_call(image, site, found.child, detour, || {
        CHILD.store(found.child, Ordering::Release);
        Ok(())
    }) {
        // SAFETY: installation runs before the rail can render.
        let _ = unsafe { hook.remove() };
        return format!("custom_folder_icons: {err}");
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    INSTALLED.store(true, Ordering::Release);
    format!("custom_folder_icons: hooked folder icon at {:#x}", site - image.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn folder_face_keeps_configured_unsigned_storage_keys() {
        let _home = settings_model::tests::Home::new("folder-icon-keys");
        settings_model::set("plugins.CustomFolderIcons.enabled", true);
        settings_model::put(
            "plugins.CustomFolderIcons.folderIcons",
            serde_json::json!({
                "18446744073709551611": { "url": "https://example.invalid/configured" },
                "-5": { "url": "https://example.invalid/signed" }
            }),
        );
        assert_eq!(
            configured_icon((-5i64) as u64).unwrap().url,
            "https://example.invalid/configured"
        );
        assert!(configured_icon(5).is_none());
        settings_model::remove("plugins.CustomFolderIcons.folderIcons");
        settings_model::remove("plugins.CustomFolderIcons.enabled");
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn folder_face_uses_one_secure_bounded_cover_in_priority_order() {
        use crate::plugin_api::extensions::ExtensionEntry;
        use serde_json::json;

        let image = |url, size| ExtensionEntry {
            slot: "server_list".into(),
            target: "-4".into(),
            owner: "Example".into(),
            id: "icon".into(),
            hidden: false,
            meta: json!({"position":"folder", "imageUrl":url, "iconSize": size}),
        };
        let entries = [
            image("http://example.invalid/ignored", 42),
            image("https://example.invalid/first", 100),
            image("https://example.invalid/second", 1),
        ];
        let cover = slot_icon((-4i64) as u64, &entries).unwrap();
        assert_eq!(cover.url, "https://example.invalid/first");
        assert_eq!(cover.size, 80.0);
        assert_eq!(slot_icon(4, &entries[2..]).unwrap().size, 10.0);
        assert!(slot_icon(4, &entries[..1]).is_none());
    }

    #[test]
    fn folder_background_tracks_cached_settings_and_signed_ids() {
        use crate::plugin_api::user_settings;
        use serde_json::json;

        let _guard = settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        user_settings::reset();
        user_settings::ingest(
            "READY",
            &json!({
                "user": {"id": "1"},
                "user_settings_proto": "",
                "user_settings": {"guild_folders": [{"id":42,"color":16711680},{"id":43,"color":16777216}]}
            }),
        );
        assert_eq!(folder_background(42, false), Some([0.0, 1.0, 0.5, 0.4]));
        assert_eq!(folder_background(43, false), None);
        assert_eq!(folder_background(43, true), Some([0.0, 0.0, 0.2, 1.0]));
        user_settings::ingest(
            "USER_SETTINGS_UPDATE",
            &json!({"guild_folders":[{"id":"42","color":0}]}),
        );
        assert_eq!(folder_background(42, true), Some([0.0, 0.0, 0.0, 1.0]));
        let rows = json!([{"id":{"value":"-4"},"color":{"value":"255"}}]);
        assert_eq!(
            user_settings::update_setting("guildFolders", "folders", &rows)["error"],
            user_settings::FOLDER_SETTINGS_STALE
        );
        assert_eq!(folder_background(42, true), Some([0.0, 0.0, 0.0, 1.0]));
        let proto = user_settings::folder_fixture_proto(&rows);
        user_settings::ingest(
            "USER_SETTINGS_PROTO_UPDATE",
            &json!({"settings": {"type": 1, "proto": proto}, "partial": true}),
        );
        assert_eq!(folder_background(42, false), None);
        assert_eq!(
            folder_background((-4i64) as u64, true),
            Some([2.0 / 3.0, 1.0, 0.5, 1.0])
        );
        user_settings::reset();
    }

    #[test]
    fn locates_the_folder_icon() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "custom_folder_icons");
            pins.address("render", found.render);
            pins.pin("folder_id_offset", Offset(found.field));
            pins.address("child_call", found.site);
            pins.address("child", found.child);
        }
    }
}
