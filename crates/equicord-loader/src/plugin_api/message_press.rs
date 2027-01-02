//! A selection drag must not become a click when GPUI releases the primary
//! button above a message. Listen for the press on the row or action itself,
//! and observe motion once per native input dispatch, even outside that row.

use std::cell::Cell;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use iced_x86::{Instruction, Mnemonic};

use super::{direct_call, markup_code};
use crate::api::gateway;
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};
use crate::utils::image::Image;

static DISTANCE: OnceLock<f64> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(0);
static ACTION: AtomicU64 = AtomicU64::new(0);

// Both Mana's mouse-move handler and the selection update it calls compare
// the Euclidean distance in logical pixels with the same double. The branch
// skips selection only while the threshold is strictly greater.
fn distance_constant(body: &[Instruction]) -> Option<usize> {
    body.windows(5).find_map(|part| {
        let [convert, root, load, compare, branch] = part else {
            return None;
        };
        (convert.mnemonic() == Mnemonic::Cvtss2sd
            && root.mnemonic() == Mnemonic::Sqrtsd
            && root.op1_register() == convert.op0_register()
            && load.mnemonic() == Mnemonic::Movsd
            && load.is_ip_rel_memory_operand()
            && compare.mnemonic() == Mnemonic::Ucomisd
            && compare.op0_register() == load.op0_register()
            && compare.op1_register() == root.op0_register()
            && branch.mnemonic() == Mnemonic::Ja)
            .then(|| load.ip_rel_memory_address() as usize)
    })
}

pub(super) fn locate(image: &Image) -> Option<(f64, usize)> {
    let candidates = image
        .functions_in_file(b"mana-gpui/src/components/selectable.rs")
        .into_iter()
        .filter_map(|(start, _)| {
            let body = markup_code(image, start)?;
            Some((start, distance_constant(&body)?, body))
        })
        .collect::<Vec<_>>();
    let [first, second] = candidates.as_slice() else {
        return None;
    };
    if first.1 != second.1 {
        return None;
    }
    let movement = if first.2.iter().any(|i| direct_call(i) == Some(second.0)) {
        first.0
    } else if second.2.iter().any(|i| direct_call(i) == Some(first.0)) {
        second.0
    } else {
        return None;
    };
    let px = f64::from_le_bytes(image.read(first.1, size_of::<f64>())?.try_into().ok()?);
    (px.is_finite() && px > 0.0).then_some((px, movement))
}

pub(super) fn install(image: &Image) -> Option<usize> {
    let (distance, movement) = locate(image)?;
    DISTANCE.set(distance).ok()?;
    Some(movement)
}

pub(crate) fn available() -> bool {
    DISTANCE.get().is_some() && crate::patches::middle_click_tweaks::dispatch_available()
}

pub(crate) fn invalidate() {
    // Account and subscription changes can arrive off the UI thread.
    ACTION.store(0, Ordering::Release);
    GENERATION.fetch_add(1, Ordering::Release);
}

fn action_key(slot: &str, owner: &str, id: &str) -> u64 {
    let feed = |hash, arg: &str| fnv1a_64(fnv1a_64(hash, arg.as_bytes()), &[0x1f]);
    feed(feed(feed(FNV1A_64_OFFSET, slot), owner), id)
}

fn matches_action(entry: &super::ExtensionEntry, key: u64) -> bool {
    key != 0
        && matches!(entry.slot.as_str(), "message_accessory" | "message_popover")
        && key == action_key(&entry.slot, &entry.owner, &entry.id)
}

