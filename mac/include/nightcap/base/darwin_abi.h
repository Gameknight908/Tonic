// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once


#ifdef _WIN32
#include <cstdint>

#include "tonic_host.h"
#endif

// Marks a function that Mac code calls, or a pointer to Mac code. Mac code uses
// the System V calling convention, which Linux shares and Windows does not.
#ifdef _WIN32
#define NIGHTCAP_DARWIN_ABI __attribute__((sysv_abi))
#else
#define NIGHTCAP_DARWIN_ABI
#endif

namespace nightcap {

#ifdef _WIN32
// The compiler moves arguments between the two conventions, structures and all.
// The stub in front of it (rust/tonic-host) says which function to call.
template <typename R, typename... A>
struct SysvAdapter {
    NIGHTCAP_DARWIN_ABI static R call(A... arguments) {
        // Read without a call: argument registers must still be untouched.
        void* target;
        asm volatile("movq %%gs:(%1), %0" : "=r"(target) : "r"(static_cast<std::uint64_t>(tonic_adapter_offset)));
        return reinterpret_cast<R (*)(A...)>(target)(arguments...);
    }
};
#endif

// The address Mac code must call to reach `function`: the function itself on
// Linux, and on Windows a stub that converts the calling convention.
template <typename R, typename... A>
const void* darwin_callable(R (*function)(A...)) {
#ifdef _WIN32
    return tonic_sysv_entry(reinterpret_cast<const void*>(function),
                            reinterpret_cast<const void*>(&SysvAdapter<R, A...>::call));
#else
    return reinterpret_cast<const void*>(function);
#endif
}

// Variadic functions: passed through on Linux. On Windows each needs a
// hand-written entry point; until then a call says so and returns 0.
template <typename R, typename... A>
const void* darwin_callable(R (*function)(A..., ...)) {
#ifdef _WIN32
    (void)function;
    return tonic_variadic_stub();
#else
    return reinterpret_cast<const void*>(function);
#endif
}

#ifdef _WIN32
// Already written for Mac code: nothing to adapt.
template <typename R, typename... A>
const void* darwin_callable(R(NIGHTCAP_DARWIN_ABI* function)(A...)) {
    return reinterpret_cast<const void*>(function);
}
template <typename R, typename... A>
const void* darwin_callable(R(NIGHTCAP_DARWIN_ABI* function)(A..., ...)) {
    return reinterpret_cast<const void*>(function);
}
#endif

}  // namespace nightcap
