// SPDX-License-Identifier: GPL-3.0-or-later
//! Mach and BSD calls: host and task facts, semaphores, memory, ports, and the
//! things Windows has no use for, which say so the way Darwin would.

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows_sys::Win32::Security::Cryptography::BCryptGenRandom;
use windows_sys::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

use super::basics::set_errno;
use super::table;

const KERN_SUCCESS: c_int = 0;
const KERN_FAILURE: c_int = 5;
const KERN_NO_SPACE: c_int = 3;
const ENOENT: c_int = 2;
const ECHILD: c_int = 10;
const ENOTTY: c_int = 25;
const ENOSYS: c_int = 78;
const ENOATTR: c_int = 93;

/// Port names Mac code sees; only distinctness matters.
static TASK_SELF: u32 = 0x103;
/// The data representation MIG stubs copy into their messages: little endian.
static NDR_RECORD: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
static BOOTSTRAP: u32 = 0x207;
static NEXT_PORT: AtomicU32 = AtomicU32::new(0x1003);

fn memory() -> MEMORYSTATUSEX {
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    unsafe { GlobalMemoryStatusEx(&mut status) };
    status
}

/// Darwin's info calls take a buffer and its length in 32-bit words. Clears it
/// and returns it for the caller to fill what it knows.
fn words<'a>(to: *mut u32, count: *mut u32) -> Option<&'a mut [u32]> {
    if to.is_null() || count.is_null() {
        return None;
    }
    let words = unsafe { std::slice::from_raw_parts_mut(to, *count as usize) };
    words.fill(0);
    Some(words)
}

extern "sysv64" fn m_host_self() -> u32 {
    0x303
}
extern "sysv64" fn m_host_page_size(_host: u32, size: *mut usize) -> c_int {
    unsafe { *size = 4096 };
    KERN_SUCCESS
}
/// Only the page counts of `vm_statistics64` are known: free first.
extern "sysv64" fn m_host_statistics(_host: u32, _flavor: c_int, info: *mut u32, count: *mut u32) -> c_int {
    let Some(words) = words(info, count) else { return KERN_FAILURE };
    let free = (memory().ullAvailPhys / 4096).min(u64::from(u32::MAX)) as u32;
    if let Some(first) = words.first_mut() {
        *first = free;
    }
    KERN_SUCCESS
}
/// MACH_TASK_BASIC_INFO (20) starts with virtual and resident sizes.
extern "sysv64" fn m_task_info(_task: u32, flavor: c_int, info: *mut u32, count: *mut u32) -> c_int {
    let Some(words) = words(info, count) else { return KERN_FAILURE };
    if flavor == 20 && words.len() >= 4 {
        let status = memory();
        let used = status.ullTotalVirtual - status.ullAvailVirtual;
        (words[0], words[1]) = (used as u32, (used >> 32) as u32);
        (words[2], words[3]) = (used as u32, (used >> 32) as u32);
    }
    KERN_SUCCESS
}
extern "sysv64" fn m_thread_info(_thread: u32, _flavor: c_int, info: *mut u32, count: *mut u32) -> c_int {
    if words(info, count).is_some() { KERN_SUCCESS } else { KERN_FAILURE }
}
extern "sysv64" fn m_thread_get_state() -> c_int {
    KERN_FAILURE
}
/// Exception ports and the like: accepted, and nothing is ever sent to them.
extern "sysv64" fn m_accept() -> c_int {
    KERN_SUCCESS
}
/// Reports no ports for the `get` and `swap` forms, whose count is an out value.
extern "sysv64" fn m_get_exception_ports(_task: u32, _mask: u32, _masks: *mut u32, count: *mut u32) -> c_int {
    if !count.is_null() {
        unsafe { *count = 0 };
    }
    KERN_SUCCESS
}
extern "sysv64" fn m_port_allocate(_task: u32, _right: u32, name: *mut u32) -> c_int {
    unsafe { *name = NEXT_PORT.fetch_add(4, Ordering::Relaxed) };
    KERN_SUCCESS
}
/// Nothing can send this process a message, so a receive waits for good, or
/// times out if it may. Sending works only to the stand-in crash handler.
extern "sysv64" fn m_mach_msg(header: *const [u32; 3], options: c_int, _send: u32, _room: u32, _on: u32, timeout: u32) -> c_int {
    const SEND: c_int = 1;
    const RECEIVE: c_int = 2;
    const TIMEOUT: c_int = 0x100;
    if options & SEND != 0 {
        // The third word of the header is the destination port.
        let handler = !header.is_null() && unsafe { (*header)[2] } == HANDLER_PORT;
        if !handler {
            return 0x1000_0003; // MACH_SEND_INVALID_DEST
        }
    }
    if options & RECEIVE != 0 {
        if options & TIMEOUT == 0 {
            loop {
                std::thread::park();
            }
        }
        std::thread::sleep(Duration::from_millis(timeout.into()));
        return 0x1000_4003; // MACH_RCV_TIMED_OUT
    }
    0
}
extern "sysv64" fn m_mach_error_string(_error: c_int) -> *const c_char {
    c"(kernel error)".as_ptr()
}
extern "sysv64" fn m_bootstrap_look_up(_port: u32, name: *const c_char, found: *mut u32) -> c_int {
    let handler = !name.is_null() && unsafe { CStr::from_ptr(name) } == HANDLER_SERVICE;
    unsafe { *found = if handler { HANDLER_PORT } else { 0 } };
    if handler { KERN_SUCCESS } else { 1102 } // BOOTSTRAP_UNKNOWN_SERVICE
}
extern "sysv64" fn m_bootstrap_strerror(_error: c_int) -> *const c_char {
    c"unknown service".as_ptr()
}
extern "sysv64" fn m_vm_allocate(_task: u32, address: *mut *mut c_void, size: usize, _flags: c_int) -> c_int {
    let got = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE) };
    unsafe { *address = got };
    if got.is_null() { KERN_NO_SPACE } else { KERN_SUCCESS }
}
extern "sysv64" fn m_vm_deallocate(_task: u32, address: *mut c_void, _size: usize) -> c_int {
    unsafe { VirtualFree(address, 0, MEM_RELEASE) };
    KERN_SUCCESS
}

