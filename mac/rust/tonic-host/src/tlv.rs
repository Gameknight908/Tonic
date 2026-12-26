// SPDX-License-Identifier: GPL-3.0-or-later
//! The thunk behind Mac `__thread_vars` descriptors. Darwin's contract: only
//! `rax`, `rdi` and flags may change, so the registers the C++ resolver
//! (src/loader/thread_locals.cc) may clobber are saved. Seven pushes realign
//! the stack to 16 bytes.

std::arch::global_asm!(
    ".globl nightcap_tlv_get_addr",
    "nightcap_tlv_get_addr:",
    "push rcx",
    "push rdx",
    "push rsi",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "call nightcap_tlv_resolve",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "ret",
);
