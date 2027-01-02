use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use iced_x86::{Decoder, DecoderOptions, Instruction, OpKind};

use crate::utils::flow::{self, Holder, Value};
use crate::utils::image::{Arm64Jumps, Arm64Rule, Callees, Follow, Image, Own, Slots};
use crate::utils::ops::{self, Op, Target};

pub(crate) fn forwards_to(image: &Image, target: usize, expected: usize) -> bool {
    std::iter::successors(Some(target), |&at| match ops::code(image, at, at + 16).first()?.op {
        Op::Jump(Target::Direct(next)) => Some(next),
        Op::Jump(Target::Slot(slot)) => image.slot(slot, Slots::InCode),
        _ => None,
    })
    .take(3)
    .any(|at| at == expected)
}

pub(super) const BL_CALLS: Callees = Callees {
    arm64: Arm64Rule {
        jumps: Arm64Jumps::Skipped,
        ..Callees::CALLS.arm64
    },
    ..Callees::CALLS
};

pub(super) const OUTSIDE_CALLS: Callees = Callees {
    own: Own::Dropped(Follow::Nothing),
    ..Callees::CALLS
};

pub(super) const OUTSIDE_DIRECT_AND_SLOT_CALLS: Callees = Callees {
    own: Own::Dropped(Follow::Nothing),
    ..Callees::DIRECT_AND_SLOT_CALLS
};

pub const FEW_CALLERS_SITES_MAX: u32 = 1024;

pub(super) fn read_u32(image: &Image, addr: usize) -> Option<u32> {
    Some(u32::from_le_bytes(image.read(addr, 4)?.try_into().ok()?))
}

pub(crate) fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

pub(super) fn x86_code(image: &Image, start: usize, end: usize) -> Vec<Instruction> {
    let Some(bytes) = end.checked_sub(start).and_then(|len| image.read(start, len)) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

/// An attach-local lookup shared by the two leyline click users. Keep the full set of callers
/// when the primary field is ambiguous so the permissions locator can try its own proof.
pub(crate) struct BoxPool<'a> {
    pub(super) image: &'a Image,
    click: OnceCell<Option<BoxPoolClick>>,
}

pub(super) struct BoxPoolClick {
    pub(super) make_mut: usize,
    pub(super) callers: Vec<usize>,
    pub(super) field: Result<usize, Vec<(usize, usize)>>,
}

impl<'a> BoxPool<'a> {
    pub(crate) fn new(image: &'a Image) -> Self {
        Self {
            image,
            click: OnceCell::new(),
        }
    }

    pub(super) fn click(&self) -> Option<&BoxPoolClick> {
        self.click
            .get_or_init(|| {
                let (make_mut, callers) = self
                    .image
                    .functions_at_column(b"leyline/src/box_pool.rs", 47)
                    .into_iter()
                    .map(|(start, _)| (start, self.image.callers(start)))
                    .max_by_key(|(start, callers)| (callers.len(), *start))?;
                let field = box_pool_click_field(self.image, make_mut, &callers);
                Some(BoxPoolClick {
                    make_mut,
                    callers,
                    field,
                })
            })
            .as_ref()
    }
}

const CLICK_WINDOW: usize = 0x60;

struct ClickSite {
    at: usize,
    mutable: Option<usize>,
    field: Option<i64>,
    matched: bool,
}

impl ClickSite {
    fn visit(&mut self, arm64: bool, make_mut: usize, insn: &ops::Insn, state: &flow::State) {
        match insn.op {
            Op::Call(Target::Direct(callee)) if arm64 && state.argument(0) == Value::Returned(Some(make_mut)) => {
                self.mutable = Some(callee);
            }
            Op::Load {
                pair: None, mem, size, ..
            } if self.field.is_none() => {
                if let Value::Loaded {
                    from: Holder::Returned(Some(callee)),
                    offset,
                    ..
                } = state.load(mem, 0, size)
                    && Some(callee) == self.mutable
                {
                    self.field = Some(offset);
                }
            }
            Op::Store { src, mem, size: 8, .. }
                if self.field.is_some_and(|field| field > 0 && mem.accessed() == field + 8)
                    && (arm64 || matches!(state.operand(src), Value::Address(_))) =>
            {
                self.matched = true;
            }
            _ => {}
        }
    }
}

