use super::*;
use crate::patches::locate::functions_referencing;
use crate::utils::{arguments, hook, ops};

static CLIENT: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image, collapse: usize) -> Option<(usize, usize)> {
    let menu = unique_caller(image, collapse, "collapse folders").ok()?;
    let (start, end) = image.function_bounds(menu)?;
    let getter = flow::walk(image, start, end, |ins, state| {
        if ins.op == Op::Call(Target::Direct(collapse))
            && let Value::Returned(Some(getter)) = state.argument(0)
        {
            return ControlFlow::Break(getter);
        }
        ControlFlow::Continue(())
    })?;
    arguments::forwards_leaf(image, getter, 1).ok()?;
    let code = ops::code(image, getter, getter + 16);
    if !matches!(code.as_slice(), [load, ret, ..]
        if matches!(load.op, Op::Add { dst: ops::Reg(0), src: ops::Reg(1), .. }) && ret.op == Op::Return)
    {
        return None;
    }
    let sounds = functions_referencing(image, b"discodo failed");
    let [sound] = sounds.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    let click = unique_caller(image, sound, "Home click").ok()?;
    let calls = image.branches_of(click, Callees::CALLS);
    let mut sites = calls
        .windows(2)
        .filter(|pair| pair[0].1 == getter && pair[1].1 == sound);
    let site = sites.next()?[0].0;
    sites.next().is_none().then_some((site, getter))
}

extern "C-unwind" fn home_client(context: usize) -> *mut c_void {
    selection::home();
    // SAFETY: both rail handlers use the same single-argument client getter.
    let get: extern "C-unwind" fn(usize) -> *mut c_void =
        unsafe { std::mem::transmute(CLIENT.load(Ordering::Acquire)) };
    let client = get(context);
    if !client.is_null()
        && settings_model::get_or("plugins.BetterFolders.enabled", false)
        && settings_model::get_or("plugins.BetterFolders.closeAllHomeButton", false)
    {
        collapse_all(client);
        actions::refresh();
    }
    client
}

pub(super) fn install(image: &Image, collapse: usize) -> Result<(), String> {
    let (site, getter) = locate(image, collapse).ok_or("Home click not found")?;
    CLIENT.store(getter, Ordering::Release);
    hook::replace_direct_call(image, site, getter, home_client as *const () as usize, || Ok(()))
}

#[test]
fn locates_the_home_click_client() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let folders = locate_better_folders(&image).unwrap();
    let (site, getter) = locate(&image, folders.collapse_all_guild_folders).expect("Home click");
    let mut pins = crate::utils::pins::Pins::open(&image, "better_folders_home");
    pins.address("home_client_call", site);
    pins.address("client", getter);
}

#[test]
fn home_click_preserves_the_client_and_respects_both_settings() {
    static CALLED: AtomicUsize = AtomicUsize::new(0);
    extern "C-unwind" fn client(context: usize) -> *mut c_void {
        context as *mut c_void
    }
    extern "C" fn collapse(client: *mut c_void) {
        CALLED.store(client as usize, Ordering::Relaxed);
    }

    let _lock = settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let enabled = "plugins.BetterFolders.enabled";
    let home = "plugins.BetterFolders.closeAllHomeButton";
    CLIENT.store(client as *const () as usize, Ordering::Release);
    COLLAPSE_ALL_FOLDERS_FN.store(collapse as *const () as usize, Ordering::Release);
    for (active, close, expected) in [(false, true, 0), (true, false, 0), (true, true, 42)] {
        settings_model::set(enabled, active);
        settings_model::set(home, close);
        assert_eq!(home_client(42) as usize, 42);
        assert_eq!(CALLED.swap(0, Ordering::Relaxed), expected);
    }
    CLIENT.store(0, Ordering::Release);
    COLLAPSE_ALL_FOLDERS_FN.store(0, Ordering::Release);
    settings_model::remove(enabled);
    settings_model::remove(home);
    selection::clear();
}
