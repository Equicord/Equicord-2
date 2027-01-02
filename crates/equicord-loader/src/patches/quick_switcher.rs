//! The Quick Switcher registers a pair of workspace callbacks for toggling
//! and dismissing its overlay. Use the former with the native shortcut source.
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;

use iced_x86::{Instruction, Mnemonic, Register};
use serde_json::Value;

use super::locate::{functions_referencing, read_u32, x86_code, x86_entry};
use super::open_channel;
use crate::components::gpui;
use crate::plugins::natives;
use crate::utils::image::{Callees, Image};

type Toggle = extern "C-unwind" fn(*mut c_void, u8, u8, *mut c_void, *mut c_void);

fn address(ins: &Instruction, reg: Register) -> Option<usize> {
    (ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == reg && ins.is_ip_rel_memory_operand())
        .then(|| ins.ip_rel_memory_address() as usize)
}

// The source enum is used as an index. Check its first entry in the
// native string table before passing the shortcut discriminant.
fn shortcut_source(image: &Image, log: usize) -> bool {
    let Some((start, end)) = image.function_bounds(log) else {
        return false;
    };
    x86_code(image, start, end).iter().any(|ins| {
        if ins.mnemonic() != Mnemonic::Lea || !ins.is_ip_rel_memory_operand() {
            return false;
        }
        let table = ins.ip_rel_memory_address() as usize;
        read_u32(image, table)
            .and_then(|offset| table.checked_add_signed(offset as i32 as isize))
            .and_then(|at| image.read(at, 7))
            == Some(b"KEYBIND")
    })
}

fn locate(image: &Image) -> Result<usize, String> {
    let overlays = functions_referencing(image, b"quick-switcher");
    let opened = functions_referencing(image, b"quickswitcher_opened");
    let mut found = Vec::new();
    for (start, end) in image.functions_in_file(b"discord-desktop-quickswitcher/src/lib.rs") {
        for ins in x86_code(image, start, end) {
            // The hook registration's third argument returns the toggle
            // and close functions in RAX and RDX respectively.
            let Some(pair) = address(&ins, Register::R8) else {
                continue;
            };
            let getter = x86_code(image, pair, pair + 32);
            let [first, second, ret, ..] = getter.as_slice() else {
                continue;
            };
            let (Some(toggle), Some(close)) = (address(first, Register::RAX), address(second, Register::RDX)) else {
                continue;
            };
            if ret.mnemonic() != Mnemonic::Ret || !overlays.contains(&toggle) {
                continue;
            }
            let calls = image.callees(toggle, Callees::CALLS);
            if calls.contains(&close)
                && calls.iter().any(|builder| {
                    overlays.contains(builder)
                        && image
                            .callees(*builder, Callees::CALLS)
                            .iter()
                            .any(|log| opened.contains(log) && shortcut_source(image, *log))
                })
            {
                found.push(toggle);
            }
        }
    }
    let [toggle] = found.as_slice() else {
        return Err(format!("expected one workspace toggle, found {}", found.len()));
    };
    x86_entry(image, *toggle, 5)
}

type NewField = extern "C-unwind" fn(*mut u8, usize, usize) -> *mut u8;
static FIELD: OnceLock<NewField> = OnceLock::new();

thread_local! {
    static QUERY: Cell<Option<String>> = const { Cell::new(None) };
    static SEARCH: Cell<Option<String>> = const { Cell::new(None) };
}

// Only the new picker created by this synchronous toggle can take the query.
// Closing an existing overlay must not seed the next keyboard shortcut.
fn with_query<R>(query: Option<String>, run: impl FnOnce() -> R) -> R {
    struct Restore(Option<String>, Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            QUERY.set(self.0.take());
            SEARCH.set(self.1.take());
        }
    }
    let _restore = Restore(QUERY.replace(query), SEARCH.take());
    run()
}

extern "C-unwind" fn new_field(out: *mut u8, window: usize, cx: usize) -> *mut u8 {
    let original = FIELD.get().expect("installed field constructor");
    let state = original(out, window, cx);
    if state == out
        && let Some(query) = QUERY.take()
    {
        // SAFETY: the constructor just wrote its owned FieldState. Phoenix
        // next sets the localized placeholder and inserts it into the app.
        unsafe { gpui::seed_new_field(state, &query) };
        SEARCH.set(Some(query));
    }
    state
}

