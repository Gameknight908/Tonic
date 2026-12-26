// SPDX-License-Identifier: GPL-3.0-or-later
use std::arch::{asm, global_asm};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use gs_patch::{TEB_TLS_SLOT_COUNT, TEB_TLS_SLOTS};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Diagnostics::Debug::{
    AddVectoredExceptionHandler, EXCEPTION_CONTINUE_EXECUTION, EXCEPTION_CONTINUE_SEARCH,
    EXCEPTION_POINTERS, FlushInstructionCache, RemoveVectoredExceptionHandler,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READWRITE, PAGE_READWRITE, VirtualAlloc,
};
use windows_sys::Win32::System::Threading::{
    CreateThread, GetCurrentProcess, INFINITE, IsProcessorFeaturePresent, SwitchToThread,
    TlsAlloc, TlsGetValue, WaitForSingleObject,
};

// The "Mac code". Every routine is position independent and self-contained, so
// it can be copied into fresh memory and patched like a loaded Mach-O section.
global_asm!(
    ".globl mac_start, mac_end, mac_call, mac_store, mac_load0, mac_load1, mac_load_indexed",
    "mac_start:",
    // u64 mac_call(u64 x, u64 (*sysv)(u64, u64)): calls back out of Mac code.
    "mac_call:",
    "  push rbp",
    "  mov rbp, rsp",
    "  mov rax, rsi",
    "  mov rsi, 7",
    "  call rax",
    "  pop rbp",
    "  ret",
    // void mac_store(u64 a, u64 b, u64 c): slots 0, 1 and 2.
    "mac_store:",
    "  mov qword ptr gs:[0], rdi",
    "  mov qword ptr gs:[8], rsi",
    "  mov qword ptr gs:[16], rdx",
    "  ret",
    "mac_load0:",
    "  mov rax, qword ptr gs:[0]",
    "  ret",
    "mac_load1:",
    "  mov rax, qword ptr gs:[8]",
    "  ret",
    // u64 mac_load_indexed(u64 key): the inlined pthread_getspecific shape.
    "mac_load_indexed:",
    "  mov rax, qword ptr gs:[rdi*8]",
    "  ret",
    "mac_end:",
);

unsafe extern "C" {
    static mac_start: u8;
    static mac_end: u8;
    static mac_call: u8;
    static mac_store: u8;
    static mac_load0: u8;
    static mac_load1: u8;
    static mac_load_indexed: u8;
}

type Call = unsafe extern "sysv64" fn(u64, unsafe extern "sysv64" fn(u64, u64) -> u64) -> u64;
type Store = unsafe extern "sysv64" fn(u64, u64, u64);
type Load = unsafe extern "sysv64" fn() -> u64;
type LoadIndexed = unsafe extern "sysv64" fn(u64) -> u64;

#[derive(Clone, Copy)]
struct Mac {
    call: Call,
    store: Store,
    load0: Load,
    load1: Load,
    load_indexed: LoadIndexed,
}

/// Finds `count` adjacent TLS indices among the TEB's inline slots.
fn contiguous_slots(count: u32) -> Option<u32> {
    let mut held: Vec<u32> = Vec::new();
    for _ in 0..TEB_TLS_SLOT_COUNT {
        let index = unsafe { TlsAlloc() };
        if index >= TEB_TLS_SLOT_COUNT {
            break;
        }
        match held.last() {
            Some(&last) if index == last + 1 => held.push(index),
            _ => held = vec![index],
        }
        if held.len() as u32 == count {
            return Some(held[0]);
        }
    }
    None
}

/// Copies the Mac code to executable memory, rewriting its `%gs` accesses.
fn load(first_slot: u32) -> (Mac, gs_patch::Patched) {
    unsafe {
        let start = &raw const mac_start;
        let len = (&raw const mac_end) as usize - start as usize;
        let mut code = std::slice::from_raw_parts(start, len).to_vec();
        let patched = gs_patch::patch(&mut code, |d| Some(TEB_TLS_SLOTS + first_slot * 8 + d as u32));
        let memory = VirtualAlloc(std::ptr::null(), len, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE);
        assert!(!memory.is_null());
        std::ptr::copy_nonoverlapping(code.as_ptr(), memory.cast::<u8>(), len);
        FlushInstructionCache(GetCurrentProcess(), memory, len);
        let at = |label: *const u8| memory.cast::<u8>().add(label as usize - start as usize);
        let mac = Mac {
            call: std::mem::transmute::<*mut u8, Call>(at(&raw const mac_call)),
            store: std::mem::transmute::<*mut u8, Store>(at(&raw const mac_store)),
            load0: std::mem::transmute::<*mut u8, Load>(at(&raw const mac_load0)),
            load1: std::mem::transmute::<*mut u8, Load>(at(&raw const mac_load1)),
            load_indexed: std::mem::transmute::<*mut u8, LoadIndexed>(at(&raw const mac_load_indexed)),
        };
        (mac, patched)
    }
}

unsafe extern "sysv64" fn host_add(a: u64, b: u64) -> u64 {
    // A Win32 call proves %gs is still the TEB while Mac code is on the stack.
    unsafe { SwitchToThread() };
    a + b
}

