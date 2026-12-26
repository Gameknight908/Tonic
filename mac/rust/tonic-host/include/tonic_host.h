// SPDX-License-Identifier: GPL-3.0-or-later
// tonic-host functions that are not POSIX (src/slots.rs).
#pragma once

#include <stddef.h>
#include <stdint.h>

extern "C" {
struct TonicSlotRewrite {
    size_t rewritten;
    size_t unsupported;
};
TonicSlotRewrite tonic_rewrite_thread_slots(uint8_t* code, size_t length);
void tonic_set_thread_id(uintptr_t value);
// src/report.rs: where a run got to, for the log when it stops.
void tonic_note_image(const char* name, uint64_t base);
void tonic_progress(const char* image, uint64_t index, uint64_t count);
void tonic_report_progress();
// src/thunk.rs
const void* tonic_sysv_entry(const void* function, const void* adapter);
// Sleeps while *word holds `expected`, at most `nanoseconds` (forever when
// negative). False when the time ran out.
bool tonic_futex_wait(const void* word, uint32_t expected, long long nanoseconds);
void tonic_futex_wake(const void* word, int count);
// The TEB offset the stub leaves the function at; set by the first entry.
extern uint32_t tonic_adapter_offset;
const void* tonic_variadic_stub();
}
