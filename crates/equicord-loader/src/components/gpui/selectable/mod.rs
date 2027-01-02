//! Native selectable text during custom modal rendering on Windows.

mod locate;
mod syntax;

pub(in crate::components) use syntax::CodeColors;

use std::mem::transmute;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::Ordering;

use super::{BASICS, Div, Gpui, allocate, modal};
use crate::patches::gateway;
use crate::utils::image::Image;

static BUILDERS: OnceLock<locate::Builders> = OnceLock::new();

type Text = [u64; 9];

#[repr(C)]
struct Region {
    // GPUI ElementId::Integer, followed by the owned AnyElement.
    id: [u64; 5],
    child: [u64; 4],
}

#[repr(C)]
struct Highlight {
    start: usize,
    end: usize,
    style: [u32; 28],
}

impl Highlight {
    // Some(Hsla) and the absent optional font and decoration tags.
    // locate::foreground checks all of these against the native builder.
    const TAGS: [(i64, u8, u64); 7] = [
        (0, 4, 1),
        (20, 4, 0),
        (28, 4, 0),
        (48, 4, 0),
        (56, 4, 2),
        (84, 4, 2),
        (108, 1, 255),
    ];

    fn foreground(range: &Range<usize>, color: [f32; 4]) -> Self {
        let mut style = [0; 28];
        for (at, _, tag) in Self::TAGS {
            style[at as usize / 4] = tag as u32;
        }
        style[1..5].copy_from_slice(&color.map(f32::to_bits));
        Self {
            start: range.start,
            end: range.end,
            style,
        }
    }
}

pub(super) fn prepare(image: &Image, div: usize) {
    match locate::locate(image, div) {
        Ok(builders) => {
            let _ = BUILDERS.set(builders);
            syntax::prepare(image);
        }
        Err(reason) => crate::log(&format!("modals: code selection unavailable: {reason}")),
    }
}

fn valid(text: &str, spans: &[(Range<usize>, [f32; 4])]) -> bool {
    let mut end = 0;
    spans.iter().all(|(range, _)| {
        let ok = range.start >= end && !range.is_empty() && text.get(range.clone()).is_some();
        end = range.end;
        ok
    })
}

impl Gpui {
    pub(crate) fn selectable_code(&self, id: u64, text: &str, spans: &[(Range<usize>, [f32; 4])]) -> Option<Div> {
        let builders = BUILDERS.get()?;
        let location = BASICS.get()?.location;
        let window = modal::RENDER_WINDOW.load(Ordering::Relaxed);
        let app = modal::render_app() as usize;
        if location == 0 || window == 0 || app == 0 || text.is_empty() || !valid(text, spans) {
            return None;
        }
        let bytes = spans.len().checked_mul(size_of::<Highlight>())?;
        // SAFETY: the string and the optional range vector both use the
        // Phoenix allocator. Each builder consumes its input once.
        unsafe {
            let mut string = gateway::alloc_phoenix_string(text)?;
            let mut ranges = [0, align_of::<Highlight>(), 0];
            if bytes != 0 {
                let data = allocate(align_of::<Highlight>(), bytes).cast::<Highlight>();
                if data.is_null() {
                    gateway::free(string[1], string[0]);
                    return None;
                }
                for (index, (range, color)) in spans.iter().enumerate() {
                    data.add(index).write(Highlight::foreground(range, *color));
                }
                ranges = [spans.len(), data as usize, spans.len()];
            }
            let new: extern "C" fn(*mut Text, *mut [usize; 3], usize) = transmute(builders.new);
            let highlight: extern "C" fn(*mut Text, *mut Text, *mut [usize; 3], usize) = transmute(builders.highlights);
            let into_any: extern "C" fn(*mut [u64; 4], *mut Text, usize) = transmute(builders.into_any);
            let render: extern "C" fn(*mut Div, *mut Region, usize, usize) = transmute(builders.region);
            let mut leaf = [0; 9];
            let mut styled = [0; 9];
            let mut region = Region {
                id: [1, id, 0, 0, 0],
                child: [0; 4],
            };
            new(&mut leaf, &mut string, location);
            highlight(&mut styled, &mut leaf, &mut ranges, location);
            into_any(&mut region.child, &mut styled, location);
            // Window and App are borrowed only for this modal render. Phoenix
            // retains Held in this window and drops it with the keyed state.
            let mut out = Div([0; 0x88]);
            render(&mut out, &mut region, window, app);
            Some(out)
        }
    }
}

#[test]
fn modal_code_checks_native_highlights_and_rejects_invalid_utf8_ranges() {
    let color = [0.1, 0.3, 0.75, 1.0];
    assert_eq!(size_of::<Highlight>(), 128);
    let span = Highlight::foreground(&(1..4), color);
    assert_eq!((span.start, span.end), (1, 4));
    assert_eq!(&span.style[1..5], &color.map(f32::to_bits));
    assert_eq!(
        [span.style[0], span.style[14], span.style[21], span.style[27]],
        [1, 2, 2, 255]
    );
    assert!(valid("a雪b", &[(0..1, color), (1..4, color)]));
    assert!(!valid("a雪b", &[(0..2, color)]));
    assert!(!valid("a雪b", &[(1..5, color), (4..5, color)]));
    assert!(!valid("a雪b", &[(5..5, color)]));
    assert!(!valid("a雪b", &[(4..6, color)]));
}
