use std::cell::Cell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::audio::{self, AUDIO};
use super::audio_toggle::Toggle;
use super::transport::Transport;
use super::{
    Action, Call, Inline, PLAYER, Playback, Player, Session, Surface, TYPE, Target, Timeline, cache, entity,
    open_channel, ready, state,
};
use crate::components::gpui::Gpui;
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::Image;

type Handle = [u64; 4];
type Create = extern "C-unwind" fn(*mut Handle, *mut c_void, *const Handle, *mut u8) -> *mut Handle;
type Render = extern "C-unwind" fn(*mut c_void, *mut u8, *mut c_void, *const [u64; 5]) -> *mut c_void;
type Backend = extern "C-unwind" fn(*mut Handle, *mut u8, *mut c_void) -> *mut Handle;
type Playing = extern "C-unwind" fn(*mut u8, *mut c_void) -> u8;
type Read = extern "C-unwind" fn(*mut u8, *mut u8, *mut c_void) -> *mut u8;

static INLINE: OnceLock<Inline> = OnceLock::new();
static INLINE_CREATE: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static RENDER: AtomicUsize = AtomicUsize::new(0);
static DROP: AtomicUsize = AtomicUsize::new(0);
static BACKEND: AtomicUsize = AtomicUsize::new(0);
static PLAYING: AtomicUsize = AtomicUsize::new(0);
static READ: AtomicUsize = AtomicUsize::new(0);
static AUDIO_DROP: AtomicUsize = AtomicUsize::new(0);
pub(super) static TRANSPORT: OnceLock<Transport> = OnceLock::new();
pub(super) static TOGGLE: OnceLock<Toggle> = OnceLock::new();

#[derive(Default, Clone, Copy)]
struct Frame {
    timeline: Option<Timeline>,
    audio_position: Option<f64>,
    playing: Option<bool>,
    backend: Option<u64>,
}

thread_local! {
    static FRAME: Cell<Option<Frame>> = const { Cell::new(None) };
}

fn record(write: impl FnOnce(&mut Frame)) {
    if let Some(mut frame) = FRAME.get() {
        write(&mut frame);
        FRAME.set(Some(frame));
    }
}

extern "C-unwind" fn create(out: *mut Handle, map: *mut c_void, handle: *const Handle, view: *mut u8) -> *mut Handle {
    // SAFETY: this call in the media-viewer constructor returns the handle of
    // the VideoView it inserts into the supplied entity map.
    let original: Create = unsafe { std::mem::transmute(CREATE.load(Ordering::Acquire)) };
    insert(original, out, map, handle, view, Surface::Viewer)
}

extern "C-unwind" fn create_audio(
    out: *mut Handle,
    map: *mut c_void,
    handle: *const Handle,
    view: *mut u8,
) -> *mut Handle {
    // SAFETY: both typed insertion calls have the verified GPUI entity ABI.
    let original: Create = unsafe { std::mem::transmute(audio().create[0].method) };
    insert(original, out, map, handle, view, Surface::Audio)
}

fn insert(
    original: Create,
    out: *mut Handle,
    map: *mut c_void,
    handle: *const Handle,
    view: *mut u8,
    surface: Surface,
) -> *mut Handle {
    let account = state::account_generation();
    let result = original(out, map, handle, view);
    if !out.is_null() && result == out {
        // SAFETY: the caller's initialized handle is valid until return.
        let entity = unsafe { (*out)[0] };
        // SAFETY: the native insertion has returned and released the map.
        if let Some(address) = unsafe { entity::address_in(map, entity) } {
            register(entity, account, address, surface);
        }
    }
    result
}

fn register(entity: u64, account: u64, address: usize, surface: Surface) {
    let _ = std::panic::catch_unwind(|| {
        let mut cache = cache();
        if account == state::account_generation() {
            cache.register(entity, account, address, surface);
        }
    });
}

#[repr(C)]
struct AnyView {
    handle: Handle,
    renderer: usize,
    name: usize,
    len: usize,
}

