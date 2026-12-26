//! `pthread_mutex_lock` and `pthread_mutex_unlock` as guest code, for an
//! ordinary mutex that nobody else wants.
//!
//! The engine locks and unlocks millions of times a second across its threads,
//! and through a stub each is a translator exit and a host dispatch around one
//! compare-and-swap. So that swap is done here, and anything else (a mutex of
//! another kind, one that is held, one somebody sleeps on) goes to the host's
//! stub. Nothing the engine executes is changed.
//!
//! The words are whatever the host's stubs keep; these must agree with them:
//! the kind in the top bits of the first half-word, and at byte 4 the state,
//! 0 free, 1 held, 2 held with a sleeper.
//!
//! ```text
//! lock:                                unlock:
//!     ldrh  w1, [x0]                       ldrh  w1, [x0]
//!     tst   w1, #0xc000                    tst   w1, #0xc000
//!     b.ne  2f                             b.ne  2f
//!     add   x1, x0, #4                     add   x1, x0, #4
//!     mov   w2, #1                     1:  ldxr  w3, [x1]
//! 1:  ldaxr w3, [x1]                       cmp   w3, #1
//!     cbnz  w3, 2f                         b.ne  2f
//!     stxr  w4, w2, [x1]                   stlxr w4, wzr, [x1]
//!     cbnz  w4, 1b                         cbnz  w4, 1b
//!     mov   w0, #0                         mov   w0, #0
//!     ret                                  ret
//! 2:  ldr   x16, 3f                    2:  ldr   x16, 3f
//!     br    x16                            br    x16
//!     nop                                  nop
//! 3:  .quad host_stub                  3:  .quad host_stub
//! ```

use crate::jit::Runtime;

const LOCK: [u32; 16] = [
    0x79400001, 0x7212043f, 0x54000121, 0x91001001, 0x52800022, 0x885ffc23, 0x350000a3, 0x88047c22, 0x35ffffa4,
    0x52800000, 0xd65f03c0, 0x58000070, 0xd61f0200, 0xd503201f, 0, 0,
];
const UNLOCK: [u32; 16] = [
    0x79400001, 0x7212043f, 0x54000121, 0x91001001, 0x885f7c23, 0x7100047f, 0x540000a1, 0x8804fc3f, 0x35ffff84,
    0x52800000, 0xd65f03c0, 0x58000070, 0xd61f0200, 0xd503201f, 0, 0,
];
const LITERAL: usize = 14;

impl Runtime {
    /// The guest code that stands in front of `host_stub` for `name`, if it is
    /// one of the two.
    pub fn lock_function(&self, name: &str, host_stub: u64) -> Option<u64> {
        let code = match name {
            "pthread_mutex_lock" => &LOCK,
            "pthread_mutex_unlock" => &UNLOCK,
            _ => return None,
        };
        let mut words = *code;
        words[LITERAL] = host_stub as u32;
        words[LITERAL + 1] = (host_stub >> 32) as u32;
        Some(self.register_code(name, &words))
    }
}