/// A counting semaphore, for both Mach's and POSIX's.
#[derive(Default)]
struct Semaphore {
    count: Mutex<i64>,
    raised: Condvar,
}
impl Semaphore {
    fn post(&self, all: bool) {
        let mut count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        *count += 1;
        if all {
            self.raised.notify_all();
        } else {
            self.raised.notify_one();
        }
    }

    /// False when `limit` passed first.
    fn take(&self, limit: Option<Duration>) -> bool {
        let deadline = limit.and_then(|l| Instant::now().checked_add(l));
        let mut count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        while *count <= 0 {
            count = match deadline.map(|d| d.saturating_duration_since(Instant::now())) {
                Some(left) if left.is_zero() => return false,
                Some(left) => self.raised.wait_timeout(count, left).unwrap_or_else(PoisonError::into_inner).0,
                None => self.raised.wait(count).unwrap_or_else(PoisonError::into_inner),
            };
        }
        *count -= 1;
        true
    }
}
static SEMAPHORES: Mutex<Option<HashMap<u32, Arc<Semaphore>>>> = Mutex::new(None);

fn semaphore(name: u32) -> Option<Arc<Semaphore>> {
    SEMAPHORES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().get(&name).cloned()
}
fn new_semaphore(initial: c_int) -> u32 {
    let name = NEXT_PORT.fetch_add(4, Ordering::Relaxed);
    let made = Arc::new(Semaphore { count: Mutex::new(initial.into()), raised: Condvar::new() });
    SEMAPHORES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().insert(name, made);
    name
}
extern "sysv64" fn m_semaphore_create(_task: u32, out: *mut u32, _policy: c_int, value: c_int) -> c_int {
    unsafe { *out = new_semaphore(value) };
    KERN_SUCCESS
}
extern "sysv64" fn m_semaphore_destroy(_task: u32, name: u32) -> c_int {
    SEMAPHORES.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default().remove(&name);
    KERN_SUCCESS
}
extern "sysv64" fn m_semaphore_signal(name: u32) -> c_int {
    semaphore(name).map_or(KERN_FAILURE, |s| {
        s.post(false);
        KERN_SUCCESS
    })
}
extern "sysv64" fn m_semaphore_signal_all(name: u32) -> c_int {
    semaphore(name).map_or(KERN_FAILURE, |s| {
        s.post(true);
        KERN_SUCCESS
    })
}
extern "sysv64" fn m_semaphore_wait(name: u32) -> c_int {
    semaphore(name).map_or(KERN_FAILURE, |s| {
        s.take(None);
        KERN_SUCCESS
    })
}
/// The time is a `mach_timespec_t`: seconds, then nanoseconds, in one register.
extern "sysv64" fn m_semaphore_timedwait(name: u32, time: u64) -> c_int {
    let wait = Duration::new(time & 0xffff_ffff, (time >> 32).min(999_999_999) as u32);
    let Some(s) = semaphore(name) else { return KERN_FAILURE };
    if s.take(Some(wait)) { KERN_SUCCESS } else { 49 } // KERN_OPERATION_TIMED_OUT
}
/// A POSIX semaphore is a box holding a Mach one's name. Named ones are not
/// shared between processes here.
extern "sysv64" fn m_sem_open(_name: *const c_char, _flags: c_int, _mode: c_int, value: c_int) -> *mut u32 {
    Box::into_raw(Box::new(new_semaphore(value)))
}
extern "sysv64" fn m_sem_close(s: *mut u32) -> c_int {
    let name = unsafe { *Box::from_raw(s) };
    m_semaphore_destroy(0, name)
}
extern "sysv64" fn m_sem_post(s: *mut u32) -> c_int {
    m_semaphore_signal(unsafe { *s })
}
extern "sysv64" fn m_sem_wait(s: *mut u32) -> c_int {
    m_semaphore_wait(unsafe { *s })
}

