//! Anonymous mappings: guest stacks, the stub page, test images.

use crate::os::{pages_free, pages_new, pages_protect};

pub const PROT_READ: i32 = 1;
pub const PROT_WRITE: i32 = 2;
pub const PROT_EXEC: i32 = 4;

/// An owned anonymous mapping, unmapped on drop.
///
/// Never mapped executable: dynarmic only reads guest code, so a stray host jump
/// into it faults instead of running arm64 bytes as x86.
pub struct Mapping {
    ptr: *mut u8,
    len: usize,
    /// Inaccessible bytes below `ptr` that belong to the mapping too.
    guard: usize,
}

// SAFETY: a Mapping is plain memory with no thread affinity; who may write
// it when is the owner's concern, exactly as for a Vec's buffer.
unsafe impl Send for Mapping {}
// SAFETY: as above.
unsafe impl Sync for Mapping {}

impl Mapping {
    /// Zeroed, readable and writable, committed lazily by the kernel.
    pub fn new(len: usize) -> Mapping {
        let len = (len + 0xfff) & !0xfff;
        let ptr = pages_new(len).unwrap_or_else(|| panic!("mapping {len} bytes failed"));
        Mapping { ptr, len, guard: 0 }
    }

    /// A guest thread's stack: `len` usable bytes above a 64 KiB guard, as bionic
    /// places one, so an overflow faults at once. `addr()` and `len()` describe the
    /// usable part.
    pub fn stack(len: usize) -> Mapping {
        const GUARD: usize = 64 << 10;
        let len = (len + 0xfff) & !0xfff;
        let whole = Mapping::new(len + GUARD);
        // SAFETY: the first GUARD bytes are this mapping's own.
        let ok = unsafe { pages_protect(whole.ptr, GUARD, 0) };
        assert!(ok, "protecting a guard page failed");
        let ptr = whole.ptr;
        std::mem::forget(whole);
        // SAFETY: GUARD < the mapping's length.
        Mapping { ptr: unsafe { ptr.add(GUARD) }, len, guard: GUARD }
    }

    /// A mapping holding `bytes` at its start, followed by `extra` zero bytes
    /// (a flat image's `.bss` is not in the file).
    pub fn with_contents(bytes: &[u8], extra: usize) -> Mapping {
        let m = Mapping::new(bytes.len() + extra);
        // SAFETY: the mapping is at least bytes.len() long and freshly ours.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), m.ptr, bytes.len()) };
        m
    }

    pub fn addr(&self) -> u64 {
        self.ptr as u64
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn protect(&self, prot: i32) {
        // SAFETY: the whole range is this mapping's own.
        let ok = unsafe { pages_protect(self.ptr, self.len, prot) };
        assert!(ok, "changing page protection failed");
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly what `new` or `stack` mapped.
        unsafe { pages_free(self.ptr.sub(self.guard), self.len + self.guard) };
    }
}