fn box_pool_click_field(image: &Image, make_mut: usize, callers: &[usize]) -> Result<usize, Vec<(usize, usize)>> {
    let mut groups: BTreeMap<usize, Vec<ClickSite>> = BTreeMap::new();
    for &at in callers {
        // Linux may load the vtable before make_mut. ARM64 starts each proof at its own call.
        let start = if image.arm64 {
            at
        } else {
            image.function_start(at).unwrap_or(at)
        };
        if image.read(start, at - start + CLICK_WINDOW).is_some() {
            groups.entry(start).or_default().push(ClickSite {
                at,
                mutable: (!image.arm64).then_some(make_mut),
                field: None,
                matched: false,
            });
        }
    }
    let mut fields: HashMap<usize, usize> = HashMap::new();
    for (start, mut sites) in groups {
        // Walk a shared prefix once. Even overlapping windows must keep independent first loads,
        // full instructions within their own bounds, and at most one vote per call.
        sites.sort_unstable_by_key(|site| site.at);
        let end = sites.last().unwrap().at + CLICK_WINDOW;
        let mut first = 0;
        flow::walk::<()>(image, start, end, |insn, state| {
            while first < sites.len() && (sites[first].matched || sites[first].at + CLICK_WINDOW < insn.next()) {
                first += 1;
            }
            if first == sites.len() {
                return ControlFlow::Break(());
            }
            for site in &mut sites[first..] {
                if site.at > insn.at {
                    break;
                }
                if !site.matched {
                    site.visit(image.arm64, make_mut, insn, state);
                }
            }
            ControlFlow::Continue(())
        });
        for site in sites {
            if let Some(field) = site.field.filter(|_| site.matched) {
                *fields.entry(field as usize).or_default() += 1;
            }
        }
    }
    let mut counted: Vec<(usize, usize)> = fields.into_iter().map(|(field, count)| (count, field)).collect();
    counted.sort_unstable();
    match counted[..] {
        [.., (second, _), (first, field)] if first > 2 * second => Ok(field),
        [(first, field)] if first > 2 => Ok(field),
        _ => Err(counted),
    }
}

/// Follow up to 3 unconditional tail-jump thunks.
pub(crate) fn follow_tail_branches(image: &Image, mut func: usize) -> usize {
    for _ in 0..3 {
        let Some((start, end)) = image.function_bounds(func) else {
            break;
        };
        // Only follow pure thunk functions (very small body ending in a jump).
        match last_external_b(image, func) {
            Some(next) if end - start <= 0x20 => func = next,
            _ => break,
        }
    }
    func
}

pub(super) fn x86_body(image: &Image, func: usize) -> Option<((usize, usize), Vec<Instruction>)> {
    let (start, end) = image.function_bounds(func)?;
    Some(((start, end), x86_code(image, start, end)))
}

pub(super) fn x86_has_immediate(ins: &Instruction, value: u64) -> bool {
    (0..ins.op_count()).any(|op| {
        matches!(
            ins.op_kind(op),
            OpKind::Immediate8
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64
        ) && ins.immediate(op) == value
    })
}

pub(super) fn x86_entry(image: &Image, target: usize, arguments: usize) -> Result<usize, String> {
    if !image.arm64 {
        crate::utils::arguments::forwards(image, target, arguments)
            .map_err(|refusal| refusal.describe("hook target"))?;
    }
    Ok(target)
}

pub(super) const FMOV_S0_1_0: u32 = 0x1e2e_1000;

pub(super) fn caller_functions(image: &Image, func: usize) -> BTreeSet<usize> {
    let mut out = BTreeSet::new();
    for site in image.callers(func) {
        if let Some(caller) = image.function_start(site)
            && caller != func
        {
            out.insert(caller);
        }
    }
    for slot in image.pointer_refs(func) {
        for delta in [0usize, 8, 16, 24, 32] {
            let Some(vtable) = slot.checked_sub(delta) else {
                continue;
            };
            for site in image.lea_refs(vtable) {
                if let Some(caller) = image.function_start(site)
                    && caller != func
                {
                    out.insert(caller);
                }
            }
        }
    }
    out
}

pub(super) fn unique_caller_of(image: &Image, func: usize, label: &str) -> Result<usize, String> {
    let mut callers: Vec<usize> = image
        .call_refs(func)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [only] => Ok(only),
        _ => Err(format!("{label} not unique ({} matches)", callers.len())),
    }
}