impl Inline {
    fn video_entity(&self, view: &AnyView) -> Option<u64> {
        (view.renderer == self.renderer && view.name == self.name && view.len == TYPE.len()).then_some(view.handle[0])
    }
}

#[cfg(test)]
pub(super) fn check_identity(factory: &Inline) {
    let mut view = AnyView {
        handle: [42, 0, 0, 0],
        name: factory.name,
        renderer: factory.renderer,
        len: TYPE.len(),
    };
    assert_eq!(factory.video_entity(&view), Some(42));
    view.name += 1;
    assert_eq!(factory.video_entity(&view), None);
    view.name = factory.name;
    view.renderer += 1;
    assert_eq!(factory.video_entity(&view), None);
    view.renderer = factory.renderer;
    view.len -= 1;
    assert_eq!(factory.video_entity(&view), None);
}

extern "C-unwind" fn create_inline(out: *mut AnyView, props: *mut c_void, app: *mut c_void) -> *mut AnyView {
    type Factory = extern "C-unwind" fn(*mut AnyView, *mut c_void, *mut c_void) -> *mut AnyView;
    // SAFETY: only the verified chat/video.rs call is intercepted. Forward
    // its owned properties unchanged to the original native factory.
    let original: Factory = unsafe { std::mem::transmute(INLINE_CREATE.load(Ordering::Acquire)) };
    let account = state::account_generation();
    let result = original(out, props, app);
    if !out.is_null()
        && out == result
        && let Some(factory) = INLINE.get()
    {
        // SAFETY: the caller owns an initialized AnyView. Its static renderer
        // and name must both identify VideoView before using its entity ID.
        if let Some(id) = factory.video_entity(unsafe { &*out }) {
            // SAFETY: after the factory returns, the App can be read again.
            unsafe {
                entity::inspect(app, id, |view| {
                    register(id, account, view.addr(), Surface::Inline);
                    true
                });
            }
        }
    }
    result
}

extern "C-unwind" fn retire(view: *mut c_void) {
    release_view(view, &DROP);
}

extern "C-unwind" fn retire_audio(view: *mut c_void) {
    release_view(view, &AUDIO_DROP);
}

fn release_view(view: *mut c_void, slot: &AtomicUsize) {
    let _ = std::panic::catch_unwind(|| {
        let mut views = cache();
        views.retire(view.addr());
        super::WAITING.store(views.waiting(), Ordering::Release);
    });
    // SAFETY: each entry supplies its own verified Any vtable destructor.
    let original: extern "C-unwind" fn(*mut c_void) = unsafe { std::mem::transmute(slot.load(Ordering::Acquire)) };
    original(view);
}

extern "C-unwind" fn render(out: *mut c_void, view: *mut u8, window: *mut c_void, cx: *const [u64; 5]) -> *mut c_void {
    // SAFETY: the verified typed GPUI render wrapper borrows this VideoView
    // with its Window and Context until we return.
    let original: Render = unsafe { std::mem::transmute(RENDER.load(Ordering::Acquire)) };
    draw(original, out, view, window, cx)
}

extern "C-unwind" fn render_audio(
    out: *mut c_void,
    view: *mut u8,
    window: *mut c_void,
    cx: *const [u64; 5],
) -> *mut c_void {
    // SAFETY: both typed AudioView wrappers target this renderer.
    let original: Render = unsafe { std::mem::transmute(audio().render[0].method) };
    draw(original, out, view, window, cx)
}