fn refuse(error: c_int) -> isize {
    set_errno(error);
    -1
}
extern "sysv64" fn m_no_attribute() -> isize {
    refuse(ENOATTR)
}
extern "sysv64" fn m_not_supported() -> isize {
    refuse(ENOSYS)
}
extern "sysv64" fn m_not_a_terminal() -> isize {
    refuse(ENOTTY)
}
extern "sysv64" fn m_no_entry() -> isize {
    refuse(ENOENT)
}
/// The one program that forks is Roblox's crash reporter (Crashpad), which
/// starts a second process to watch this one and stops the whole run if it
/// cannot. There is no fork on Windows, so Crashpad is given the answers its
/// handler would give: a child that ran and left cleanly, a greeting on the
/// pipe naming a service, and a port that accepts the one message sent to it.
/// Nothing watches the process and no crash reports are sent.
const PRETEND_CHILD: c_int = 0x7001;
const HANDLER_SERVICE: &CStr = c"tonic.no-crash-handler";
const HANDLER_PORT: u32 = 0x509;
pub(crate) extern "sysv64" fn m_fork() -> c_int {
    eprintln!("[tonic] fork: no second process on Windows (the crash reporter is not running)");
    // What Crashpad's ChildPortHandshake reads: a token, a length and a name.
    let name = HANDLER_SERVICE.to_bytes();
    let mut greeting = 0x746f_6e69_6320_u64.to_le_bytes().to_vec();
    greeting.extend_from_slice(&(name.len() as u32).to_le_bytes());
    greeting.extend_from_slice(name);
    super::net::write_to_last_pair(&greeting);
    PRETEND_CHILD
}
extern "sysv64" fn m_waitpid(pid: c_int, status: *mut c_int, _options: c_int) -> c_int {
    if pid != PRETEND_CHILD && pid != -1 {
        set_errno(ECHILD);
        return -1;
    }
    if !status.is_null() {
        unsafe { *status = 0 };
    }
    PRETEND_CHILD
}

/// posix_spawn and its setup return the error itself.
extern "sysv64" fn m_spawn_fails() -> c_int {
    ENOSYS
}
extern "sysv64" fn m_zero() -> c_int {
    0
}
extern "sysv64" fn m_cpu_number(out: *mut usize) -> c_int {
    let here = unsafe { windows_sys::Win32::System::Threading::GetCurrentProcessorNumber() };
    unsafe { *out = here as usize };
    0
}
extern "sysv64" fn m_icache(address: *const c_void, length: usize) {
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::FlushInstructionCache(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
            address,
            length,
        );
    }
}
extern "sysv64" fn m_raise(signal: c_int) -> c_int {
    eprintln!("[tonic] the program raised signal {signal}");
    std::process::exit(128 + signal);
}
extern "sysv64" fn m_assert(function: *const c_char, file: *const c_char, line: c_int, what: *const c_char) -> ! {
    let text = |s: *const c_char| {
        if s.is_null() { "?".into() } else { unsafe { CStr::from_ptr(s) }.to_string_lossy() }
    };
    eprintln!("Assertion failed: ({}), function {}, file {}, line {line}.", text(what), text(function), text(file));
    std::process::abort();
}
extern "sysv64" fn m_divide(a: i128, b: i128) -> i128 {
    a.checked_div(b).unwrap_or(0)
}
extern "sysv64" fn m_divide_unsigned(a: u128, b: u128) -> u128 {
    a.checked_div(b).unwrap_or(0)
}
extern "sysv64" fn m_to_double(a: i128) -> f64 {
    a as f64
}
extern "sysv64" fn m_good_size(size: usize) -> usize {
    size.max(1).next_multiple_of(16)
}

extern "sysv64" fn m_getentropy(to: *mut u8, n: usize) -> c_int {
    if n > 256 {
        set_errno(5);
        return -1;
    }
    let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), to, n as u32, 2) };
    if status == 0 { 0 } else { -1 }
}
/// "Exit" without running exit handlers.
extern "sysv64" fn m_exit_now(code: c_int) -> ! {
    if code != 0 || tonic_host::report::debugging() {
        tonic_host::report::report_stop(&format!("the program called _Exit({code})"), None);
    }
    std::process::exit(code);
}

