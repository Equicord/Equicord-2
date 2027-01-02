//! Reuse the nested RailFolderTileView builder so only the primary folder
//! has motion state, focus, a menu and a drop target for that folder.

use std::ops::ControlFlow;

use iced_x86::{Code, Mnemonic, Register};

use super::{Div, Image, LAYOUT, div_copy, folders};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::Callees;
use crate::utils::ops::{Op, Target};
use crate::utils::{arguments, hook};

pub(super) struct Builder {
    pub(super) site: usize,
    pub(super) collect: usize,
    pub(super) children: usize,
}

#[repr(C)]
struct Iter {
    begin: *const usize,
    end: *const usize,
    rail: usize,
    folder: *const u64,
    settled: *const u8,
    cx: usize,
}

type Elements = [usize; 3];
type Collect = extern "C-unwind" fn(*mut Elements, *const Iter) -> *mut Elements;
type Children = extern "C-unwind" fn(*mut Div, *mut Div, *mut Elements) -> *mut Div;

fn builds_tiles(image: &Image, collect: usize, guild: usize) -> bool {
    const TILE: &[u8] = b"discord_desktop_guild_rail_view::rail::tile_view::RailFolderTileView";
    let owners: Vec<_> = image
        .find(TILE)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    // The Vec collector passes its borrowed iterator to the fold. The fold
    // loads the same Arc<Guild> ID as the stock rail's selected-guild test.
    image.callees(collect, Callees::CALLS).into_iter().any(|fold| {
        if !image
            .callees(fold, Callees::CALLS)
            .iter()
            .any(|target| owners.contains(target))
        {
            return false;
        }
        let Some(body) = folders::code(image, fold) else {
            return false;
        };
        body.windows(2).any(|ops| {
            let [arc, id] = ops else { return false };
            arc.code() == Code::Mov_r64_rm64
                && arc.memory_index() != Register::None
                && arc.memory_index_scale() == 8
                && id.code() == Code::Mov_r64_rm64
                && id.memory_base() == arc.op0_register()
                && id.memory_displacement64() == guild as u64
        })
    })
}

fn collector(image: &Image, folder: usize, field: usize, marker: usize) -> Option<(usize, usize)> {
    let mut candidates = Vec::new();
    let (_, end) = image.function_bounds(folder)?;
    flow::walk::<()>(image, folder, end, |op, state| {
        if op.at < marker
            && let Op::Call(Target::Direct(target)) = op.op
            && let Value::Stack(iter) = state.argument(1)
            && matches!(state.argument(0), Value::Stack(_))
        {
            let word = |n: i64| state.pointee(Value::Stack(iter + 8 * n));
            if word(2) == Value::Argument(1)
                && matches!(word(3), Value::Stack(_))
                && state.pointee(word(3))
                    == (Value::Loaded {
                        from: Holder::Argument(3),
                        offset: field as i64,
                        size: 8,
                    })
                && matches!(word(4), Value::Stack(_))
                && word(5) == Value::Argument(7)
            {
                candidates.push((op.at, target));
            }
        }
        ControlFlow::Continue(())
    });
    // The two leading iterator fields delimit a borrowed slice of
    // pointer-sized guild Arcs. Other calls reuse the iterator's stack
    // slot after collection, so require the live begin and end stores.
    let body = folders::code(image, folder)?;
    candidates.retain(|&(site, _)| {
        let Some(index) = body.iter().position(|op| op.ip() as usize == site) else {
            return false;
        };
        body[index.saturating_sub(18)..index].windows(4).any(|ops| {
            let [range, dest, begin, end] = ops else { return false };
            range.mnemonic() == Mnemonic::Lea
                && range.memory_index_scale() == 8
                && range.memory_index() != Register::None
                && dest.mnemonic() == Mnemonic::Lea
                && dest.op0_register() == Register::RDX
                && begin.code() == Code::Mov_rm64_r64
                && begin.memory_base() == Register::RDX
                && begin.memory_displacement64() == 0
                && begin.op1_register() == range.memory_base()
                && end.code() == Code::Mov_rm64_r64
                && end.memory_base() == Register::RDX
                && end.memory_displacement64() == 8
                && end.op1_register() == range.op0_register()
        })
    });
    let [(site, collect)] = candidates[..] else { return None };
    arguments::forwards(image, collect, 2).ok()?;
    Some((site, collect))
}