fn draw(original: Render, out: *mut c_void, view: *mut u8, window: *mut c_void, cx: *const [u64; 5]) -> *mut c_void {
    let account = state::account_generation();
    let outer = FRAME.replace(Some(Frame::default()));
    let result = original(out, view, window, cx);
    let frame = FRAME.replace(outer);
    if cx.is_null() || view.is_null() {
        return result;
    }
    // SAFETY: the live Context contains the app and weak handle.
    let [_, handle @ ..] = unsafe { cx.read() };
    let _ = std::panic::catch_unwind(|| {
        let playback = frame.and_then(|frame| {
            if window.is_null() || window.addr() != Gpui::main_window() {
                return None;
            }
            let target = Target {
                account,
                window: window.addr(),
                entity: handle[0],
                backend: frame.backend?,
            };
            Some(Playback {
                target,
                handle,
                address: view.addr(),
                playing: frame.playing?,
                timeline: frame.timeline?,
            })
        });
        let first = cache().draw_in(handle[0], account, view.addr(), window.addr(), playback);
        if let Some(session) = first {
            ready(session);
        }
    });
    result
}

extern "C-unwind" fn read(out: *mut u8, model: *mut u8, app: *mut c_void) -> *mut u8 {
    // SAFETY: these are the existing snapshot reads in the two control layouts.
    let original: Read = unsafe { std::mem::transmute(READ.load(Ordering::Acquire)) };
    let result = original(out, model, app);
    if let Some(player) = PLAYER.get()
        && !out.is_null()
        && result == out
    {
        record(|frame| {
            // SAFETY: only read the initialized fields passed directly to the
            // native clock and rate menu. An absent duration has no payload.
            frame.timeline = unsafe {
                let duration = match out.cast::<u64>().read_unaligned() {
                    0 => None,
                    1 => Some(out.add(player.duration).cast::<f64>().read_unaligned()),
                    _ => return,
                };
                let position = out.add(player.position).cast::<f64>().read_unaligned();
                let rate = out.add(player.rate).cast::<f64>().read_unaligned();
                Timeline::checked(position, duration, rate)
            };
        });
    }
    result
}

extern "C-unwind" fn playing(model: *mut u8, app: *mut c_void) -> u8 {
    // SAFETY: called at VideoView's check of its model's playing state.
    let original: Playing = unsafe { std::mem::transmute(PLAYING.load(Ordering::Acquire)) };
    observe_playing(original(model, app))
}

fn observe_playing(result: u8) -> u8 {
    record(|frame| frame.playing = (result <= 1).then_some(result != 0));
    result
}

fn audio() -> &'static audio::Audio {
    AUDIO.get().expect("published before audio hooks")
}

extern "C-unwind" fn audio_playing(model: *mut u8, app: *mut c_void) -> u8 {
    // SAFETY: same controller getter as the VideoView playing adapter.
    let original: Playing = unsafe { std::mem::transmute(audio().playing.method) };
    observe_playing(original(model, app))
}

type Clock = extern "C-unwind" fn(*const u8) -> *const u8;

extern "C-unwind" fn audio_position(model: *mut u8, app: *mut c_void) -> f64 {
    let transport = TRANSPORT.get().expect("published before audio position hook");
    // SAFETY: the call reads elapsed seconds on AudioView's borrowed controller.
    let original: extern "C-unwind" fn(*mut u8, *mut c_void) -> f64 =
        unsafe { std::mem::transmute(transport.position.method) };
    let seconds = original(model, app);
    record(|frame| frame.audio_position = Some(seconds));
    seconds
}

// SAFETY: the caller holds a borrowed VideoPlayer state from the matched
// snapshot getter. Its f64 is the source of the menu's non-optional rate.
unsafe fn snapshot_rate(state: *const u8, offset: usize) -> Option<Timeline> {
    if state.is_null() {
        return None;
    }
    // SAFETY: the typed read and the native video clock agree on this field.
    let rate = unsafe { state.add(offset).cast::<f64>().read_unaligned() };
    Timeline::rate_only(rate)
}

