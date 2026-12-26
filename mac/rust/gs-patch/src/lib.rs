// SPDX-License-Identifier: GPL-3.0-or-later
//! macOS x86-64 code reaches its per-thread slots through `%gs`. On Windows
//! `%gs` is the thread's TEB and the base cannot be replaced, so the slot
//! accesses are rewritten to point at TEB TLS slots instead.

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

/// Offset of `TlsSlots[0]` in the 64-bit TEB.
pub const TEB_TLS_SLOTS: u32 = 0x1480;
/// Number of TLS slots stored inline in the TEB.
pub const TEB_TLS_SLOT_COUNT: u32 = 64;

/// How a `%gs` access names its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Form {
    /// `gs:[disp32]`: rewritable in place, each displacement on its own.
    Absolute,
    /// `gs:[index*scale+disp32]`: rewritable in place if the slots stay contiguous.
    Indexed,
    /// `gs:[base...]`: no room for the new displacement; needs a trampoline.
    Based,
}

#[derive(Debug, Clone, Copy)]
pub struct GsAccess {
    /// Offset of the instruction in the scanned buffer.
    pub offset: usize,
    pub length: usize,
    pub form: Form,
    pub displacement: u64,
    /// Offset in the buffer of the 4-byte displacement, when there is one.
    pub disp32_at: Option<usize>,
    /// A plain load or store, the shape compilers emit for thread slots.
    pub is_mov: bool,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub accesses: Vec<GsAccess>,
    /// Offsets of `syscall`, `sysenter` and `int 0x80`.
    pub syscalls: Vec<usize>,
    /// Instructions that read or write the segment bases themselves.
    pub segment_base_writes: usize,
    pub instructions: usize,
    pub invalid: usize,
}

/// Linear sweep over a code section.
pub fn scan(code: &[u8]) -> Scan {
    let mut out = Scan::default();
    let mut decoder = Decoder::new(64, code, DecoderOptions::NONE);
    let mut insn = Instruction::default();
    while decoder.can_decode() {
        decoder.decode_out(&mut insn);
        if insn.is_invalid() {
            out.invalid += 1;
            continue;
        }
        out.instructions += 1;
        let offset = insn.ip() as usize;
        match insn.code() {
            Code::Syscall | Code::Sysenter => out.syscalls.push(offset),
            Code::Int_imm8 if insn.immediate8() == 0x80 => out.syscalls.push(offset),
            Code::Wrgsbase_r32 | Code::Wrgsbase_r64 | Code::Swapgs => out.segment_base_writes += 1,
            _ => {}
        }
        if insn.segment_prefix() != Register::GS
            || !(0..insn.op_count()).any(|i| insn.op_kind(i) == OpKind::Memory)
        {
            continue;
        }
        let form = if insn.memory_base() != Register::None {
            Form::Based
        } else if insn.memory_index() != Register::None {
            Form::Indexed
        } else {
            Form::Absolute
        };
        let offsets = decoder.get_constant_offsets(&insn);
        let disp32_at = (offsets.has_displacement() && offsets.displacement_size() == 4)
            .then(|| offset + offsets.displacement_offset());
        out.accesses.push(GsAccess {
            offset,
            length: insn.len(),
            form,
            displacement: insn.memory_displacement64(),
            disp32_at,
            is_mov: insn.mnemonic() == Mnemonic::Mov,
        });
    }
    out
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Patched {
    pub rewritten: usize,
    /// Offsets of accesses left as they were.
    pub skipped: Vec<usize>,
}

/// Rewrites every in-place-patchable access. `map` takes the Darwin byte
/// offset from `%gs` and returns the TEB byte offset, or `None` to leave it.
/// An indexed access is only rewritten when `map(displacement)` is given; the
/// caller guarantees that the slots the index can reach are contiguous.
pub fn patch(code: &mut [u8], mut map: impl FnMut(u64) -> Option<u32>) -> Patched {
    let mut out = Patched::default();
    for access in scan(code).accesses {
        let target = match (access.form, access.disp32_at) {
            (Form::Absolute | Form::Indexed, Some(at)) => map(access.displacement).map(|to| (at, to)),
            _ => None,
        };
        match target {
            Some((at, to)) => {
                code[at..at + 4].copy_from_slice(&to.to_le_bytes());
                out.rewritten += 1;
            }
            None => out.skipped.push(access.offset),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // mov rax, gs:[0]; mov gs:[0x10], rsi; mov rax, gs:[rdi*8]; mov rax, gs:[rax]; syscall; ret
    const CODE: &[u8] = &[
        0x65, 0x48, 0x8b, 0x04, 0x25, 0x00, 0x00, 0x00, 0x00, //
        0x65, 0x48, 0x89, 0x34, 0x25, 0x10, 0x00, 0x00, 0x00, //
        0x65, 0x48, 0x8b, 0x04, 0xfd, 0x00, 0x00, 0x00, 0x00, //
        0x65, 0x48, 0x8b, 0x00, //
        0x0f, 0x05, 0xc3,
    ];

    #[test]
    fn classifies_each_form() {
        let found = scan(CODE);
        let forms: Vec<Form> = found.accesses.iter().map(|a| a.form).collect();
        assert_eq!(forms, [Form::Absolute, Form::Absolute, Form::Indexed, Form::Based]);
        assert_eq!(found.accesses[1].displacement, 0x10);
        assert_eq!(found.syscalls, [31]);
    }

    #[test]
    fn rewrites_displacements_in_place() {
        let mut code = CODE.to_vec();
        let result = patch(&mut code, |d| Some(TEB_TLS_SLOTS + d as u32));
        assert_eq!(result, Patched { rewritten: 3, skipped: vec![27] });
        let after = scan(&code);
        assert_eq!(after.accesses[0].displacement, 0x1480);
        assert_eq!(after.accesses[1].displacement, 0x1490);
        assert_eq!(after.accesses[2].displacement, 0x1480);
        assert_eq!(code.len(), CODE.len());
    }
}
