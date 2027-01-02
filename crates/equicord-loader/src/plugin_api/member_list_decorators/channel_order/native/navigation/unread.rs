//! The channel jump walker keeps a guild marker followed by eligible
//! channel records. Leave its filtering and unread checks to Phoenix.

use std::mem::{MaybeUninit, offset_of};

use iced_x86::{Code, Mnemonic, OpKind, Register};

use super::super::{Image, List};
use super::Candidate;
use crate::plugin_api::member_list_decorators::{navigation::code, unread_navigation::scope};
use crate::utils::arguments;
use crate::utils::image::Callees;

const GUILD: u16 = 0xfffe;

#[repr(C)]
#[derive(Clone, Copy)]
struct Jump {
    id: MaybeUninit<u64>,
    extra: MaybeUninit<u32>,
    kind: u16,
    flags: [MaybeUninit<u8>; 10],
}

impl Candidate for Jump {
    fn prefix(&self) -> Option<usize> {
        (self.kind == GUILD).then_some(1)
    }

    fn channel(&self) -> Option<u64> {
        // The top discriminants are reserved for the marker and internal
        // iterator states. Unknown records invalidate the whole request.
        // SAFETY: the walker compares only live channel records by ID.
        (self.kind < 0xfffc).then(|| unsafe { self.id.assume_init() })
    }
}

fn locate(image: &Image) -> Option<(usize, usize)> {
    let (walk, scope) = scope(image)?;
    // The active-channel lookup skips the guild marker and compares each
    // other record's first word against the selected channel snowflake.
    if !code(image, walk)?.windows(6).any(|ops| {
        let [kind, skip, id, found, _, next] = ops else {
            return false;
        };
        kind.mnemonic() == Mnemonic::Cmp
            && kind.op1_kind() == OpKind::Immediate8to16
            && kind.immediate8to16() as u16 == GUILD
            && kind.memory_displacement64() == offset_of!(Jump, kind) as u64
            && skip.mnemonic() == Mnemonic::Je
            && id.code() == Code::Cmp_rm64_r64
            && id.memory_displacement64() == 0
            && id.memory_base() == kind.memory_base()
            && id.memory_index() == kind.memory_index()
            && found.mnemonic() == Mnemonic::Je
            && next.mnemonic() == Mnemonic::Add
            && next.op0_register() == kind.memory_index()
            && next.op1_kind() == OpKind::Immediate8to64
            && next.immediate8to64() == size_of::<Jump>() as i64
    }) {
        return None;
    }
    // The other branches do not prepend the marker to their iterators.
    let body = code(image, scope)?;
    let mut calls = body.windows(5).filter_map(|ops| {
        let [guild, marker, _, _, call] = ops else { return None };
        (guild.code() == Code::Mov_rm64_r64
            && guild.memory_base() != Register::None
            && marker.code() == Code::Mov_rm16_imm16
            && marker.memory_base() == guild.memory_base()
            && marker.memory_displacement64()
                == guild
                    .memory_displacement64()
                    .wrapping_add(offset_of!(Jump, kind) as u64)
            && marker.immediate16() == GUILD
            && call.is_call_near())
        .then(|| (call.ip() as usize, call.near_branch_target() as usize))
    });
    let (site, target) = calls.next()?;
    if calls.next().is_some() || image.only_caller(target)? != site {
        return None;
    }
    arguments::forwards(image, target, 2).ok()?;
    // Check the marker is copied to the same field in both the first
    // element and the collector's subsequent indexed appends.
    let copies = |target, indexed| {
        code(image, target).is_some_and(|ops| {
            ops.iter().any(|op| {
                op.code() == Code::Mov_rm16_r16
                    && op.memory_displacement64() == offset_of!(Jump, kind) as u64
                    && (op.memory_index() != Register::None) == indexed
            }) && ops
                .iter()
                .any(|op| op.code() == Code::Mov_rm64_imm32 && op.immediate32to64() == size_of::<Jump>() as i64)
        })
    };
    if !copies(target, false)
        || !image
            .callees(target, Callees::CALLS)
            .into_iter()
            .any(|fill| copies(fill, true))
    {
        return None;
    }
    Some((site, target))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn install(image: &Image) -> Result<(), String> {
    use std::sync::OnceLock;

    type Collect = extern "C-unwind" fn(*mut List<Jump>, *mut u8) -> *mut List<Jump>;
    static NATIVE: OnceLock<Collect> = OnceLock::new();

    extern "C-unwind" fn collect(out: *mut List<Jump>, iter: *mut u8) -> *mut List<Jump> {
        let result = NATIVE.get().unwrap()(out, iter);
        // SAFETY: only the verified temporary guild vector is returned here.
        unsafe { super::project_result(out, result) };
        result
    }

    let (site, target) = locate(image).ok_or("guild channel jump collector unavailable")?;
    crate::utils::hook::replace_direct_call(image, site, target, collect as *const () as usize, || {
        // SAFETY: locate verifies both arguments and the owned record layout.
        NATIVE
            .set(unsafe { std::mem::transmute::<usize, Collect>(target) })
            .map_err(|_| "guild channel jump collector already installed")
    })
}

#[test]
fn guild_unread_navigation_locates_only_the_guild_branch_of_the_shared_walk() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    if image.arm64 {
        return;
    }
    let (site, target) = locate(&image).expect("guild channel jump list");
    let mut pins = crate::utils::pins::Pins::open(&image, "guild_unread_navigation");
    pins.address("collector", target);
    pins.address("collector_call", site);
}

#[test]
fn guild_unread_navigation_keeps_the_guild_marker_and_all_channel_metadata() {
    use std::sync::Mutex;

    let order = super::Navigation(Mutex::new(vec![(10, 3), (20, usize::MAX), (30, 1)]));
    let item = |id: u64, kind| Jump {
        id: MaybeUninit::new(id),
        kind,
        extra: MaybeUninit::new(id as u32 + 1),
        flags: [MaybeUninit::new(id as u8 + 2); 10],
    };
    let project = |rows: &mut [Jump]| {
        let mut output = List {
            len: rows.len(),
            capacity: rows.len(),
            data: rows.as_mut_ptr(),
        };
        // SAFETY: the fixture owns and initializes every byte of this list.
        let accepted = unsafe { order.apply(&mut output) }.is_some();
        assert_eq!(output.data, rows.as_mut_ptr());
        assert_eq!(output.capacity, rows.len());
        (accepted, output.len)
    };
    let mut rows = [item(42, GUILD), item(10, 0), item(20, 5), item(30, 11)];
    assert_eq!(project(&mut rows), (true, 3));
    for (row, (id, kind)) in rows.iter().zip([(42, GUILD), (30, 11), (10, 0)]) {
        assert_eq!((unsafe { row.id.assume_init() }, row.kind), (id, kind));
        assert_eq!(unsafe { row.extra.assume_init() }, id as u32 + 1);
        assert_eq!(unsafe { row.flags[9].assume_init() }, id as u8 + 2);
    }
    for unrelated in [item(99, 0), item(10, GUILD)] {
        let mut rows = [item(42, GUILD), unrelated, item(20, 5)];
        assert_eq!(project(&mut rows), (false, 3));
        assert_eq!(unsafe { rows[1].id.assume_init() }, unsafe {
            unrelated.id.assume_init()
        });
    }
    let mut no_marker = [item(10, 0), item(20, 5)];
    assert_eq!(project(&mut no_marker), (false, 2));
}