// The clock's duration is optional. Never read the payload when the
// discriminant is absent. Older builds may only expose the rate.
unsafe fn audio_timeline(
    state: *const u8,
    rate: usize,
    duration: Option<usize>,
    position: Option<f64>,
) -> Option<Timeline> {
    // SAFETY: the caller supplies the typed backend clock or null.
    let fallback = unsafe { snapshot_rate(state, rate)? };
    let (Some(offset), Some(position)) = (duration, position) else {
        return Some(fallback);
    };
    // SAFETY: the locator followed the adjacent tag and f64 from this
    // borrowed state to the verified native snapshot fields.
    let seconds = unsafe {
        match state.add(offset.checked_sub(8)?).cast::<u64>().read_unaligned() {
            0 => None,
            1 => Some(state.add(offset).cast::<f64>().read_unaligned()),
            _ => return Some(fallback),
        }
    };
    Timeline::checked(position, seconds, fallback.rate).or(Some(fallback))
}

extern "C-unwind" fn audio_clock(backend: *const u8) -> *const u8 {
    // SAFETY: the native renderer checked the exact VideoPlayer TypeId.
    // Its borrowed snapshot remains live until the renderer reads it.
    let original: Clock = unsafe { std::mem::transmute(audio().clock.method) };
    let state = original(backend);
    record(|frame| {
        // SAFETY: this detour is inside the native read of this backend.
        frame.timeline = unsafe {
            audio_timeline(
                state,
                audio().rate,
                TRANSPORT.get().map(|t| t.duration),
                frame.audio_position,
            )
        };
    });
    state
}

extern "C-unwind" fn audio_backend(out: *mut Handle, model: *mut u8, app: *mut c_void) -> *mut Handle {
    // SAFETY: same controller getter as the VideoView backend adapter.
    let original: Backend = unsafe { std::mem::transmute(audio().backend.method) };
    observe_backend(out, original(out, model, app))
}

extern "C-unwind" fn backend(out: *mut Handle, model: *mut u8, app: *mut c_void) -> *mut Handle {
    // SAFETY: the native call returns an optional VideoPlayer entity in out.
    let original: Backend = unsafe { std::mem::transmute(BACKEND.load(Ordering::Acquire)) };
    observe_backend(out, original(out, model, app))
}

fn observe_backend(out: *mut Handle, result: *mut Handle) -> *mut Handle {
    // SAFETY: the first word of the slot is always initialized, the full
    // generation-stamped entity ID only in the present arm.
    if !out.is_null() && out == result && unsafe { out.cast::<u32>().read() } != 0 {
        // SAFETY: the caller still owns this present handle.
        let entity = unsafe { (*out)[0] };
        record(|frame| frame.backend = Some(entity));
    }
    result
}

unsafe fn same_backend(method: usize, release: usize, model: *mut u8, app: *mut c_void, expected: u64) -> bool {
    // SAFETY: the caller has leased the verified media view. Reacquire its
    // current VideoPlayer exactly as its renderer does, then drop that one
    // temporary strong handle before invoking any native command.
    unsafe {
        let acquire: Backend = std::mem::transmute(method);
        let release: extern "C-unwind" fn(*mut Handle) = std::mem::transmute(release);
        let mut out = [0; 4];
        acquire(&mut out, model, app);
        if out[0] as u32 == 0 {
            return false;
        }
        let matches = out[0] == expected;
        release(&mut out);
        matches
    }
}

