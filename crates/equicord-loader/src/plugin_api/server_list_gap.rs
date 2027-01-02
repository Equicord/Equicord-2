//! The folder-items group computes its gap twice: once for animated height
//! and once for the final Div. Read the same live density and scale tokens.

use super::{Image, arguments, folders};
use iced_x86::{Instruction, Mnemonic, Register};

pub(super) struct Gap {
    pub(super) density: usize,
    pub(super) scale: usize,
    key: usize,
    scale_key: usize,
    values: [f32; 3],
}

fn token(input: &Instruction, call: &Instruction) -> Option<(usize, usize)> {
    (input.mnemonic() == Mnemonic::Lea
        && input.op0_register() == Register::RCX
        && input.is_ip_rel_memory_operand()
        && call.is_call_near())
    .then(|| {
        (
            call.near_branch_target() as usize,
            input.ip_rel_memory_address() as usize,
        )
    })
}

impl Gap {
    pub(super) fn locate(image: &Image, folder: usize, collect: usize, children: usize) -> Option<Self> {
        let body = folders::code(image, folder)?;
        let start = body.iter().position(|op| op.ip() as usize == collect)?;
        let end = body
            .iter()
            .position(|op| op.is_call_near() && op.near_branch_target() as usize == children)?;
        let ops: Vec<_> = body
            .get(start..end)?
            .iter()
            .copied()
            .filter(|op| op.mnemonic() != Mnemonic::Nop)
            .collect();
        // The last indexed float lookup feeds the multiply in the gap
        // builder. Its table must also supply the preceding height formula.
        let [call_key, getter, index, load, _, factor_key, factor, _] = ops.windows(8).rfind(|ops| {
            ops[3].mnemonic() == Mnemonic::Movss
                && ops[3].memory_index() == Register::RAX
                && ops[3].memory_index_scale() == size_of::<f32>() as u32
                && ops[7].mnemonic() == Mnemonic::Mulss
                && ops[7].op0_register() == ops[3].op0_register()
                && ops[7].op1_register() == Register::XMM0
        })?
        else {
            return None;
        };
        if index.mnemonic() != Mnemonic::Movzx
            || index.op0_register() != Register::EAX
            || index.op1_register() != Register::AL
        {
            return None;
        }
        let (density, key) = token(call_key, getter)?;
        let (scale, scale_key) = token(factor_key, factor)?;
        if density == scale {
            return None;
        }
        arguments::forwards(image, density, 1).ok()?;
        arguments::forwards(image, scale, 1).ok()?;
        let [table, _] = ops.windows(2).find(|pair| {
            pair[0].mnemonic() == Mnemonic::Lea
                && pair[0].is_ip_rel_memory_operand()
                && pair[0].op0_register() == load.memory_base()
                && pair[1].mnemonic() == Mnemonic::Movss
                && pair[1].memory_base() == load.memory_base()
                && pair[1].memory_index() == load.memory_index()
                && pair[1].memory_index_scale() == load.memory_index_scale()
                && pair[1].ip() < getter.ip()
        })?
        else {
            return None;
        };
        if !ops
            .windows(2)
            .any(|pair| pair[1].ip() < table.ip() && token(&pair[0], &pair[1]) == Some((density, key)))
        {
            return None;
        }
        let mut values = [0.0; 3];
        for (i, value) in values.iter_mut().enumerate() {
            let address = table.ip_rel_memory_address() as usize + i * size_of::<f32>();
            *value = f32::from_bits(image.read_uint(address, 4)? as u32);
            if !value.is_finite() || *value <= 0.0 {
                return None;
            }
        }
        (values[0] < values[1] && values[1] < values[2]).then_some(Self {
            density,
            scale,
            key,
            scale_key,
            values,
        })
    }

    pub(super) fn current(&self) -> Option<f32> {
        // SAFETY: both are one-argument theme getters called with their
        // corresponding static token inside the same rail rendering scope.
        let density: extern "C-unwind" fn(usize) -> u8 = unsafe { std::mem::transmute(self.density) };
        let scale: extern "C-unwind" fn(usize) -> f32 = unsafe { std::mem::transmute(self.scale) };
        let gap = self.values.get(density(self.key) as usize)? * scale(self.scale_key);
        (gap.is_finite() && gap > 0.0).then_some(gap)
    }
}
