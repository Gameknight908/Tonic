// No backtraces here yet: the report that would print one prints none.
#pragma once
static inline int backtrace(void**, int) { return 0; }
static inline void backtrace_symbols_fd(void* const*, int, int) {}