/// # Safety
/// App is the current GUI borrow. A Window is supplied only by its own
/// post-frame callback and is never reconstructed from a cached address.
pub(super) unsafe fn apply(app: *mut c_void, session: Session, action: Action, window: Option<*mut c_void>) {
    let Some(player) = PLAYER.get() else { return };
    let playback = session.playback;
    let target = playback.target;
    // SAFETY: this runs at the top of the GPUI task queue or after draw. Reject any
    // missing, replaced or already leased entity before requesting an update.
    if !unsafe {
        entity::inspect(app, target.entity, |p| p.addr() == playback.address) && entity::available(app, target.backend)
    } {
        return;
    }
    let (name, model, backend, set_rate) = if session.surface == Surface::Audio {
        let Some(audio) = AUDIO.get() else {
            return;
        };
        (audio::TYPE, audio.model, audio.backend.method, audio.set_rate)
    } else {
        (TYPE, player.model, player.backend.method, player.set_rate)
    };
    let mut changed = false;
    open_channel::update(app, playback.handle, name, |view, cx| {
        if view.addr() != playback.address || state::account_generation() != target.account {
            return;
        }
        // SAFETY: the lease, entity type, model offset and command signatures
        // all come from the typed render and native action wrappers.
        unsafe {
            let view = view.cast::<u8>();
            let model = view.add(model);
            if (session.surface != Surface::Audio && *view.add(player.ready) != 1)
                || !same_backend(backend, player.release, model, app, target.backend)
            {
                return;
            }
            match action {
                Action::Playing(want) if session.surface == Surface::Audio => {
                    let Some(window) = window.filter(|w| w.addr() == target.window && !w.is_null()) else {
                        return;
                    };
                    let Some(toggle) = TOGGLE.get() else { return };
                    let indicator: Playing = std::mem::transmute(toggle.indicator);
                    // Native pending play counts as active even before the
                    // backend starts. Never invert a state already requested.
                    if indicator(view, app) != u8::from(!want) {
                        return;
                    }
                    let toggle: extern "C-unwind" fn(*mut u8, *mut c_void, *mut c_void) =
                        std::mem::transmute(toggle.method);
                    toggle(view, window, app);
                }
                Action::Playing(want) => {
                    let check: Playing = std::mem::transmute(player.playing.method);
                    if check(model, app) != u8::from(!want) {
                        return;
                    }
                    let toggle: extern "C-unwind" fn(*mut u8, *mut c_void) = std::mem::transmute(player.toggle);
                    toggle(view, cx);
                }
                Action::Seek(seconds) => {
                    let method = if session.surface == Surface::Audio {
                        let Some(transport) = TRANSPORT.get() else { return };
                        let audio = audio();
                        if !entity::inspect(app, target.backend, |backend| {
                            let read: Clock = std::mem::transmute(audio.clock.method);
                            audio_timeline(
                                read(backend),
                                audio.rate,
                                Some(transport.duration),
                                playback.timeline.position,
                            )
                            .is_some_and(|now| action.allowed(now))
                        }) {
                            return;
                        }
                        transport.seek
                    } else {
                        player.seek
                    };
                    let seek: extern "C-unwind" fn(*mut u8, f64, *mut c_void) = std::mem::transmute(method);
                    seek(model, seconds, app);
                }
                Action::Rate(rate) => {
                    // A native speed change may not have drawn yet. Use the
                    // already matched backend under a short immutable borrow.
                    let (getter, offset) = if session.surface == Surface::Audio {
                        let Some(audio) = AUDIO.get() else { return };
                        (audio.clock.method, audio.rate)
                    } else {
                        let Some(clock) = super::VIDEO_CLOCK.get() else { return };
                        (clock.getter, clock.rate)
                    };
                    if !entity::inspect(app, target.backend, |backend| {
                        let read: Clock = std::mem::transmute(getter);
                        snapshot_rate(read(backend), offset).is_some_and(|now| now.rate == playback.timeline.rate)
                    }) {
                        return;
                    }
                    let set: extern "C-unwind" fn(*mut u8, f64, *mut c_void) = std::mem::transmute(set_rate);
                    set(model, rate, app);
                }
            }
            changed = true;
        }
    });
    if changed {
        Gpui::notify_view(app, target.entity);
    }
}

#[test]
fn borrowed_audio_duration_and_elapsed_time_are_optional_and_never_guessed() {
    let read = |tag: u64, seconds: f64, position| {
        let clock = [tag, seconds.to_bits(), 1.5_f64.to_bits()];
        // SAFETY: the clock contains the optional duration followed by the rate.
        unsafe { audio_timeline(clock.as_ptr().cast(), 16, Some(8), position) }.unwrap()
    };
    let current = read(1, 2.0, Some(0.5));
    assert_eq!(current.duration, Some(2.0));
    assert_eq!(current.position, Some(0.5));
    let seek = Action::Seek(2.0);
    assert!(seek.allowed(current));
    assert!(!seek.allowed(read(1, 1.9, Some(0.5))));
    let unknown = read(0, f64::NAN, Some(0.5));
    assert_eq!(unknown.position, Some(0.5));
    assert!(!seek.allowed(unknown));
    for missing in [
        read(2, 2.0, Some(0.5)),
        read(1, f64::NAN, Some(0.5)),
        read(1, 2.0, None),
    ] {
        assert!(missing.position.is_none());
        assert!(!seek.allowed(missing));
        assert_eq!(missing.rate, 1.5);
    }
}

