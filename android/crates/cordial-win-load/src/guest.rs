//! Guest memory helpers, the loader, and the table of imports.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use cordial_guest::{Call, Fault, Handler, Runtime};
use cordial_win::elf::{self, Image, LoadError};

/// # Safety
/// `p` must be a guest C string, or null.
pub unsafe fn cstr<'a>(p: u64) -> &'a [u8] {
    if p == 0 {
        return b"";
    }
    // SAFETY: the caller's.
    unsafe { std::ffi::CStr::from_ptr(p as *const std::ffi::c_char) }.to_bytes()
}

pub fn text(p: u64) -> String {
    // SAFETY: only ever a guest string argument.
    String::from_utf8_lossy(unsafe { cstr(p) }).into_owned()
}

/// # Safety
/// `p` must be writable guest memory of at least `bytes.len()` bytes.
pub unsafe fn put(p: u64, bytes: &[u8]) {
    // SAFETY: the caller's.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len()) }
}

/// # Safety
/// `p` must be writable and valid for `T`.
pub unsafe fn write<T>(p: u64, v: T) {
    // SAFETY: the caller's.
    unsafe { (p as *mut T).write_unaligned(v) }
}

/// # Safety
/// `p` must be readable and valid for `T`.
pub unsafe fn read<T>(p: u64) -> T {
    // SAFETY: the caller's.
    unsafe { (p as *const T).read_unaligned() }
}

/// A zeroed block the guest may keep for the life of the process.
pub fn leak(len: usize) -> u64 {
    Box::leak(vec![0u64; len.div_ceil(8).max(1)].into_boxed_slice()).as_mut_ptr() as u64
}

/// A leaked NUL-terminated copy of `s`.
pub fn leak_str(s: &[u8]) -> u64 {
    let p = leak(s.len() + 1);
    // SAFETY: the block is longer than `s` and already zeroed.
    unsafe { put(p, s) };
    p
}

thread_local! {
    static ERRNO: u64 = leak(4);
}

/// The address `__errno()` gives this thread.
pub fn errno_address() -> u64 {
    ERRNO.with(|e| *e)
}

pub fn set_errno(e: i32) {
    // SAFETY: this thread's own block.
    unsafe { write(errno_address(), e) }
}

/// Map and relocate the engine. On Windows it goes in the arena the guest's
/// own `mmap` uses, so the guest can `mprotect` it.
pub fn load(file: &[u8], resolve: &mut dyn FnMut(&str) -> Option<u64>) -> Result<Image, LoadError> {
    #[cfg(windows)]
    {
        cordial_guest::code::with_guest_arena(|arena| elf::load(file, arena, resolve))
    }
    #[cfg(not(windows))]
    {
        let arena = Box::leak(Box::new(cordial_win::mem::Arena::new(1 << 30).map_err(|_| LoadError::Memory)?));
        elf::load(file, arena, resolve)
    }
}

pub fn handler(f: impl Fn(&Call) -> Result<(), Fault> + Send + Sync + 'static) -> Handler {
    Box::new(f)
}

/// What the engine's imports resolve to, made as they are asked for.
pub struct Table {
    rt: Arc<Runtime>,
    canary: u64,
    names: HashMap<String, u64>,
    keys: Option<(u64, u64)>,
}

/// What `dlsym` can find: the imports answered so far, then the engine's own
/// exports.
pub static SYMBOLS: std::sync::Mutex<BTreeMap<String, u64>> = std::sync::Mutex::new(BTreeMap::new());

impl Table {
    pub fn new(rt: &Arc<Runtime>, canary: u64) -> Table {
        Table { rt: rt.clone(), canary, names: HashMap::new(), keys: None }
    }

    pub fn set_exports(&self, exports: &BTreeMap<String, u64>) {
        let mut s = SYMBOLS.lock().unwrap();
        for (n, a) in exports {
            s.entry(n.clone()).or_insert(*a);
        }
    }

    pub fn resolve(&mut self, name: &str) -> u64 {
        if let Some(&a) = self.names.get(name) {
            return a;
        }
        let a = self.make(name);
        self.names.insert(name.to_owned(), a);
        SYMBOLS.lock().unwrap().insert(name.to_owned(), a);
        a
    }

    fn make(&mut self, name: &str) -> u64 {
        if let Some(a) = crate::data::address(name, self.canary) {
            return a;
        }
        if matches!(name, "pthread_getspecific" | "pthread_setspecific") {
            let rt = &self.rt;
            let (get, set) = *self.keys.get_or_insert_with(|| rt.key_functions());
            return if name == "pthread_getspecific" { get } else { set };
        }
        let found = crate::libc::find(name).or_else(|| crate::stdio::find(name)).or_else(|| crate::pthread::find(name));
        let h = found.unwrap_or_else(|| {
            println!("missing import: {name}");
            let n = name.to_owned();
            handler(move |_| Err(Fault::Unsupported { thunk: n.clone(), why: "not written for this host yet".into() }))
        });
        let stub = self.rt.register(name, h);
        // The hot ones as guest code, falling back to the stub (upstream M7).
        if let Some(a) = self.rt.text_function(name) {
            return a;
        }
        if cordial_guest::STRING_FUNCTIONS.contains(&name) {
            if let Some(a) = self.rt.string_function(name, stub) {
                return a;
            }
        }
        if let Some(a) = self.rt.lock_function(name, stub) {
            return a;
        }
        if name == "clock_gettime" {
            return self.rt.clock_function(stub);
        }
        stub
    }
}