pub(crate) fn removed(entry: &super::ExtensionEntry) {
    if matches_action(entry, ACTION.load(Ordering::Acquire)) {
        invalidate();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gesture {
    Click,
    Selectable,
    Drag,
}

#[derive(Clone, Copy)]
struct Press {
    window: usize,
    row_key: usize,
    target: [usize; 3],
    position: [f32; 2],
    generation: u64,
    start: Instant,
    held_ms: Option<u64>,
    gesture: Gesture,
}

impl Press {
    fn update(mut self, window: usize, [x, y]: [f32; 2], distance: f64, released: bool) -> Option<Self> {
        if self.window != window || self.held_ms.is_some() {
            return None;
        }
        let dx = x - self.position[0];
        let dy = y - self.position[1];
        let movement = f64::from(dx * dx + dy * dy).sqrt();
        if !movement.is_finite() {
            return None;
        }
        if movement >= distance {
            // Only the row's primary listener may retain a drag. Once it
            // crossed the threshold, returning to the origin cannot click.
            if self.gesture == Gesture::Click {
                return None;
            }
            self.gesture = Gesture::Drag;
        }
        if released {
            self.held_ms = Some(self.start.elapsed().as_millis() as u64);
        }
        Some(self)
    }

    fn finish(self, window: usize, target: [usize; 3], generation: u64, focused: bool) -> Option<u64> {
        if self.gesture == Gesture::Drag
            || !focused
            || self.window != window
            || self.target != target
            || self.generation != generation
        {
            return None;
        }
        self.held_ms
    }
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

pub(crate) fn input(window: usize, position: [f32; 2], down: bool, up: bool) {
    let Some(press) = PRESS.take() else { return };
    if !down
        && let Some(&distance) = DISTANCE.get()
        && let Some(press) = press.update(window, position, distance, up)
    {
        PRESS.set(Some(press));
    } else {
        ACTION.store(0, Ordering::Release);
    }
}

// Slot payloads contain the owner, action id and row ids. Use their stable
// identity across redraws without retaining a pointer into a dropped listener.
pub(crate) fn slot_target(handler: usize, arg: &str) -> [usize; 3] {
    let mut pieces = arg.split('\x1f');
    let mut part = || pieces.next().unwrap_or_default();
    let key = action_key(part(), part(), part());
    [
        handler,
        fnv1a_64(FNV1A_64_OFFSET, arg.as_bytes()) as usize,
        key as usize,
    ]
}

pub(crate) fn begin(window: usize, target: [usize; 3], position: [f32; 2], slot: bool, row_key: usize) {
    // Bubble order visits the most specific control before the message.
    if PRESS.get().is_none() {
        if slot {
            ACTION.store(target[2] as u64, Ordering::Release);
        }
        PRESS.set(Some(Press {
            window,
            row_key,
            target,
            position,
            generation: GENERATION.load(Ordering::Acquire),
            start: Instant::now(),
            held_ms: None,
            gesture: if !slot && row_key != 0 && gateway::observes_message_selections() {
                Gesture::Selectable
            } else {
                Gesture::Click
            },
        }));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReleasedRow {
    pub key: usize,
    pub message: u64,
    pub channel: u64,
    pub generation: u64,
    pub dragged: bool,
}

pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

pub(super) fn released_row(window: usize) -> Option<ReleasedRow> {
    let press = PRESS.get()?;
    let [0, message, channel] = press.target else {
        return None;
    };
    let dragged = press.gesture == Gesture::Drag;
    let subscribed = if dragged {
        gateway::observes_message_selections()
    } else {
        gateway::observes_message_clicks()
    };
    (subscribed
        && press.window == window
        && press.row_key != 0
        && press.held_ms.is_some()
        && press.generation == generation())
    .then_some(ReleasedRow {
        key: press.row_key,
        message: message as u64,
        channel: channel as u64,
        generation: press.generation,
        dragged,
    })
}

pub(super) fn consume_drag(window: usize, row: ReleasedRow) -> bool {
    if !row.dragged || released_row(window) != Some(row) {
        return false;
    }
    PRESS.take();
    true
}

pub(crate) fn finish(window: usize, target: [usize; 3]) -> Option<u64> {
    // Consume before calling any plugin, including on an unmatched release.
    let press = PRESS.take()?;
    ACTION.store(0, Ordering::Release);
    press.finish(
        window,
        target,
        GENERATION.load(Ordering::Acquire),
        crate::plugin_api::notifications::card::focused(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_press_finds_the_shared_mana_selection_threshold() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        assert!(locate(&image).is_some());
    }

    #[test]
    fn message_press_distinguishes_jitter_from_a_selection_drag() {
        let press = Press {
            window: 5,
            row_key: 7,
            target: [0, 1, 2],
            position: [10.0, 10.0],
            generation: 3,
            start: Instant::now() - std::time::Duration::from_millis(120),
            held_ms: None,
            gesture: Gesture::Click,
        };
        assert_eq!(press.finish(5, press.target, 3, true), None);
        assert!(press.update(5, [13.0, 10.0], 3.0, false).is_none());
        assert!(press.update(5, [12.5, 12.0], 3.0, true).is_none());
        assert!(press.update(5, [f32::NAN, 10.0], 3.0, true).is_none());
        assert!(press.update(6, press.position, 3.0, true).is_none());
        let moved = press.update(5, [11.5, 10.5], 3.0, false).unwrap();
        assert!(moved.update(5, [13.0, 10.0], 3.0, true).is_none());
        let up = moved.update(5, [11.0, 11.0], 3.0, true).unwrap();
        assert!(up.finish(5, press.target, 3, true).unwrap() >= 120);
        assert!(up.update(5, press.position, 3.0, true).is_none());
        assert_eq!(up.finish(5, [0, 4, 2], 3, true), None);
        assert_eq!(up.finish(5, [0, 1, 4], 3, true), None);
        assert_eq!(up.finish(5, press.target, 4, true), None);
        assert_eq!(up.finish(5, press.target, 3, false), None);
    }

    #[test]
    fn message_press_preserves_a_selection_drag_without_clicking_on_return() {
        let press = Press {
            window: 5,
            row_key: 7,
            target: [0, 1, 2],
            position: [10.0, 10.0],
            generation: 3,
            start: Instant::now(),
            held_ms: None,
            gesture: Gesture::Selectable,
        };
        let click = press.update(5, [11.5, 10.5], 3.0, true).unwrap();
        assert!(click.finish(5, press.target, 3, true).is_some());
        let drag = press.update(5, [13.0, 10.0], 3.0, false).unwrap();
        let up = drag.update(5, press.position, 3.0, true).unwrap();
        assert!(up.gesture == Gesture::Drag);
        assert_eq!(up.finish(5, press.target, 3, true), None);
        assert!(drag.update(6, press.position, 3.0, true).is_none());
        assert!(up.update(5, press.position, 3.0, true).is_none());
    }

    #[test]
    fn message_press_prefers_the_action_and_never_reuses_a_release() {
        let slot = slot_target(1, "message_accessory\x1fPlugin\x1fone\x1f123");
        let position = [2.0, 8.0];
        begin(4, slot, position, true, 0);
        begin(4, [0, 3, 4], position, false, 7);
        assert_eq!(PRESS.get().unwrap().target, slot);
        let release = PRESS.take().unwrap().update(4, position, 3.0, true).unwrap();
        assert_eq!(release.finish(4, slot_target(1, "two"), release.generation, true), None);
        PRESS.set(Some(release));
        assert!(finish(5, slot).is_none());
        assert!(PRESS.get().is_none());
        begin(4, slot, position, true, 0);
        input(4, position, true, false);
        assert!(PRESS.get().is_none());
    }

    #[test]
    fn message_press_only_invalidates_the_removed_action() {
        let target = slot_target(1, "message_accessory\x1fPlugin\x1fone\x1f123");
        let mut entry = super::super::ExtensionEntry {
            slot: "message_accessory".into(),
            owner: "Plugin".into(),
            id: "one".into(),
            target: String::new(),
            meta: serde_json::Value::Null,
            hidden: false,
        };
        let key = target[2] as u64;
        assert!(matches_action(&entry, key));
        entry.owner = "Other".into();
        assert!(!matches_action(&entry, key));
        entry.owner = "Plugin".into();
        entry.slot = "message_popover".into();
        assert!(!matches_action(&entry, key));
    }
}
