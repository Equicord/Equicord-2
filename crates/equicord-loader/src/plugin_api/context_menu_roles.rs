//! Server settings use an independent RolesPage. Its selected guild need
//! not match the channel visible underneath the settings window.

use super::*;
use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use std::cell::Cell;
use std::mem::offset_of;
use std::sync::OnceLock;

#[repr(C)]
struct Bundle {
    rows: usize,
    rows_table: usize,
    click: usize,
    click_table: usize,
    dismiss: usize,
    dismiss_table: usize,
    position: usize,
    role: *const u64,
}

const COUNTS: usize = size_of::<[usize; 2]>();

struct Route {
    adapter: usize,
    guild: usize,
    open: usize,
    rows_table: usize,
    click_table: usize,
    click: usize,
}

fn callback(image: &Image, table: usize) -> Option<usize> {
    let click = image.slot(table + 32, Slots::InCode)?;
    (image.slot(table + 40, Slots::InCode)? == click && image.read_uint(table + 16, 8)? == 8).then_some(click)
}

// Only the role opener takes the row producer, clicked and dismissed
// closures followed by borrows of the popup position and lookup key.
fn opener(image: &Image, start: usize, end: usize, leyline: &Leyline) -> Option<(usize, usize, usize)> {
    flow::walk(image, start, end, |op, state| {
        let Op::Call(Target::Direct(open)) = op.op else {
            return ControlFlow::Continue(());
        };
        let Value::Stack(bundle) = state.argument(2) else {
            return ControlFlow::Continue(());
        };
        let at = |field: usize| state.pointee(Value::Stack(bundle + field as i64));
        if let Value::Address(rows) = at(offset_of!(Bundle, rows_table))
            && let Value::Address(click) = at(offset_of!(Bundle, click_table))
            && let Value::Address(dismiss) = at(offset_of!(Bundle, dismiss_table))
            && matches!(at(offset_of!(Bundle, rows)), Value::Returned(Some(_)))
            && matches!(at(offset_of!(Bundle, click)), Value::Returned(Some(_)))
            && matches!(at(offset_of!(Bundle, position)), Value::Stack(_))
            && matches!(at(offset_of!(Bundle, role)), Value::Stack(_))
            && image.read_uint(rows + 8, 8) == Some(size_of::<RawVecMenuEntry>())
            && let Some(producer) = callback(image, rows)
            && callback(image, dismiss).is_some()
            && callback(image, click).is_some()
            && image.only_caller(open) == Some(op.at)
            && let Some((from, to)) = image.function_bounds(unwrap_tail(image, producer))
            && image.read(from, to - from).is_some_and(|bytes| {
                Decoder::with_ip(64, bytes, from as u64, DecoderOptions::NONE)
                    .into_iter()
                    .any(|i| {
                        i.mnemonic() == Mnemonic::Imul && i.op_count() == 3 && i.immediate(2) as usize == leyline.size
                    })
            })
        {
            return ControlFlow::Break((open, rows, click));
        }
        ControlFlow::Continue(())
    })
}