#[test]
fn the_borrowed_player_clock_rejects_missing_or_changed_rates() {
    let previous = Timeline::rate_only(1.2).unwrap();
    let mut clock = [0.0_f64, f64::from(1.2_f32)];
    let current = |clock: *const u8| {
        // SAFETY: either null or a borrowed pair with the rate as its second f64.
        unsafe { snapshot_rate(clock, std::mem::size_of::<f64>()) }.is_some_and(|now| now.rate == previous.rate)
    };
    assert!(current(clock.as_ptr().cast()));
    clock[1] = 1.5;
    assert!(!current(clock.as_ptr().cast()));
    clock[1] = f64::NAN;
    assert!(!current(clock.as_ptr().cast()));
    assert!(!current(std::ptr::null()));
}

pub(super) fn install_inline(image: &Image, inline: Inline) -> Result<(), String> {
    let call = inline.create;
    replace_direct_call(
        image,
        call.site,
        call.method,
        create_inline as *const () as usize,
        || {
            INLINE.set(inline).map_err(|_| "already installed")?;
            INLINE_CREATE.store(call.method, Ordering::Release);
            Ok(())
        },
    )
}

pub(super) fn install_transport(image: &Image, transport: Transport) -> Result<(), String> {
    let call = transport.position;
    replace_direct_call(
        image,
        call.site,
        call.method,
        audio_position as *const () as usize,
        || TRANSPORT.set(transport).map_err(|_| "audio timeline already installed"),
    )
}

pub(super) fn install_audio(image: &Image, player: audio::Audio) -> Result<(), String> {
    AUDIO.set(player).map_err(|_| "audio player already installed")?;
    let player = audio();
    // SAFETY: the same unique AudioView Any vtable backs both constructors.
    let hook = unsafe { Hook::install(player.drop, retire_audio as *const () as usize, &AUDIO_DROP) }?;
    std::mem::forget(hook);
    let tap = |call: Call, hook: usize| replace_direct_call(image, call.site, call.method, hook, || Ok(()));
    tap(player.backend, audio_backend as *const () as usize)?;
    tap(player.playing, audio_playing as *const () as usize)?;
    tap(player.clock, audio_clock as *const () as usize)?;
    for call in player.render {
        tap(call, render_audio as *const () as usize)?;
    }
    for call in player.create {
        tap(call, create_audio as *const () as usize)?;
    }
    Ok(())
}

pub(super) fn install(image: &Image, player: &Player) -> Result<(), String> {
    // SAFETY: the type-checked vtable identifies this exact single-argument
    // destructor. Installation runs before the native application starts.
    let hook = unsafe { Hook::install(player.drop, retire as *const () as usize, &DROP) }?;
    std::mem::forget(hook);
    let tap = |call: Call, detour: usize, slot: &AtomicUsize| {
        replace_direct_call(image, call.site, call.method, detour, || {
            slot.store(call.method, Ordering::Release);
            Ok(())
        })
    };
    for site in player.sites {
        tap(
            Call {
                site,
                method: player.snapshot,
            },
            read as *const () as usize,
            &READ,
        )?;
    }
    tap(player.backend, backend as *const () as usize, &BACKEND)?;
    tap(player.playing, playing as *const () as usize, &PLAYING)?;
    tap(player.render, render as *const () as usize, &RENDER)?;
    tap(player.create, create as *const () as usize, &CREATE)
}