fn takes_elements(image: &Image, target: usize, offset: usize, copy: usize) -> bool {
    // Div::children takes ownership of Vec<AnyElement>, appends to the
    // located children field and returns its Div by the same owned move.
    let Some(body) = folders::code(image, target) else {
        return false;
    };
    if !body.windows(4).any(|ops| {
        let [_, _, length, scale] = ops else { return false };
        ops[..3].iter().enumerate().all(|(index, op)| {
            op.code() == Code::Mov_r64_rm64
                && op.memory_base() == Register::R8
                && op.memory_displacement64() == (8 * index) as u64
        }) && scale.mnemonic() == Mnemonic::Shl
            && scale.op0_register() == length.op0_register()
            && scale.code() == Code::Shl_rm64_imm8
            && 1usize.checked_shl(scale.immediate8().into()) == Some(size_of::<[u64; 4]>())
    }) || div_copy(image, target) != Some(copy)
    {
        return false;
    }
    let Some((start, end)) = image.function_bounds(target) else {
        return false;
    };
    flow::walk(image, start, end, |op, state| {
        if matches!(op.op, Op::Call(Target::Direct(_)))
            && state.argument(0)
                == (Value::Offset {
                    from: Holder::Argument(1),
                    offset: offset as i64,
                })
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

pub(super) fn locate(
    image: &Image,
    folder: usize,
    field: usize,
    guild: usize,
    offset: usize,
    name: usize,
) -> Result<Builder, String> {
    let markers: Vec<_> = image
        .find(b"folder-items")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|&site| image.function_start(site) == Some(folder))
        .collect();
    let [marker] = markers[..] else {
        return Err("no unique folder-items group".into());
    };
    let (site, collect) = collector(image, folder, field, marker).ok_or("no verified folder iterator")?;
    if !builds_tiles(image, collect, guild) {
        return Err("unverified RailFolderTileView builder".into());
    }
    let copy = div_copy(image, name).ok_or("unknown rail Div transfer")?;
    let (_, end) = image.function_bounds(folder).ok_or("missing folder body")?;
    let mut matches = Vec::new();
    flow::walk::<()>(image, folder, end, |op, state| {
        if op.at > marker
            && let Op::Call(Target::Direct(target)) = op.op
            && (0..3).all(|i| matches!(state.argument(i), Value::Stack(_)))
            && takes_elements(image, target, offset, copy)
        {
            matches.push(target);
        }
        ControlFlow::Continue(())
    });
    let [children] = matches[..] else {
        return Err("unverified Div::children".into());
    };
    arguments::forwards(image, children, 3).map_err(|error| error.describe("folder children"))?;
    Ok(Builder {
        site,
        collect,
        children,
    })
}

impl Builder {
    pub(super) fn install(&self, image: &Image) -> Result<(), String> {
        hook::replace_direct_call(image, self.site, self.collect, primary as *const () as usize, || Ok(()))
    }

    fn collector(&self) -> Collect {
        // SAFETY: the verified folder-items collector borrows Iter and
        // initializes the owned native Vec at the output pointer.
        unsafe { std::mem::transmute(self.collect) }
    }

    pub(super) unsafe fn append(&self, mut lane: Div, rail: usize, cx: usize, folder: u64, members: &[usize]) -> Div {
        let range = members.as_ptr_range();
        let iter = Iter {
            begin: range.start,
            end: range.end,
            rail,
            folder: &folder,
            settled: &1,
            cx,
        };
        let mut tiles = std::mem::MaybeUninit::<Elements>::uninit();
        let mut out = std::mem::MaybeUninit::<Div>::uninit();
        // SAFETY: members borrows the live rail's Arcs for this call. The
        // collector resolves retained tile views by guild and folder ID.
        // Phoenix owns the vector allocation and consumes it exactly once.
        unsafe {
            let append: Children = std::mem::transmute(self.children);
            self.collector()(tiles.as_mut_ptr(), &iter);
            append(out.as_mut_ptr(), &mut lane, tiles.as_mut_ptr());
            out.assume_init()
        }
    }
}

extern "C-unwind" fn primary(out: *mut Elements, iter: *const Iter) -> *mut Elements {
    let collect = LAYOUT.get().unwrap().members.collector();
    let view = super::PRIMARY.get();
    // SAFETY: this call is installed only on the verified folder iterator.
    unsafe { collect_primary(out, iter, collect, view) }
}

unsafe fn collect_primary(out: *mut Elements, iter: *const Iter, collect: Collect, view: u64) -> *mut Elements {
    if view == 0 {
        return collect(out, iter);
    }
    // An already-open primary folder can still request rows while its
    // animation settles. Never mount a retained guild view in both columns.
    // SAFETY: collector() verified the six borrowed iterator fields.
    let iter = unsafe { &*iter };
    if super::compact(view, unsafe { iter.folder.read() }) {
        return collect(
            out,
            &Iter {
                end: iter.begin,
                ..*iter
            },
        );
    }
    collect(out, iter)
}

#[cfg(test)]
mod tests {
    use super::super::{MOUNTED, Mounted, state};
    use super::*;

    #[test]
    fn folder_sidebar_suppresses_only_the_projected_primary_during_collapse() {
        extern "C-unwind" fn observe(out: *mut Elements, iter: *const Iter) -> *mut Elements {
            // SAFETY: the mock receives the live iterator from the closure below.
            unsafe {
                let row = &*iter;
                out.write([row.begin as usize, row.end as usize, *row.settled as usize]);
            }
            out
        }

        let id = (-5i64) as u64;
        let previous = MOUNTED.replace(Mounted {
            view: 17,
            account: state::account_generation(),
            rows: vec![id],
        });
        let members = [2usize, 3];
        let range = members.as_ptr_range();
        let collect = |view, folder| {
            let input = Iter {
                begin: range.start,
                end: range.end,
                rail: 0,
                folder: &folder,
                settled: &0,
                cx: 0,
            };
            let mut result = [0; 3];
            // SAFETY: the mock never retains the input or output pointer.
            unsafe { collect_primary(&mut result, &input, observe, view) };
            assert_eq!(input.end, range.end);
            result
        };
        let both = [range.start as usize, range.end as usize, 0];
        assert_eq!(collect(0, id), both);
        assert_eq!(collect(19, id), both);
        assert_eq!(collect(17, 5), both);
        assert_eq!(collect(17, id), [range.start as usize, range.start as usize, 0]);
        MOUNTED.replace(Mounted::default());
        assert_eq!(collect(17, id), both);
        MOUNTED.replace(previous);
    }
}
