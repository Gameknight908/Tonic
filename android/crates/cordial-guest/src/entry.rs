//! Host-to-guest entry points: a host function pointer that runs a guest
//! function (design §3.3), for what the host keeps and later calls as its own,
//! such as a JNI native given to `RegisterNatives`. Each is a 16-byte slot in a
//! page of x86-64 code, built once and never rewritten, which loads its index
//! and jumps to `cg_host_entry_common`; `cg_host_entry_dispatch` then makes the
//! guest call by the entry's type list. No guest byte is involved.

use std::ffi::c_void;
use std::sync::{Arc, OnceLock, RwLock};

use crate::abi::{Ret, Ty};
use crate::jit::{guest_call_args, last_fault_context, Runtime};
use crate::mem::{Mapping, PROT_EXEC, PROT_READ};

/// Slots in the entry page. The engine registers a few hundred natives and
/// exports 526 `Java_*` functions; running out fails the request by name
/// rather than reusing a slot.
const SLOTS: usize = 8192;
const SLOT_BYTES: usize = 16;

extern "C" {
    fn cg_host_entry_common();
    fn cg_host_entry_win64();
}

// The same for a caller using Windows' convention. Arguments are positional
// there, so the four registers are saved both ways. The dispatch below is
// declared `win64`, so the compiler keeps everything a Windows caller expects
// kept (rdi, rsi, xmm6 to xmm15), and this only has to gather the arguments.
std::arch::global_asm!(
    ".globl cg_host_entry_win64",
    "cg_host_entry_win64:",
    "push rbp",
    "mov rbp, rsp",
    // 32 bytes of shadow space, then `Win64Regs`, keeping rsp 16-aligned.
    "sub rsp, 128",
    "mov [rsp + 32], rcx",
    "mov [rsp + 40], rdx",
    "mov [rsp + 48], r8",
    "mov [rsp + 56], r9",
    "movq [rsp + 64], xmm0",
    "movq [rsp + 72], xmm1",
    "movq [rsp + 80], xmm2",
    "movq [rsp + 88], xmm3",
    // The fifth argument: above saved rbp, the return address and the
    // caller's shadow space.
    "lea rax, [rbp + 48]",
    "mov [rsp + 96], rax",
    "mov rcx, r10",
    "lea rdx, [rsp + 32]",
    "call {dispatch}",
    "mov rax, [rsp + 104]",
    "movq xmm0, [rsp + 112]",
    "leave",
    "ret",
    dispatch = sym cg_host_entry_dispatch_win64,
);

/// Maps the `i`th argument's host value to the guest's (the JNIEnv*).
pub type ArgMap = Box<dyn Fn(usize, u64) -> u64 + Send + Sync>;

struct Entry {
    rt: Arc<Runtime>,
    name: String,
    pc: u64,
    args: Vec<Ty>,
    ret: Ret,
    map: Option<ArgMap>,
}

struct Page {
    map: Mapping,
    /// By slot; `None` for a slot skipped to reach one of the other kind.
    entries: RwLock<Vec<Option<Entry>>>,
}

static PAGE: OnceLock<Page> = OnceLock::new();

fn page() -> &'static Page {
    PAGE.get_or_init(|| {
        let map = Mapping::new(SLOT_BYTES + SLOTS * SLOT_BYTES);
        let base = map.addr();
        // SAFETY: the mapping is fresh, writable and large enough; after the
        // mprotect below it is never written again.
        unsafe {
            (base as *mut u64).write(cg_host_entry_common as *const () as u64);
            (base as *mut u64).add(1).write(cg_host_entry_win64 as *const () as u64);
            // Which of the two a slot jumps to is filled in as it is handed
            // out, so the displacement is written for both kinds up front:
            // even slots are System V, odd slots are win64.
            for i in 0..SLOTS {
                let slot = base + (SLOT_BYTES + i * SLOT_BYTES) as u64;
                let p = slot as *mut u8;
                // mov $i, %r10d
                p.write(0x41);
                p.add(1).write(0xba);
                (p.add(2) as *mut u32).write_unaligned(i as u32);
                // jmp *disp32(%rip), to the qword at the page's start
                p.add(6).write(0xff);
                p.add(7).write(0x25);
                let disp = (base + 8 * (i as u64 % 2)) as i64 - (slot as i64 + 12);
                (p.add(8) as *mut i32).write_unaligned(disp as i32);
                for k in 12..16 {
                    p.add(k).write(0xcc);
                }
            }
            map.protect(PROT_READ | PROT_EXEC);
        }
        Page { map, entries: RwLock::new(Vec::new()) }
    })
}

/// A host function pointer that calls the guest function at `pc`, whose
/// arguments are typed by `args` in SysV terms on the host side and AAPCS64
/// on the guest's. `map` rewrites an argument on the way in.
pub fn host_entry(
    rt: &Arc<Runtime>,
    name: &str,
    pc: u64,
    args: Vec<Ty>,
    ret: Ret,
    map: Option<ArgMap>,
) -> Result<*const c_void, String> {
    add(Entry { rt: rt.clone(), name: name.to_owned(), pc, args, ret, map }, 0)
}

/// [`host_entry`] for a caller that uses Windows' convention.
pub fn host_entry_win64(
    rt: &Arc<Runtime>,
    name: &str,
    pc: u64,
    args: Vec<Ty>,
    ret: Ret,
    map: Option<ArgMap>,
) -> Result<*const c_void, String> {
    add(Entry { rt: rt.clone(), name: name.to_owned(), pc, args, ret, map }, 1)
}