fn guild_key(image: &Image, page: usize, open: usize) -> Option<usize> {
    let site = image.only_caller(open)?;
    let body: Vec<_> = Decoder::with_ip(64, image.read(page, site - page)?, page as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    // The role lookup uses its third argument as a map key. Before the
    // call the page spills this very key to the slot borrowed by Bundle.
    let slot = body.iter().rev().take(12).position(|op| {
        op.mnemonic() == Mnemonic::Mov
            && op.memory_base() == Register::R8
            && op.memory_displacement64() == offset_of!(Bundle, role) as u64
    })?;
    let address = body.get(body.len().checked_sub(slot + 2)?)?;
    if address.mnemonic() != Mnemonic::Lea || address.memory_base() != Register::RBP {
        return None;
    }
    let key = address.memory_displacement64();
    let save = body.iter().find(|op| {
        op.mnemonic() == Mnemonic::Mov
            && op.memory_base() == Register::RBP
            && op.memory_displacement64() == key
            && op.op1_register() == Register::R8
    })?;
    let calls = image.branches(save.ip() as usize, site, Callees::CALLS);
    let [(_, lookup), _, (_, permission), ..] = calls.as_slice() else {
        return None;
    };
    let (start, end) = image.function_bounds(*permission)?;
    // The permission check passes the guild ID from RolesPage followed
    // by the selected role. Require that exact field in the guild lookup.
    let offset = flow::walk(image, start, end, |op, state| {
        if matches!(op.op, Op::Call(_))
            && state.argument(2) == Value::Argument(1)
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
    let guild = *image.callees(*lookup, Callees::CALLS).first()?;
    let (start, end) = image.function_bounds(guild)?;
    let key = Value::Offset {
        from: Holder::Argument(1),
        offset,
    };
    let mut hashed = false;
    flow::walk(image, start, end, |op, state| {
        if let Op::Call(Target::Direct(compare)) = op.op {
            if hashed && state.argument(0) == key && image.callees(*lookup, Callees::CALLS).contains(&compare) {
                return ControlFlow::Break(());
            }
            hashed |= state.argument(1) == key;
        }
        ControlFlow::Continue(())
    })?;
    usize::try_from(offset).ok().filter(|field| field.is_multiple_of(8))
}

// The RolesPage dispatcher also handles menu dismissal and selection. Only
// its outer event adapter forwards the original page and context directly,
// with an owned copy of the event between them. Keep the hook on that small
// adapter so no indexed local in the dispatcher obscures the ABI check.
fn event_adapter(image: &Image, page: usize) -> Option<usize> {
    let mut matching = image.callers(page).into_iter().filter_map(|site| {
        let (start, end) = image.function_bounds(site)?;
        if image.callees(start, Callees::CALLS) != [page] {
            return None;
        }
        flow::walk(image, start, end, |op, state| {
            if op.at == site
                && op.op == Op::Call(Target::Direct(page))
                && state.argument(0) == Value::Argument(0)
                && matches!(state.argument(1), Value::Stack(_))
                && state.argument(2) == Value::Argument(3)
            {
                return ControlFlow::Break(start);
            }
            ControlFlow::Continue(())
        })
    });
    matching.next().filter(|_| matching.next().is_none())
}

fn locate(image: &Image, leyline: &Leyline, header: &Header) -> Result<Route, String> {
    let marker = gpui::anchor(image, b"copy-role-id")?;
    let (page, end) = image.function_bounds(marker).ok_or("role menu bounds")?;
    let rows = image.branches(marker, end, Callees::CALLS);
    if !functions_referencing(image, b"duplicate-role").contains(&page)
        || !functions_referencing(image, b"view-as-role").contains(&page)
        || rows.first().map(|&(_, callee)| callee) != Some(header.row_new)
        || grow_one_x86(image, rows.into_iter()) != Some((leyline.grow, leyline.size))
    {
        return Err("role menu row layout".into());
    }
    let (open, rows_table, click_table) = opener(image, page, end, leyline).ok_or("role menu bundle")?;
    let guild = guild_key(image, page, open).ok_or("role menu guild or selected key")?;
    let click = callback(image, click_table).ok_or("role click callback")?;
    if !functions_referencing(image, b"discord_desktop_guild_settings_view::roles::RolesPage").contains(&click) {
        return Err("role click owner".into());
    }
    let adapter = event_adapter(image, page).ok_or("role event adapter")?;
    for (name, entry, arguments) in [
        ("role event adapter", adapter, 4),
        ("role menu opener", open, 3),
        ("role click", click, 3),
    ] {
        arguments::forwards(image, entry, arguments).map_err(|e| e.describe(name))?;
    }
    Ok(Route {
        adapter,
        guild,
        open,
        rows_table,
        click_table,
        click,
    })
}

#[derive(Clone, Copy)]
struct Selection {
    guild: u64,
    role: u64,
    account: u64,
    callback: usize,
}

impl Selection {
    fn details(self) -> MenuDetails {
        MenuDetails {
            subject: Some(("roleId", self.role)),
            ..Default::default()
        }
    }

    fn visible(self) -> bool {
        if self.account != crate::api::state::account_generation()
            || !extensions::is_snowflake(self.role)
            || !extensions::is_snowflake(self.guild)
        {
            return false;
        }
        let id = self.guild.to_string();
        let guild = crate::api::state::query("guild", &id, "");
        owns_role(&guild, &id, self.role)
    }

    fn current(self, callback: usize, ctx: extensions::LiveUiContext, details: &MenuDetails) -> bool {
        self.callback == callback && self.guild == ctx.guild_id && &self.details() == details
    }
}

fn owns_role(guild: &serde_json::Value, guild_id: &str, role_id: u64) -> bool {
    let id = role_id.to_string();
    guild["id"].as_str() == Some(guild_id)
        && guild["roles"]
            .as_array()
            .is_some_and(|roles| roles.iter().any(|role| role["id"] == id))
}

static ROUTE: OnceLock<Route> = OnceLock::new();
static DISPATCH: AtomicUsize = AtomicUsize::new(0);
static OPEN: AtomicUsize = AtomicUsize::new(0);
static CLICK: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static GUILD:Cell<u64>=const{Cell::new(0)};
    static SELECTION:Cell<Option<Selection>>=const{Cell::new(None)};
}

struct Restore(u64);
impl Drop for Restore {
    fn drop(&mut self) {
        GUILD.set(self.0)
    }
}

extern "C-unwind" fn dispatch(page: *const u8, event: usize, window: usize, cx: usize) {
    let guild = ROUTE.get().filter(|_| !page.is_null()).map_or(0, |route| {
        // SAFETY: the page supplies the same guild key to both the guild
        // store and the permission check throughout this synchronous call.
        unsafe { page.add(route.guild).cast::<u64>().read_unaligned() }
    });
    let _restore = Restore(GUILD.replace(guild));
    // SAFETY: forward all four original arguments to the verified adapter.
    let original: extern "C-unwind" fn(*const u8, usize, usize, usize) =
        unsafe { std::mem::transmute(DISPATCH.load(Ordering::Acquire)) };
    original(page, event, window, cx)
}

extern "C-unwind" fn open(out: usize, app: usize, bundle: *const Bundle) -> usize {
    SELECTION.set(None);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let (Some(route), Some(leyline)) = (ROUTE.get(), LEYLINE.get()) else {
            return;
        };
        // SAFETY: the sole caller owns these three closures, position and
        // borrowed role key until the opener moves them into the popup.
        let Some(bundle) = (unsafe { bundle.as_ref() }) else {
            return;
        };
        if bundle.rows_table != route.rows_table
            || bundle.click_table != route.click_table
            || ![bundle.rows, bundle.click, bundle.role as usize]
                .iter()
                .all(|&p| crate::utils::sys::is_plausible_ptr(p) && p.is_multiple_of(align_of::<usize>()))
        {
            return;
        }
        let selected = Selection {
            guild: GUILD.get(),
            // SAFETY: the key spilled for the role lookup is the final borrow.
            role: unsafe { bundle.role.read() },
            account: crate::api::state::account_generation(),
            callback: bundle.click + COUNTS,
        };
        if !selected.visible() {
            return;
        }
        let rows = bundle.rows + COUNTS;
        // SAFETY: the first closure is an Rc of the Leyline Vec. No
        // mutation after publication or when already shared is allowed.
        if unsafe { (bundle.rows as *const usize).read() } != 1 {
            return;
        }
        let list = unsafe { &*(rows as *const RawVecMenuEntry) };
        if list.ptr.is_null() || list.len == 0 || list.len > list.cap || list.len > 128 {
            return;
        }
        // SAFETY: append uses the verified stride and grow helper and does
        // not retain the Vec. Only numeric callback identity escapes.
        unsafe {
            leyline_menu::append(
                leyline,
                rows,
                leyline_menu::Menu::Role(selected.guild),
                selected.details(),
            )
        }
        SELECTION.set(Some(selected));
    }));
    // SAFETY: the opener still owns the original menu and all captures.
    let original: extern "C-unwind" fn(usize, usize, *const Bundle) -> usize =
        unsafe { std::mem::transmute(OPEN.load(Ordering::Acquire)) };
    original(out, app, bundle)
}

