use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::owner::{self, Sites};
use crate::api::state;
use crate::patches::open_channel;
use crate::utils::hook::replace_direct_call;
use crate::utils::image::Image;

const NAME: &[u8; 4] = b"pins";
static SITES: OnceLock<Sites> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Mount {
    channel: u64,
    token: usize,
    account: u64,
    workspace: u64,
}

impl Mount {
    fn current(self) -> bool {
        self.account == state::account_generation()
            && self.workspace == open_channel::workspace_accessory_id()
            && super::super::super::mount_token(self.channel) == Some(self.token)
    }
}

thread_local! {
    static ACTIVATION: Cell<Option<Mount>> = const { Cell::new(None) };
    static OWNER: Cell<Option<(Mount, u64)>> = const { Cell::new(None) };
    static QUERY: Cell<Option<Query>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Query {
    name: *const u8,
    serial: Option<u64>,
}

fn scoped<T: Copy, R>(cell: &Cell<T>, value: T, run: impl FnOnce() -> R) -> R {
    struct Restore<'a, T: Copy>(&'a Cell<T>, T);
    impl<T: Copy> Drop for Restore<'_, T> {
        fn drop(&mut self) {
            self.0.set(self.1);
        }
    }
    let _restore = Restore(cell, cell.replace(value));
    run()
}

pub(super) fn with_activation(channel: u64, token: usize, account: u64, run: impl FnOnce()) {
    if !READY.load(Ordering::Acquire) {
        return run();
    }
    let mount = Mount {
        channel,
        token,
        account,
        workspace: open_channel::workspace_accessory_id(),
    };
    ACTIVATION.with(|scope| scoped(scope, Some(mount), run));
}

type Compare = extern "C-unwind" fn(*const u8, *const [usize; 2]) -> u8;

extern "C-unwind" fn insert(workspace: *mut c_void, app: *mut c_void, record: *mut u8) {
    let sites = SITES.get().expect("initialized before direct call replacement");
    // SAFETY: the located insertion edge passes a live record that the original consumes.
    let original: extern "C-unwind" fn(*mut c_void, *mut c_void, *mut u8) =
        unsafe { std::mem::transmute(sites.insert.1) };
    let owner = ACTIVATION.get().filter(|mount| mount.current()).and_then(|mount| {
        // SAFETY: the locator ties both offsets to this typed record. Copy the
        // serial before the native move. Comparison borrows the name temporarily.
        unsafe {
            let compare: Compare = std::mem::transmute(sites.compare.1);
            let key = [NAME.as_ptr() as usize, NAME.len()];
            (compare(record.add(sites.name_offset), &key) == 1)
                .then(|| (mount, record.add(sites.serial_offset).cast::<u64>().read_unaligned()))
        }
    });
    original(workspace, app, record);
    if let Some(owner) = owner.filter(|(mount, _)| mount.current()) {
        OWNER.set(Some(owner));
    }
}

extern "C-unwind" fn compare(name: *const u8, key: *const [usize; 2]) -> u8 {
    let sites = SITES.get().expect("initialized before direct call replacement");
    // SAFETY: this edge forwards the name field and borrowed key from the native query.
    let original: Compare = unsafe { std::mem::transmute(sites.compare.1) };
    let result = original(name, key);
    if result == 1
        && let Some(query) = QUERY.get()
        // SAFETY: this edge borrows the native query's pointer/length pair.
        && unsafe { key.read() } == [query.name as usize, NAME.len()]
    {
        // SAFETY: the locator verifies this call uses the name of the current
        // record. The rest of that record remains borrowed during comparison.
        let serial = unsafe {
            name.sub(sites.name_offset)
                .add(sites.serial_offset)
                .cast::<u64>()
                .read_unaligned()
        };
        QUERY.set(Some(Query {
            serial: Some(serial),
            ..query
        }));
    }
    result
}

extern "C-unwind" fn query(
    workspace: *const c_void,
    name: *const u8,
    len: usize,
    app: *const c_void,
    location: *const c_void,
) -> u8 {
    let sites = SITES.get().expect("initialized before direct call replacement");
    // SAFETY: the locator verifies the main toolbar call and its forwarded arguments.
    let original: extern "C-unwind" fn(*const c_void, *const u8, usize, *const c_void, *const c_void) -> u8 =
        unsafe { std::mem::transmute(sites.indicator.1) };
    let owner = OWNER.get().filter(|(mount, _)| mount.current());
    let matches = READY.load(Ordering::Acquire) && owner.is_some() && len == NAME.len()
        // SAFETY: the original expects the live string slice at this edge and the length is four.
        && unsafe { std::slice::from_raw_parts(name, len) == NAME };
    if !matches {
        return original(workspace, name, len, app, location);
    }
    QUERY.with(|scope| {
        scoped(scope, Some(Query { name, serial: None }), || {
            let present = original(workspace, name, len, app, location);
            match (present, scope.get().and_then(|query| query.serial), owner) {
                (1, Some(found), Some((mount, serial))) if found == serial && mount.current() => 0,
                _ => present,
            }
        })
    })
}

pub(super) fn install(image: &Image, header: usize, provider: usize) -> Result<(), String> {
    let sites = owner::locate(image, header, provider)?;
    SITES.set(sites).map_err(|_| "Pins indicator already installed")?;
    let sites = SITES.get().unwrap();
    for ((site, original), detour) in [
        (sites.compare, compare as *const () as usize),
        (sites.insert, insert as *const () as usize),
        (sites.indicator, query as *const () as usize),
    ] {
        replace_direct_call(image, site, original, detour, || Ok(()))?;
    }
    READY.store(true, Ordering::Release);
    Ok(())
}