fn field_site(image: &Image, toggle: usize, constructor: usize) -> Result<usize, String> {
    const KEY: &[u8] = b"QUICKSWITCHER_PLACEHOLDER";
    x86_entry(image, constructor, 3)?;
    let mut sites = Vec::new();
    for builder in image.callees(toggle, Callees::CALLS) {
        let Some((start, end)) = image.function_bounds(builder) else {
            continue;
        };
        let code = x86_code(image, start, end);
        for (index, call) in code.iter().enumerate() {
            if !call.is_call_near() || call.near_branch_target() as usize != constructor {
                continue;
            }
            // The very next call applies a localized label. Its descriptor
            // begins with the static key and its byte length.
            let placeholder = code[index + 1..]
                .iter()
                .take_while(|i| !i.is_call_near() && !i.is_call_near_indirect())
                .any(|i| {
                    if !i.is_ip_rel_memory_operand() {
                        return false;
                    }
                    let addr = i.ip_rel_memory_address() as usize;
                    image.read_uint(addr + size_of::<usize>(), size_of::<usize>()) == Some(KEY.len())
                        && image
                            .read_uint(addr, size_of::<usize>())
                            .and_then(|key| image.read(key, KEY.len()))
                            == Some(KEY)
                });
            if placeholder && image.callers(builder).len() == 1 {
                sites.push(call.ip() as usize);
            }
        }
    }
    let [site] = sites[..] else {
        return Err(format!("expected one switcher field, found {}", sites.len()));
    };
    Ok(site)
}

// Phoenix creates the field first, then independently starts a search for
// the empty string. Apply the native edit handler to the finished view while
// its constructor's Context is still borrowed, before the first layout.
type NewView = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type Change = extern "C-unwind" fn(usize, *mut [usize; 3], usize);
static MODEL: OnceLock<(NewView, Change)> = OnceLock::new();

extern "C-unwind" fn new_view(
    out: usize,
    store: usize,
    scope: usize,
    options: usize,
    a: usize,
    b: usize,
    c: usize,
    window: usize,
    cx: usize,
) -> usize {
    let (build, change) = MODEL.get().expect("installed switcher view");
    let query = SEARCH.take();
    let view = build(out, store, scope, options, a, b, c, window, cx);
    if view == out
        && view != 0
        && let Some(text) = query
    {
        // SAFETY: the handler takes ownership of a Phoenix String exactly
        // as it does for a field change, including its unchanged-text path.
        if let Some(mut owned) = unsafe { super::gateway::alloc_phoenix_string(&text) } {
            change(view, &mut owned, cx);
        }
    }
    view
}

fn search_model(image: &Image, toggle: usize) -> Result<(usize, usize, usize), String> {
    let tutorial = image.literal_slice_refs(b"desktop.quick_switcher.seen_tutorial");
    let views: std::collections::BTreeSet<_> = tutorial
        .iter()
        .flat_map(|&slot| image.lea_refs(slot))
        .filter_map(|site| image.function_start(site))
        .collect();
    let builders = image.callees(toggle, Callees::CALLS);
    let mut found = Vec::new();
    for &view in &views {
        let sites = image.callers(view);
        let [site] = sites.as_slice() else { continue };
        let Some(factory) = image.function_start(*site) else {
            continue;
        };
        if !builders
            .iter()
            .any(|&builder| image.callees(builder, Callees::CALLS).contains(&factory))
        {
            continue;
        }
        let Some((_, end)) = image.function_bounds(view) else {
            continue;
        };
        // The view passes the empty &str (dangling pointer, zero bytes)
        // to the same store operation that the edit handler uses for text.
        let code = x86_code(image, view, end);
        let Some(search) = code.windows(5).find_map(|w| {
            (w[0].mnemonic() == Mnemonic::Mov
                && w[0].op0_register() == Register::EDX
                && w[0].op1_kind() == iced_x86::OpKind::Immediate32
                && w[0].immediate32() == 1
                && w[2].mnemonic() == Mnemonic::Xor
                && w[2].op0_register() == Register::R8D
                && w[2].op1_register() == Register::R8D
                && w[4].is_call_near())
            .then(|| w[4].near_branch_target() as usize)
        }) else {
            continue;
        };
        // The constructor takes the tutorial key by address. The event
        // dispatcher copies the same slice by value, so it has no LEA.
        for change in super::locate::caller_functions(image, search) {
            if change == view {
                continue;
            }
            let calls = image.callers(change);
            let [edit] = calls.as_slice() else { continue };
            let Some((start, end)) = image.function_bounds(*edit) else {
                continue;
            };
            let events = x86_code(image, start, end);
            if events
                .iter()
                .any(|i| i.is_ip_rel_memory_operand() && tutorial.contains(&(i.ip_rel_memory_address() as usize)))
                && events.windows(3).any(|w| {
                    w[2].ip() as usize == *edit
                        && w[0].mnemonic() == Mnemonic::Mov
                        && w[0].op0_register() == Register::RCX
                        && w[1].mnemonic() == Mnemonic::Mov
                        && w[1].op0_register() == Register::R8
                })
            {
                found.push((*site, view, change));
            }
        }
    }
    let [(site, view, change)] = found.as_slice() else {
        return Err(format!(
            "expected one switcher model and edit handler, found {}",
            found.len()
        ));
    };
    Ok((*site, x86_entry(image, *view, 9)?, x86_entry(image, *change, 3)?))
}

