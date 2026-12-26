// SPDX-License-Identifier: GPL-3.0-or-later
//! The machine code of one entry stub. Kept apart from thunk.rs so it can be
//! tested on any host.

/// Leaves `target` in the TEB slot at `slot_offset` and jumps to `adapter`.
/// Only `rax` changes, which carries no argument of a System V function that is
/// not variadic.
pub fn build(target: u64, adapter: u64, slot_offset: u32) -> Vec<u8> {
    let mut code = vec![0x48, 0xb8]; // mov rax, imm64
    code.extend_from_slice(&target.to_le_bytes());
    code.extend_from_slice(&[0x65, 0x48, 0x89, 0x04, 0x25]); // mov gs:[disp32], rax
    code.extend_from_slice(&slot_offset.to_le_bytes());
    code.extend_from_slice(&[0x48, 0xb8]); // mov rax, imm64
    code.extend_from_slice(&adapter.to_le_bytes());
    code.extend_from_slice(&[0xff, 0xe0]); // jmp rax
    code
}