/// Threads check that their slots stay private across preemption.
fn test_patched_gs(mac: Mac, first_slot: u32) -> bool {
    let bad = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for id in 1..=64u64 {
            let bad = &bad;
            scope.spawn(move || unsafe {
                (mac.store)(id, id << 8, id << 16);
                for round in 0..2000 {
                    if round % 100 == 0 {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    } else {
                        SwitchToThread();
                    }
                    let seen = [(mac.load0)(), (mac.load1)(), (mac.load_indexed)(2)];
                    if seen != [id, id << 8, id << 16]
                        || TlsGetValue(first_slot + 1) as u64 != id << 8
                    {
                        bad.fetch_add(1, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let bad = bad.load(Ordering::Relaxed);
    println!("  64 threads x 2000 rounds, wrong reads: {bad}");
    bad == 0
}

/// Would replacing the `%gs` base work instead? Spins with a private base and
/// watches whether Windows keeps it across preemption.
fn test_swapped_gs_base() -> String {
    // PF_RDWRFSGSBASE_AVAILABLE
    if unsafe { IsProcessorFeaturePresent(22) } == 0 {
        return "not possible: user mode may not write the gs base here".into();
    }
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let noise: Vec<_> = (0..cores * 2)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || while !stop.load(Ordering::Relaxed) { std::hint::spin_loop() })
        })
        .collect();
    let marker = [0x1234_5678_9abc_def0u64; 4];
    let started = std::time::Instant::now();
    let mut lost = 0u32;
    let mut rounds = 0u32;
    while started.elapsed().as_millis() < 3000 {
        let seen: u64;
        unsafe {
            // No host call may happen while the base is replaced.
            asm!(
                "rdgsbase {saved}",
                "wrgsbase {mine}",
                "mov {n}, 2000000",
                "2:",
                "pause",
                "dec {n}",
                "jnz 2b",
                "rdgsbase {seen}",
                "wrgsbase {saved}",
                saved = out(reg) _,
                mine = in(reg) marker.as_ptr(),
                n = out(reg) _,
                seen = out(reg) seen,
            );
        }
        rounds += 1;
        lost += u32::from(seen != marker.as_ptr() as u64);
    }
    stop.store(true, Ordering::Relaxed);
    noise.into_iter().for_each(|t| drop(t.join()));
    format!("Windows dropped the private base in {lost} of {rounds} rounds")
}

/// Fills the 128 bytes below rsp, touches `page` (rdx=1 adds a trapping
/// instruction), and reports whether the bytes survived.
fn red_zone_survives(page: *mut u8, trap: bool) -> bool {
    let changed: u64;
    unsafe {
        asm!(
            "mov {i}, 16",
            "2:",
            "mov qword ptr [rsp + {i}*8 - 136], 0x5a5a5a5a",
            "dec {i}",
            "jnz 2b",
            "mov byte ptr [{page}], 1",
            "test {trap}, {trap}",
            "jz 3f",
            "ud2",
            "3:",
            "xor {changed}, {changed}",
            "mov {i}, 16",
            "4:",
            "cmp qword ptr [rsp + {i}*8 - 136], 0x5a5a5a5a",
            "je 5f",
            "inc {changed}",
            "5:",
            "dec {i}",
            "jnz 4b",
            i = out(reg) _,
            page = in(reg) page,
            trap = in(reg) u64::from(trap),
            changed = out(reg) changed,
        );
    }
    changed == 0
}

unsafe extern "system" fn skip_ud2(info: *mut EXCEPTION_POINTERS) -> i32 {
    unsafe {
        let record = &*(*info).ExceptionRecord;
        if record.ExceptionCode as u32 != 0xC000_001D {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        (*(*info).ContextRecord).Rip += 2;
        EXCEPTION_CONTINUE_EXECUTION
    }
}

fn test_red_zone() {
    unsafe {
        let pages = VirtualAlloc(std::ptr::null(), 0x2000, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        let quiet = red_zone_survives(pages.cast(), false);
        let handler = AddVectoredExceptionHandler(1, Some(skip_ud2));
        let trapped = red_zone_survives(pages.cast::<u8>().add(0x1000), true);
        RemoveVectoredExceptionHandler(handler);
        println!("  intact after a kernel-handled page fault: {quiet}");
        println!("  intact after a user-mode exception: {trapped}");
    }
}

/// A 128 KiB frame written at its far end, without the stack probes Windows
/// compilers emit. macOS code does exactly this.
unsafe extern "system" fn deep_frame(_: *mut c_void) -> u32 {
    unsafe {
        asm!(
            "sub rsp, 0x20000",
            "mov byte ptr [rsp], 1",
            "add rsp, 0x20000",
        );
    }
    0
}

fn run_deep_frame(commit: usize) {
    unsafe {
        let thread = CreateThread(std::ptr::null(), commit, Some(deep_frame), std::ptr::null(), 0, std::ptr::null_mut());
        assert!(!thread.is_null());
        WaitForSingleObject(thread, INFINITE);
        CloseHandle(thread);
    }
}

pub fn run() {
    // Child mode: run the deep frame on a default, lazily committed stack.
    if std::env::args().nth(1).as_deref() == Some("deep-frame") {
        run_deep_frame(0);
        return;
    }
    let mut failed = false;
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        failed |= !ok;
    };

    let first_slot = contiguous_slots(8).expect("no 8 adjacent TLS slots");
    let (mac, patched) = load(first_slot);
    println!("TLS slots start at {first_slot}; gs accesses rewritten: {}", patched.rewritten);
    check("every gs access in the sample was rewritten", patched.rewritten == 6 && patched.skipped.is_empty());

    let sum = unsafe { (mac.call)(35, host_add) };
    check("Mac code runs and calls back into Windows code", sum == 42);
    check("rewritten gs slots are per-thread", test_patched_gs(mac, first_slot));

    println!("INFO swapping the gs base: {}", test_swapped_gs_base());

    println!("INFO red zone:");
    test_red_zone();

    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("deep-frame")
        .status()
        .unwrap();
    println!("INFO big frame on a normal Windows stack: {child}");
    run_deep_frame(8 << 20);
    check("big frame on a fully committed stack", true);

    std::process::exit(i32::from(failed));
}