extern "C-unwind" fn click(closure: usize, row: *const u8, cx: usize) {
    let handled = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the callback borrows the action's SharedString key.
        let Some(id) = (unsafe { read_shared_string(row) }) else {
            return false;
        };
        if !id.starts_with(LEYLINE_ID_PREFIX) {
            return false;
        }
        let (ctx, details) = snapshotted_menu_context();
        if let Some(selected) = SELECTION.get()
            && selected.current(closure, ctx, &details)
            && selected.visible()
        {
            SELECTION.set(None);
            click_leyline(&id, || {});
        }
        true
    }));
    if matches!(handled, Ok(true)) {
        return;
    }
    // SAFETY: native actions keep their original callback and owner.
    let original: extern "C-unwind" fn(usize, *const u8, usize) =
        unsafe { std::mem::transmute(CLICK.load(Ordering::Acquire)) };
    original(closure, row, cx)
}

pub(super) fn install(image: &Image) -> Result<usize, String> {
    let leyline = LEYLINE.get().ok_or("role Leyline rows unavailable")?;
    let header = HEADER.get().ok_or("role row constructor unavailable")?;
    let found = locate(image, leyline, header)?;
    let Route {
        adapter,
        open: menu,
        click: action,
        ..
    } = found;
    ROUTE.set(found).map_err(|_| "role menu already installed")?;
    // SAFETY: locate verified all three signatures. The dispatcher and
    // click action must be ready before the opener appends plugin rows.
    unsafe {
        Hook::install_all(&[
            (adapter, dispatch as *const () as usize, &DISPATCH),
            (action, click as *const () as usize, &CLICK),
            (menu, open as *const () as usize, &OPEN),
        ])
    }
    .map_err(|(_, err)| err)?;
    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_settings_menu_requires_the_selected_guild_role_and_callback() {
        let guild = 111111111111111111u64;
        let role = 222222222222222222u64;
        let info = json!({"id":guild.to_string(),"roles":[{"id":role.to_string()}]});
        let key = guild.to_string();
        assert!(owns_role(&info, &key, role));
        assert!(!owns_role(&info, &(guild + 1).to_string(), role));
        assert!(!owns_role(&info, &key, role + 1));
        assert!(!owns_role(&serde_json::Value::Null, &key, role));
        assert!(!owns_role(
            &json!({"id":guild,"roles":[{"id":role.to_string()}]}),
            &key,
            role
        ));
        let account = crate::api::state::account_generation();
        let selected = Selection {
            guild,
            role,
            callback: 35,
            account,
        };
        let ctx = extensions::LiveUiContext {
            guild_id: guild,
            ..Default::default()
        };
        assert!(selected.current(35, ctx, &selected.details()));
        assert!(!selected.current(36, ctx, &selected.details()));
        assert!(!selected.current(35, Default::default(), &selected.details()));
        assert!(
            !selected.current(
                35,
                ctx,
                &Selection {
                    role: role + 1,
                    ..selected
                }
                .details()
            )
        );
        assert!(
            !Selection {
                account: account.wrapping_sub(1),
                ..selected
            }
            .visible()
        );
        GUILD.set(guild);
        {
            let _restore = Restore(GUILD.replace(guild + 1));
            assert_eq!(GUILD.get(), guild + 1);
        }
        assert_eq!(GUILD.replace(0), guild);
    }

    #[test]
    fn role_settings_menu_locates_the_active_page_and_selection() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let builders = locate_builders(&image);
        let (_, _, size) = locate_rows_x86(&image, builders[0].1.clone().unwrap()).unwrap();
        let leyline = locate_leyline_x86(&image, builders[4].1.clone().unwrap(), size).unwrap();
        let header = locate_header(&image).unwrap();
        let route = locate(&image, &leyline, &header).unwrap();
        let mut pins = crate::utils::pins::Pins::open(&image, "role_settings_menu");
        pins.address("adapter", route.adapter);
        pins.pin("guild_offset", crate::utils::pins::Offset(route.guild));
        pins.address("open", route.open);
        pins.address("rows_table", route.rows_table);
        pins.address("click_table", route.click_table);
        pins.address("click", route.click);
    }
}