pub fn symbols() -> Vec<(&'static CStr, *const c_void)> {
    table! {
        c"_NDR_record" => &raw const NDR_RECORD, c"_mach_task_self_" => &raw const TASK_SELF, c"_bootstrap_port" => &raw const BOOTSTRAP,
        c"_mach_host_self" => m_host_self, c"_host_page_size" => m_host_page_size,
        c"_host_statistics" => m_host_statistics, c"_host_statistics64" => m_host_statistics,
        c"_task_info" => m_task_info, c"_thread_info" => m_thread_info, c"_thread_get_state" => m_thread_get_state,
        c"_task_set_exception_ports" => m_accept, c"_thread_set_exception_ports" => m_accept,
        c"_host_set_exception_ports" => m_accept,
        c"_task_get_exception_ports" => m_get_exception_ports,
        c"_thread_get_exception_ports" => m_get_exception_ports,
        c"_host_get_exception_ports" => m_get_exception_ports,
        c"_task_swap_exception_ports" => m_accept, c"_thread_swap_exception_ports" => m_accept,
        c"_host_swap_exception_ports" => m_accept,
        c"_mach_port_allocate" => m_port_allocate, c"_mach_port_deallocate" => m_accept,
        c"_mach_port_extract_right" => m_accept, c"_mach_port_insert_member" => m_accept,
        c"_mach_port_mod_refs" => m_accept, c"_mach_port_request_notification" => m_accept,
        c"_mach_msg" => m_mach_msg, c"_mach_msg_destroy" => m_zero, c"_mach_error_string" => m_mach_error_string,
        c"_bootstrap_look_up" => m_bootstrap_look_up, c"_bootstrap_check_in" => m_bootstrap_look_up,
        c"_bootstrap_strerror" => m_bootstrap_strerror,
        c"_vm_allocate" => m_vm_allocate, c"_vm_deallocate" => m_vm_deallocate,
        c"_semaphore_create" => m_semaphore_create, c"_semaphore_destroy" => m_semaphore_destroy,
        c"_semaphore_signal" => m_semaphore_signal, c"_semaphore_signal_all" => m_semaphore_signal_all,
        c"_semaphore_wait" => m_semaphore_wait, c"_semaphore_timedwait" => m_semaphore_timedwait,
        c"_sem_open" => m_sem_open, c"_sem_close" => m_sem_close, c"_sem_post" => m_sem_post,
        c"_sem_wait" => m_sem_wait, c"_sem_unlink" => m_zero,
        c"_getxattr" => m_no_attribute, c"_setxattr" => m_zero, c"_removexattr" => m_no_attribute,
        c"_posix_spawn" => m_spawn_fails, c"_posix_spawnp" => m_spawn_fails,
        c"_posix_spawnattr_init" => m_zero, c"_posix_spawnattr_destroy" => m_zero,
        c"_posix_spawnattr_setflags" => m_zero, c"_posix_spawnattr_setsigdefault" => m_zero,
        c"_posix_spawnattr_setsigmask" => m_zero, c"_posix_spawn_file_actions_init" => m_zero,
        c"_posix_spawn_file_actions_destroy" => m_zero, c"_posix_spawn_file_actions_addclose" => m_zero,
        c"_posix_spawn_file_actions_adddup2" => m_zero, c"_posix_spawn_file_actions_addopen" => m_zero,
        c"_posix_spawn_file_actions_addinherit_np" => m_zero,
        c"_execvp" => m_not_supported, c"_system" => m_not_supported, c"_waitpid" => m_waitpid,
        c"_ioctl" => m_not_a_terminal, c"_tcgetattr" => m_not_a_terminal, c"_tcsetattr" => m_not_a_terminal,
        c"_ttyname_r" => m_not_a_terminal, c"_fsctl" => m_not_supported,
        c"_proc_pidinfo" => m_zero, c"_setuid" => m_zero, c"_setgid" => m_zero, c"_setgroups" => m_zero,
        c"_setsid" => m_zero, c"_pthread_setcanceltype" => m_zero, c"_catopen" => m_no_entry,
        c"_catclose" => m_zero, c"_pthread_cpu_number_np" => m_cpu_number, c"_sys_icache_invalidate" => m_icache,
        c"_raise" => m_raise, c"___assert_rtn" => m_assert, c"___divti3" => m_divide,
        c"___udivti3" => m_divide_unsigned, c"___floattidf" => m_to_double, c"_malloc_good_size" => m_good_size,
        c"_getentropy" => m_getentropy, c"__Exit" => m_exit_now,
    }
}