pub(super) fn unique_caller(image: &Image, func: usize, label: &str) -> Result<usize, String> {
    if image.arm64 || !image.call_refs(func).is_empty() {
        return unique_caller_of(image, func, label);
    }
    let callers: BTreeSet<usize> = image
        .callers(func)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    match callers.into_iter().collect::<Vec<_>>()[..] {
        [only] => Ok(only),
        ref all => Err(format!("{label} not unique ({} matches)", all.len())),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LivePatchTarget {
    pub site: usize,
    pub orig_word: u32,
    pub enabled_word: u32,
}

pub(super) fn external_callees_of(image: &Image, func: usize) -> Vec<usize> {
    let mut out = image.callees(func, Callees::OUTSIDE_DIRECT);
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn last_external_b(image: &Image, func: usize) -> Option<usize> {
    let (s, e) = image.function_bounds(func)?;
    ops::code(image, s, e).into_iter().rev().find_map(|insn| match insn.op {
        Op::Jump(Target::Direct(target)) if !(s..e).contains(&target) => Some(target),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // A single x64 function with one shared vtable load before multiple make_mut calls.
    fn click_fields(calls: &[(usize, u8)], stores: &[(usize, u8)]) -> Result<usize, Vec<(usize, usize)>> {
        const FUNCTION: usize = 0x180;
        const MAKE_MUT: usize = 0x300;
        let mut code = [0u8; 0x380];
        code[..2].copy_from_slice(b"MZ");
        code[0x3c] = 0x40;
        code[0x40..0x44].copy_from_slice(b"PE\0\0");
        // PE exception directory with one RUNTIME_FUNCTION entry.
        code[0xe0..0xe4].copy_from_slice(&0x100u32.to_le_bytes());
        code[0xe4] = 12;
        code[0x100..0x104].copy_from_slice(&(FUNCTION as u32).to_le_bytes());
        code[0x104..0x108].copy_from_slice(&(MAKE_MUT as u32).to_le_bytes());
        code[FUNCTION..MAKE_MUT].fill(0x90);
        // ASM: lea rbx,[rip]
        code[FUNCTION..FUNCTION + 7].copy_from_slice(&[0x48, 0x8d, 0x1d, 0, 0, 0, 0]);
        for &(offset, field) in calls {
            let at = FUNCTION + offset;
            // ASM: call make_mut, mov rcx,[rax+field]
            code[at] = 0xe8;
            code[at + 1..at + 5].copy_from_slice(&((MAKE_MUT - at - 5) as i32).to_le_bytes());
            code[at + 5..at + 9].copy_from_slice(&[0x48, 0x8b, 0x48, field]);
        }
        for &(offset, field) in stores {
            let at = FUNCTION + offset;
            // ASM: mov [rax+field+8],rbx
            code[at..at + 4].copy_from_slice(&[0x48, 0x89, 0x58, field + 8]);
        }
        let image = Image::loaded(code.as_ptr() as usize, code.len());
        let sites = calls
            .iter()
            .map(|&(at, _)| image.base + FUNCTION + at)
            .collect::<Vec<_>>();
        box_pool_click_field(&image, image.base + MAKE_MUT, &sites)
    }

    #[test]
    fn box_pool_overlapping_calls_keep_independent_loads_and_one_vote_per_site() {
        let calls = [(40, 32), (10, 16)];
        let stores = [(52, 16), (56, 32), (60, 16), (64, 16)];
        assert_eq!(click_fields(&calls, &stores), Err(vec![(1, 16), (1, 32)]));
        let calls = [(40, 32), (10, 16), (20, 16), (30, 16)];
        assert_eq!(click_fields(&calls, &stores), Ok(16));
        assert_eq!(click_fields(&calls, &[(52, 48)]), Err(vec![]));
    }

    #[test]
    fn box_pool_counts_only_complete_stores_in_each_calls_own_window() {
        let calls = [(10, 16), (25, 16)];
        let end = 10 + CLICK_WINDOW;
        assert_eq!(click_fields(&calls, &[(end - 4, 16)]), Err(vec![(2, 16)]));
        assert_eq!(click_fields(&calls, &[(end - 3, 16)]), Err(vec![(1, 16)]));
        assert_eq!(click_fields(&calls, &[(end, 16)]), Err(vec![(1, 16)]));
    }
}
