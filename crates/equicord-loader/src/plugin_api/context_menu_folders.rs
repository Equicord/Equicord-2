//! Guild folders use a distinct Leyline menu. Its captured, signed folder
//! ID belongs to the rail item, independently of the selected guild.

use super::*;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;

static MENU: AtomicUsize = AtomicUsize::new(0);
static CLICK: AtomicUsize = AtomicUsize::new(0);
static SUBMENU: AtomicUsize = AtomicUsize::new(0);
static FOLDER: AtomicUsize = AtomicUsize::new(0);

struct Sites {
    menu: usize,
    click: usize,
    submenu: usize,
    folder: usize,
}

fn callbacks(image: &Image, function: usize) -> Vec<usize> {
    let Some((start, end)) = image.function_bounds(function) else {
        return Vec::new();
    };
    // The menu passes two Fn vtables, one for selecting a row and one
    // for opening its children. Both retain the shared callback in slot 4.
    flow::references(image, start, end)
        .into_iter()
        .filter_map(|(_, table)| image.slot(table + 4 * size_of::<usize>(), Slots::InCode))
        .collect()
}

fn locate(image: &Image, leyline: &Leyline) -> Option<Sites> {
    let markers = functions_referencing(image, b"SERVER_FOLDER_MARK_AS_READ");
    let collapse = functions_referencing(image, b"folder-collapse");
    let mut builders = markers.intersection(&collapse);
    let &menu = builders.next()?;
    if builders.next().is_some() {
        return None;
    }
    let rows = image.branches_of(menu, Callees::CALLS);
    if grow_one_x86(image, rows.into_iter())? != (leyline.grow, leyline.size) {
        return None;
    }
    let parent = image.function_start(image.only_caller(menu)?)?;
    let sites = functions_referencing(image, b"Folder Settings has no workspace to open");
    let [settings] = sites.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let click = image.function_start(image.only_caller(settings)?)?;
    let (start, end) = image.function_bounds(click)?;
    // The action reads the ID out of its capture and forwards it unchanged
    // when opening Folder Settings. Derive that field from the actual call.
    let folder = flow::walk(image, start, end, |ins, state| {
        if ins.op == Op::Call(Target::Direct(settings))
            && let Value::Loaded {
                from: Holder::Argument(0),
                offset,
                size: 8,
            } = state.argument(1)
        {
            return ControlFlow::Break(offset);
        }
        ControlFlow::Continue(())
    })?;
    let clicks = image.callees(click, Callees::CALLS);
    let mut capture = None;
    let mut submenu = None;
    let first = functions_referencing(image, b"move-to-first");
    let last = functions_referencing(image, b"move-to-last");
    for adapter in callbacks(image, parent) {
        let Some((start, end)) = image.function_bounds(adapter) else {
            continue;
        };
        if callbacks(image, adapter).contains(&click) {
            // The adapter constructs the click capture by copying the ID
            // from the outer closure before moving it into an Rc.
            capture = flow::walk(image, start, end, |ins, state| {
                if matches!(ins.op, Op::Call(_))
                    && let Value::Stack(out) = state.argument(0)
                    && let Value::Loaded {
                        from: Holder::Argument(1),
                        offset,
                        size: 8,
                    } = state.pointee(Value::Stack(out + folder))
                {
                    return ControlFlow::Break(offset);
                }
                ControlFlow::Continue(())
            });
        }
        // The submenu adapter borrows the clicked row ID with the same
        // SharedString accessor as the top-level click handler.
        if let Some(target) = flow::walk(image, start, end, |ins, state| {
            if let Op::Call(Target::Direct(target)) = ins.op
                && first.contains(&target)
                && last.contains(&target)
                && let Value::Returned(Some(text)) = state.argument(3)
                && state.argument(4) == Value::SecondReturned(Some(text))
                && clicks.contains(&text)
            {
                return ControlFlow::Break(target);
            }
            ControlFlow::Continue(())
        }) {
            submenu = Some(target);
        }
    }
    let capture = capture?;
    let (start, end) = image.function_bounds(parent)?;
    let mut forwarded = false;
    flow::walk(image, start, end, |ins, state| {
        if ins.op == Op::Call(Target::Direct(menu)) {
            forwarded = state.argument(2) == Value::Argument(1);
        } else if forwarded
            && matches!(ins.op, Op::Call(_))
            && let Value::Stack(data) = state.argument(0)
            && state.pointee(Value::Stack(data + capture)) == Value::Argument(1)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })?;
    let submenu = submenu?;
    for (target, count) in [(menu, 6), (click, 4), (submenu, 5)] {
        arguments::forwards(image, target, count).ok()?;
    }
    Some(Sites {
        menu,
        click,
        submenu,
        folder: folder.try_into().ok()?,
    })
}

fn details(folder: u64) -> MenuDetails {
    MenuDetails {
        subject: Some(("folderId", folder)),
        ..MenuDetails::default()
    }
}