fn install_query(image: &Image, toggle: usize) -> Result<(), String> {
    let constructor = gpui::field_constructor().ok_or("text inputs unavailable")?;
    let at = field_site(image, toggle, constructor)?;
    let (site, view, change) = search_model(image, toggle)?;
    crate::utils::hook::replace_direct_call(image, site, view, new_view as *const () as usize, || {
        // SAFETY: the unique factory returns the initialized view in its
        // first argument. The edit handler consumes (view, String, Context).
        MODEL
            .set(unsafe {
                (
                    std::mem::transmute::<usize, NewView>(view),
                    std::mem::transmute::<usize, Change>(change),
                )
            })
            .map_err(|_| "switcher model already installed")
    })?;
    crate::utils::hook::replace_direct_call(image, at, constructor, new_field as *const () as usize, || {
        // SAFETY: field_site verifies the same constructor used by modal inputs.
        FIELD
            .set(unsafe { std::mem::transmute::<usize, NewField>(constructor) })
            .map_err(|_| "field already installed")
    })
}

fn valid_query(text: &str) -> bool {
    text.len() <= 512 && !text.chars().any(char::is_control)
}

pub(crate) fn install(image: &Image) -> String {
    if open_channel::update_entity().is_none() {
        return "Quick Switcher: workspace unavailable".into();
    }
    let toggle = match locate(image) {
        Ok(toggle) => toggle,
        Err(err) => return format!("Quick Switcher: {err}"),
    };
    static TOGGLE: OnceLock<(Toggle, bool)> = OnceLock::new();
    // SAFETY: locate verifies the registered five-argument workspace action.
    let run: Toggle = unsafe { std::mem::transmute(toggle) };
    let query = install_query(image, toggle);
    if TOGGLE.set((run, query.is_ok())).is_err() {
        return "Quick Switcher: already installed".into();
    }
    natives::register("toggleQuickSwitcher", |args| {
        let &(run, supported) = TOGGLE.get().ok_or("Quick Switcher is unavailable")?;
        let mut initial = match &args[0] {
            Value::Null => None,
            Value::String(text) if text.is_empty() => None,
            Value::String(text) if supported && super::gateway::allocator() != 0 && valid_query(text) => {
                Some(text.clone())
            }
            _ => return Ok(Value::Bool(false)),
        };
        let Some(owner) = args[1].as_str() else {
            return Ok(Value::Bool(false));
        };
        Ok(Value::Bool(super::window_action::queue(
            owner,
            move |workspace, window, cx| {
                // The shortcut action passes the shortcut source and false to the callback.
                with_query(initial.take(), || run(workspace, 0, 0, window, cx));
            },
        )))
    });
    match query {
        Ok(()) => "Quick Switcher: workspace toggle and initial query ready".into(),
        Err(err) => format!("Quick Switcher: workspace toggle ready, initial query unavailable: {err}"),
    }
}

#[test]
fn locates_quick_switcher_workspace_toggle() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let toggle = locate(&image).unwrap();
    let mut pins = crate::utils::pins::Pins::open(&image, "quick_switcher");
    pins.address("toggle", toggle);
    let (site, view, change) = search_model(&image, toggle).unwrap();
    pins.address("model_site", site);
    pins.address("model", view);
    pins.address("change", change);
    let (constructor, _, _) = gpui::input_field_anchors(&image).unwrap();
    pins.address("field", field_site(&image, toggle, constructor).unwrap());
}

#[test]
fn quick_switcher_queries_are_single_use_and_confined_to_the_toggle() {
    assert!(valid_query("图书馆 #team"));
    assert!(!valid_query("a\nb"));
    assert!(!valid_query(&"é".repeat(257)));
    with_query(Some("closed".into()), || {});
    assert_eq!(QUERY.take(), None);
    with_query(Some("first".into()), || {
        with_query(None, || assert_eq!(QUERY.take(), None));
        SEARCH.set(QUERY.take());
        with_query(None, || assert_eq!(SEARCH.take(), None));
        assert_eq!(SEARCH.take().as_deref(), Some("first"));
        assert_eq!(QUERY.take(), None);
    });
    with_query(Some("cancelled".into()), || SEARCH.set(QUERY.take()));
    assert_eq!(SEARCH.take(), None);
    assert_eq!(QUERY.take(), None);
}
