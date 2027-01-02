//! A private, in-memory fixture. No global tray, Phoenix callback, disk file
//! or gateway transport participates in this test.
use super::super::{DRAW, Layout, Removal, Rows, Tray, begin_draw, claims::Ticket, describe, observed};
use super::{Fields, Preview};
use crate::api::RequestScope;
use crate::plugin_api::composer::{ACCOUNT, Composer, delivery, owner::Owner};
use std::ffi::c_void;
use std::io::Cursor;
use std::sync::Arc;
use std::sync::atomic::Ordering;

const NAME: &str = "fixture.png";
const CHANNEL: u64 = 300_000_000_000_000_123;
const OWNER: &str = "LocalImageFixture";
type Row = [usize; 4];

struct Fixture {
    rows: Vec<Row>,
    removed: Vec<u64>,
}

extern "C-unwind" fn access(cx: *mut c_void) -> *mut c_void {
    cx
}

extern "C-unwind" fn query(out: *mut Rows, cx: *mut c_void, channel: u64) -> *mut Rows {
    assert_eq!(channel, CHANNEL);
    // SAFETY: the test passes a live Fixture and the query's output buffer.
    unsafe {
        let mut rows = (*cx.cast::<Fixture>()).rows.clone();
        out.write([rows.capacity(), rows.as_mut_ptr() as usize, rows.len()]);
        std::mem::forget(rows);
    }
    out
}

extern "C-unwind" fn release(rows: *mut Rows) {
    // SAFETY: query transferred ownership of this exact Vec to the caller.
    unsafe {
        let [capacity, ptr, len] = *rows;
        drop(Vec::from_raw_parts(ptr as *mut Row, len, capacity));
    }
}

extern "C-unwind" fn remove(_: *mut c_void, id: u64, cx: *mut c_void) {
    // SAFETY: the mock pane action has exclusive access to this fixture.
    let model = unsafe { &mut *cx.cast::<Fixture>() };
    model.removed.push(id);
    model.rows.retain(|row| row[0] as u64 != id);
}

#[test]
fn staged_image_round_trip_revalidates_the_scoped_removal_in_memory() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let composer = Composer {
        account: ACCOUNT.load(Ordering::Acquire),
        mount: 7,
        view: [13; 4],
        window: 1,
        owner: Some(Owner::Sidebar),
        channel: CHANNEL,
        handle: [23; 4],
    };
    let plugin = Arc::new(());
    let scope = RequestScope::plugin(&plugin);
    let mut png = Vec::new();
    image::DynamicImage::new_rgba8(2, 1)
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let staged = delivery::stage_in_memory(OWNER, scope.clone(), composer, NAME, png.clone()).unwrap();
    assert_eq!(staged, png);
    let decoded = image::load_from_memory(&staged).unwrap();
    let row = |id| [id, NAME.as_ptr() as usize, NAME.len(), 0];
    let mut model = Fixture {
        rows: vec![row(7), row(8)],
        removed: Vec::new(),
    };
    let action = Removal {
        tray: Tray {
            site: 0,
            tile: 0,
            getter: query as *const () as usize,
            layout: Layout {
                stride: size_of::<Row>(),
                id: 0,
                name: 8,
                spoiler: Some(24),
            },
        },
        method: remove as *const () as usize,
        context: access as *const () as usize,
        client: access as *const () as usize,
        release: release as *const () as usize,
        tag: 0,
        channel: 8,
    };
    let mut view = [1u64, CHANNEL];
    let pane = view.as_mut_ptr().cast();
    let cx = (&raw mut model).cast();
    let _draw = begin_draw(CHANNEL);
    // SAFETY: the test owns the view and the fixture for the whole query.
    let files = unsafe { action.current(pane, cx, CHANNEL) };
    DRAW.with_borrow_mut(|frame| frame.as_mut().unwrap().files = files);
    let tile = Preview {
        site: 0,
        tile: 0,
        id: 0,
        fields: Fields {
            image: 0,
            dimensions: 8,
        },
    };
    let data = [1, 0, 1, decoded.width(), decoded.height()];
    // SAFETY: the stack record and both mock rows stay live during the borrow.
    unsafe { tile.record(model.rows[0].as_ptr().cast(), data.as_ptr().cast()) };
    let files = observed(CHANNEL).unwrap();
    assert_eq!(
        describe(&files)[0],
        serde_json::json!({
            "id":"7", "filename":NAME, "spoiler":false, "width":2, "height":1
        })
    );
    let run = |model: &mut Fixture, ticket: &Ticket| {
        // SAFETY: these calls use only the local, typed fixture functions above.
        unsafe { action.run(pane, std::ptr::from_mut(model).cast(), CHANNEL, &files[0], ticket) };
    };
    let ticket = || Ticket::reserve(OWNER, composer, 7, scope.clone()).unwrap();
    model.rows[0][3] = 1;
    run(&mut model, &ticket());
    assert!(model.removed.is_empty());
    model.rows[0][3] = 0;
    model.rows.reverse();
    let first = ticket();
    run(&mut model, &first);
    run(&mut model, &ticket());
    assert_eq!(model.removed, [7]);
    assert_eq!(model.rows, [row(8)]);
    model.rows.push(row(7));
    run(&mut model, &first);
    let stale = ticket();
    drop(plugin);
    run(&mut model, &stale);
    assert_eq!(model.removed, [7]);
    assert_eq!(model.rows, [row(8), row(7)]);
    assert!(delivery::stage_in_memory(OWNER, scope, composer, NAME, png).is_err());
}