fn current(folder: u64) -> bool {
    folder != 0 && snapshotted_menu_context().1 == details(folder) && crate::plugin_api::server_list::has_folder(folder)
}

extern "C-unwind" fn click(closure: *const u8, a: usize, b: usize, c: usize) {
    let ours = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the callback begins with the borrowed row ID. locate
        // follows the captured folder into the native settings action.
        let (id, folder) = unsafe {
            (
                read_shared_string(closure)?,
                closure
                    .add(FOLDER.load(Ordering::Acquire))
                    .cast::<u64>()
                    .read_unaligned(),
            )
        };
        if !id.starts_with(LEYLINE_ID_PREFIX) {
            return None;
        }
        if current(folder) {
            click_leyline(&id, || {});
        }
        Some(())
    }));
    if let Ok(Some(())) = ours {
        return;
    }
    // SAFETY: forward all four arguments for stock actions.
    let original: extern "C-unwind" fn(*const u8, usize, usize, usize) =
        unsafe { core::mem::transmute(CLICK.load(Ordering::Acquire)) };
    original(closure, a, b, c);
}

extern "C-unwind" fn submenu(out: usize, closure: usize, folder: u64, id: *const u8, len: usize) -> usize {
    if current(folder) && populate_submenu(out, id, len, || {}) {
        return out;
    }
    // SAFETY: the menu adapter forwards the closure, folder and row ID slice.
    let original: extern "C-unwind" fn(usize, usize, u64, *const u8, usize) -> usize =
        unsafe { core::mem::transmute(SUBMENU.load(Ordering::Acquire)) };
    original(out, closure, folder, id, len)
}

extern "C-unwind" fn menu(out: usize, client: usize, folder: u64, guilds: usize, len: usize, enabled: u8) -> usize {
    // SAFETY: the verified folder builder returns its Vec into out.
    let original: extern "C-unwind" fn(usize, usize, u64, usize, usize, u8) -> usize =
        unsafe { core::mem::transmute(MENU.load(Ordering::Acquire)) };
    let result = original(out, client, folder, guilds, len, enabled);
    let Some(leyline) = LEYLINE.get() else { return result };
    if out == 0 || out != result || !crate::plugin_api::server_list::has_folder(folder) {
        return result;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the folder menu uses the same row stride and grow helper.
        unsafe { leyline_menu::append(leyline, out, leyline_menu::Menu::Folder, details(folder)) };
    }));
    result
}

pub(super) fn install(image: &Image, leyline: &Leyline) -> Result<usize, String> {
    let sites = locate(image, leyline).ok_or("folder menu or capture unavailable")?;
    FOLDER.store(sites.folder, Ordering::Release);
    // SAFETY: each native ABI and the shared folder context were checked.
    // Install the producer last so a partial install cannot add dead rows.
    unsafe {
        Hook::install_all(&[
            (sites.click, click as *const () as usize, &CLICK),
            (sites.submenu, submenu as *const () as usize, &SUBMENU),
            (sites.menu, menu as *const () as usize, &MENU),
        ])
    }
    .map_err(|(_, error)| error)?;
    Ok(sites.menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_menu_additions_keep_signed_context_and_skip_native_or_duplicate_rows() {
        const TARGET: &str = leyline_menu::Menu::Folder.target();
        let mut payload = json!({});
        details((-4i64) as u64).add_to(&mut payload);
        assert_eq!(payload, json!({"folderId":"-4"}));
        let groups = json!([
            [{"native":0,"id":"folder-settings","label":"Dossier"}],
            [{"owner":"One","id":"icon","label":"Icon"},{"owner":"One","id":"icon","label":"Duplicate"}],
            [{"owner":"Two","id":"icon","label":"Other"},{"id":"missing-owner","label":"Invalid"}]
        ]);
        let mut items = Vec::new();
        leyline_menu::collect_additions(TARGET, &groups, &mut items);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].owner, "One");
        assert_eq!(items[1].owner, "Two");
        assert!(
            items
                .iter()
                .all(|ext| ext.target == TARGET && ext.meta["separatorBefore"] == true)
        );
        assert_eq!(menu_context(TARGET).guild_id, 0);
        assert_eq!(menu_context(TARGET).channel_id, 0);
    }

    #[test]
    fn folder_menu_locates_the_signed_id_through_render_and_click() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let builders = locate_builders(&image);
        let (_, _, size) = locate_rows_x86(&image, builders[0].1.clone().unwrap()).unwrap();
        let leyline = locate_leyline_x86(&image, builders[4].1.clone().unwrap(), size).unwrap();
        let sites = locate(&image, &leyline).expect("native folder menu");
        let mut pins = crate::utils::pins::Pins::open(&image, "folder_context");
        pins.address("menu", sites.menu);
        pins.address("click", sites.click);
        pins.address("submenu", sites.submenu);
        pins.pin("folder_id_offset", crate::utils::pins::Offset(sites.folder));
    }
}