/// The entry that code built for this host can call: `win64` on Windows.
pub fn host_entry_system(
    rt: &Arc<Runtime>,
    name: &str,
    pc: u64,
    args: Vec<Ty>,
    ret: Ret,
    map: Option<ArgMap>,
) -> Result<*const c_void, String> {
    if cfg!(windows) {
        host_entry_win64(rt, name, pc, args, ret, map)
    } else {
        host_entry(rt, name, pc, args, ret, map)
    }
}

fn add(entry: Entry, kind: usize) -> Result<*const c_void, String> {
    let p = page();
    let mut e = p.entries.write().unwrap();
    if e.len() % 2 != kind {
        e.push(None);
    }
    if e.len() >= SLOTS {
        return Err(format!("host entry page full ({SLOTS} slots) at {}", entry.name));
    }
    let i = e.len();
    e.push(Some(entry));
    Ok((p.map.addr() + (SLOT_BYTES + i * SLOT_BYTES) as u64) as *const c_void)
}

/// How many host entries exist.
pub fn host_entry_count() -> usize {
    PAGE.get().map_or(0, |p| p.entries.read().unwrap().iter().flatten().count())
}

#[repr(C)]
struct EntryRegs {
    gpr: [u64; 6],
    xmm: [[u64; 2]; 8],
    stack: u64,
    rax: u64,
    xmm0: [u64; 2],
}

#[no_mangle]
extern "sysv64" fn cg_host_entry_dispatch(index: u64, regs: *mut EntryRegs) {
    // SAFETY: `regs` is cg_host_entry_common's frame, live for this call.
    let regs = unsafe { &mut *regs };
    let (mut ni, mut nv, mut ns) = (0usize, 0usize, 0u64);
    let out = dispatch(index, |ty| {
        if ty.is_fp() && nv < 8 {
            nv += 1;
            regs.xmm[nv - 1][0]
        } else if !ty.is_fp() && ni < 6 {
            ni += 1;
            regs.gpr[ni - 1]
        } else {
            ns += 1;
            // SAFETY: the caller's stack arguments, above its return address.
            unsafe { ((regs.stack + 8 * (ns - 1)) as *const u64).read() }
        }
    });
    match out {
        Some((Ret::Int(t), r)) => regs.rax = t.extend(r[0]),
        Some((Ret::F64, r)) => regs.xmm0 = [r[1], 0],
        Some((Ret::F32, r)) => regs.xmm0 = [r[1] & 0xffff_ffff, 0],
        _ => {}
    }
}

#[repr(C)]
struct Win64Regs {
    gpr: [u64; 4],
    xmm: [u64; 4],
    stack: u64,
    rax: u64,
    xmm0: u64,
}

extern "win64" fn cg_host_entry_dispatch_win64(index: u64, regs: *mut Win64Regs) {
    // SAFETY: `regs` is cg_host_entry_win64's frame, live for this call.
    let regs = unsafe { &mut *regs };
    let mut n = 0usize;
    let out = dispatch(index, |ty| {
        let raw = if n >= 4 {
            // SAFETY: the caller's stack arguments, above its shadow space.
            unsafe { ((regs.stack + 8 * (n as u64 - 4)) as *const u64).read() }
        } else if ty.is_fp() {
            regs.xmm[n]
        } else {
            regs.gpr[n]
        };
        n += 1;
        raw
    });
    match out {
        Some((Ret::Int(t), r)) => regs.rax = t.extend(r[0]),
        Some((Ret::F64, r)) => regs.xmm0 = r[1],
        Some((Ret::F32, r)) => regs.xmm0 = r[1] & 0xffff_ffff,
        _ => {}
    }
}

/// Runs entry `index`, reading each argument with `argument`. Returns the
/// declared return type with the guest's x0 and v0.
fn dispatch(index: u64, mut argument: impl FnMut(Ty) -> u64) -> Option<(Ret, [u64; 2])> {
    let page = page();
    let entries = page.entries.read().unwrap();
    let e = entries[index as usize].as_ref().expect("a slot that was handed out");
    let mut vals = Vec::with_capacity(e.args.len());
    for (i, &ty) in e.args.iter().enumerate() {
        let raw = argument(ty);
        let v = match &e.map {
            Some(m) => m(i, raw),
            None => raw,
        };
        vals.push((ty, v));
    }
    let (rt, pc, ret, name) = (e.rt.clone(), e.pc, e.ret, e.name.clone());
    drop(entries);
    match guest_call_args(&rt, pc, &vals) {
        Ok(r) => Some((ret, [r.x0, r.v0[0]])),
        // The host caller cannot receive a guest fault. On Android a
        // faulting native takes the process with it, and so does this.
        Err(f) => {
            eprintln!("cordial-guest: guest function {name} at {pc:#x}, called by the host, stopped: {f:?}");
            for c in last_fault_context() {
                eprintln!("  guest pc {:#x} lr {:#x} sp {:#x} frames {:x?}", c.pc, c.lr, c.sp, c.frames);
            }
            // Which stubs ran last: a wild PC is usually a pointer one of
            // them handed back, a null from dlsym or a JNI lookup.
            eprintln!("cordial-guest: last stub calls on this thread, oldest first:");
            crate::jit::dump_svc_ring(&rt);
            std::process::abort();
        }
    }
}
