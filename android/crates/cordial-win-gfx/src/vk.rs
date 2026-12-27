//! The guest's `libvulkan.so` over the host's Vulkan.
//!
//! Upstream's `cordial-runtime/src/guest_vk.rs` does this on Linux, and its
//! generated table of signatures is used here unchanged. What differs: the
//! host functions take the host's convention (`win64` on Windows), and the
//! window system is Win32 (or a headless surface, for tests).
//!
//! * Every command is passed through by its signature; structs need no
//!   translation, having one layout on both sides.
//! * The Android surface extension is the host's surface extension renamed,
//!   and `vkCreateAndroidSurfaceKHR` makes a surface on the host's window.
//! * Allocation callbacks are dropped (null is always legal, and it is dropped
//!   on create and destroy alike). Debug messengers, whose callbacks would have
//!   to run arm64 code from a `win64` caller, are not offered yet.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::android::vulkan_etc;

use cordial_guest::{collect, invoke_system, timing, write_ret, Fault, Handler, Ret, Runtime, Ty};

#[path = "../../cordial-runtime/src/guest_vk_table.rs"]
#[allow(dead_code, clippy::all, clippy::pedantic)]
mod table;

/// Where frames go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// A window of this process: its `HINSTANCE` and `HWND`.
    Win32 { instance: u64, window: u64 },
    /// `VK_EXT_headless_surface`: nothing is shown.
    Headless,
}

impl Surface {
    /// What the guest holds as its `ANativeWindow*`. It only hands it back.
    pub fn native_window(self) -> u64 {
        match self {
            Surface::Win32 { window, .. } => window,
            Surface::Headless => 0x1000,
        }
    }

    fn extension(self) -> &'static CStr {
        match self {
            Surface::Win32 { .. } => c"VK_KHR_win32_surface",
            Surface::Headless => c"VK_EXT_headless_surface",
        }
    }

    fn create_command(self) -> &'static CStr {
        match self {
            Surface::Win32 { .. } => c"vkCreateWin32SurfaceKHR",
            Surface::Headless => c"vkCreateHeadlessSurfaceEXT",
        }
    }
}

const ANDROID_EXTENSION: &[u8] = b"VK_KHR_android_surface";
const VK_ERROR_SURFACE_LOST_KHR: u64 = -1_000_000_000i64 as u64;

type Gipa = unsafe extern "system" fn(u64, *const c_char) -> usize;

/// The guest's instance, for looking up commands on its behalf.
static INSTANCE: AtomicU64 = AtomicU64::new(0);
static HOST_FORMAT_PROPERTIES: AtomicUsize = AtomicUsize::new(0);
static HOST_CREATE_DEVICE: AtomicUsize = AtomicUsize::new(0);
static HOST_CREATE_SWAPCHAIN: AtomicUsize = AtomicUsize::new(0);
/// Frames the engine has shown.
pub static FRAMES: AtomicU64 = AtomicU64::new(0);
/// The card the engine made its device on.
static PHYSICAL: AtomicUsize = AtomicUsize::new(0);

/// The host's command `name` for the guest's instance, or 0.
pub(crate) fn instance_proc(name: &CStr) -> usize {
    // SAFETY: the loader's getter, with the instance it made or none.
    host_gipa().map_or(0, |gipa| unsafe { gipa(INSTANCE.load(Ordering::Relaxed), name.as_ptr()) })
}

/// What answers command `name`: the host's own at `host`, or the ETC2
/// emulation in front of it. `win64` is what `extern "C"` means on Windows.
fn emulated(name: &str, host: usize) -> usize {
    match name {
        "vkGetPhysicalDeviceFormatProperties" => {
            HOST_FORMAT_PROPERTIES.store(host, Ordering::Relaxed);
            format_properties as *const () as usize
        }
        "vkCreateSwapchainKHR" => {
            HOST_CREATE_SWAPCHAIN.store(host, Ordering::Relaxed);
            create_swapchain as *const () as usize
        }
        "vkCreateDevice" => {
            HOST_CREATE_DEVICE.store(host, Ordering::Relaxed);
            create_device as *const () as usize
        }
        // No device handle: each hook passes straight through for a card that
        // needs none of this.
        _ => vulkan_etc::hook(name.as_bytes(), host as *mut c_void, std::ptr::null_mut()).map_or(host, |p| p as usize),
    }
}

extern "C" fn format_properties(physical: *mut c_void, format: u32, out: *mut c_void) {
    let host = HOST_FORMAT_PROPERTIES.load(Ordering::Relaxed);
    // SAFETY: the host command of this signature, stored before this one was
    // handed out.
    let host = unsafe { std::mem::transmute::<usize, extern "C" fn(*mut c_void, u32, *mut c_void)>(host) };
    host(physical, format, out);
    vulkan_etc::patch_format_properties(physical, format, out, host);
}

extern "C" fn create_device(
    physical: *mut c_void,
    info: *const c_void,
    allocator: *const c_void,
    out: *mut *mut c_void,
) -> i32 {
    type Create = extern "C" fn(*mut c_void, *const c_void, *const c_void, *mut *mut c_void) -> i32;
    // SAFETY: as in `format_properties`.
    let host = unsafe { std::mem::transmute::<usize, Create>(HOST_CREATE_DEVICE.load(Ordering::Relaxed)) };
    // The card is not asked for what it was only said to have.
    let stripped = vulkan_etc::strip_device_features(physical, info);
    let result = host(physical, stripped.as_ref().map_or(info, |s| s.as_ptr(info)), allocator, out);
    drop(stripped);
    PHYSICAL.store(physical as usize, Ordering::Relaxed);
    if result == 0 {
        name_card(physical);
    }
    if result == 0 && !out.is_null() {
        // SAFETY: the driver just wrote the handle.
        vulkan_etc::device_created(physical, unsafe { *out });
        if vulkan_etc::emulate_for(physical) {
            println!("graphics: converting ETC2 textures for this card");
        }
    }
    result
}

/// Says in the log which card draws, for whoever reads it later.
fn name_card(physical: *mut c_void) {
    type Properties = extern "C" fn(*mut c_void, *mut u64);
    static SAID: std::sync::Once = std::sync::Once::new();
    let f = instance_proc(c"vkGetPhysicalDeviceProperties");
    if f == 0 {
        return;
    }
    SAID.call_once(|| {
        // More than `VkPhysicalDeviceProperties` holds. The name is 256 bytes
        // after five 32-bit numbers.
        let mut raw = [0u64; 256];
        // SAFETY: the host command of this signature, and room to spare.
        let f = unsafe { std::mem::transmute::<usize, Properties>(f) };
        f(physical, raw.as_mut_ptr());
        let bytes: Vec<u8> = raw.iter().flat_map(|w| w.to_le_bytes()).skip(20).take(256).collect();
        let name = CStr::from_bytes_until_nul(&bytes).map(CStr::to_string_lossy).unwrap_or_default();
        println!("[tonic] renderer: Vulkan, {name}");
    });
}

/// When the last frame was shown, and the times between frames since the last
/// [`take_frame_times`], in milliseconds.
static FRAME_TIMES: Mutex<(Option<Instant>, Vec<f32>)> = Mutex::new((None, Vec::new()));

fn note_frame() {
    let Ok(mut times) = FRAME_TIMES.lock() else { return };
    let now = Instant::now();
    // Bounded, in case nothing takes them.
    if let Some(last) = times.0.replace(now).filter(|_| times.1.len() < 20_000) {
        times.1.push(now.duration_since(last).as_secs_f32() * 1000.0);
    }
}

pub fn take_frame_times() -> Vec<f32> {
    FRAME_TIMES.lock().map(|mut times| std::mem::take(&mut times.1)).unwrap_or_default()
}

/// The player's frame cap, from `TONIC_FPS`.
fn frame_interval() -> Option<Duration> {
    static INTERVAL: OnceLock<Option<Duration>> = OnceLock::new();
    *INTERVAL.get_or_init(|| {
        let fps: u32 = std::env::var("TONIC_FPS").ok()?.parse().ok()?;
        (1..=9999).contains(&fps).then(|| Duration::from_secs(1) / fps)
    })
}

/// When the next frame may be shown, and the moment after it. A frame that is
/// late moves the schedule up instead of letting the next ones rush.
fn pace(next: Instant, now: Instant, interval: Duration) -> (Instant, Instant) {
    let due = if now > next + interval { now } else { next };
    (due, due + interval)
}

/// Hold the frame until it is due. Windows' sleep ends late by up to about a
/// millisecond, so the last one is spun.
fn hold() {
    let Some(interval) = frame_interval() else { return };
    static NEXT: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(mut next) = NEXT.lock() else { return };
    let now = Instant::now();
    let (due, after) = pace(next.unwrap_or(now), now, interval);
    *next = Some(after);
    if let Some(wait) = due.checked_duration_since(now).and_then(|w| w.checked_sub(Duration::from_millis(1))) {
        std::thread::sleep(wait);
    }
    while Instant::now() < due {
        std::hint::spin_loop();
    }
}

/// The present mode the player chose, as Vulkan numbers it.
fn chosen_present_mode() -> Option<u32> {
    match std::env::var("CORDIAL_WIN_PRESENT").ok()?.as_str() {
        "immediate" => Some(0),
        "mailbox" => Some(1),
        "fifo" => Some(2),
        _ => None,
    }
}

/// `VkSwapchainCreateInfoKHR` as 13 words, and where `surface` and
/// `presentMode` are in it.
type SwapchainInfo = [u64; 13];
const SURFACE_WORD: usize = 3;
const PRESENT_MODE_WORD: usize = 11;

/// `info` with the present mode `mode`, its neighbour `clipped` left alone.
fn with_present_mode(mut info: SwapchainInfo, mode: u32) -> SwapchainInfo {
    info[PRESENT_MODE_WORD] = (info[PRESENT_MODE_WORD] & !0xffff_ffff) | u64::from(mode);
    info
}

/// Whether the card can present to this surface that way.
fn can_present(surface: u64, mode: u32) -> bool {
    type Modes = extern "C" fn(usize, u64, *mut u32, *mut u32) -> i32;
    let f = instance_proc(c"vkGetPhysicalDeviceSurfacePresentModesKHR");
    let physical = PHYSICAL.load(Ordering::Relaxed);
    if f == 0 || physical == 0 {
        return false;
    }
    // SAFETY: the host command of this signature.
    let f = unsafe { std::mem::transmute::<usize, Modes>(f) };
    let mut modes = [0u32; 16];
    let mut count = modes.len() as u32;
    // 5 is VK_INCOMPLETE: more than fit, the first of which were written.
    matches!(f(physical, surface, &mut count, modes.as_mut_ptr()), 0 | 5)
        && modes.iter().take(count as usize).any(|&m| m == mode)
}

extern "C" fn create_swapchain(device: usize, info: *const SwapchainInfo, allocator: usize, out: *mut u64) -> i32 {
    type Create = extern "C" fn(usize, *const SwapchainInfo, usize, *mut u64) -> i32;
    // SAFETY: as in `format_properties`.
    let host = unsafe { std::mem::transmute::<usize, Create>(HOST_CREATE_SWAPCHAIN.load(Ordering::Relaxed)) };
    let Some(mode) = chosen_present_mode().filter(|_| !info.is_null()) else {
        return host(device, info, allocator, out);
    };
    // SAFETY: the engine's create info, 104 bytes on a 64-bit target.
    let wanted = unsafe { info.read_unaligned() };
    if !can_present(wanted[SURFACE_WORD], mode) {
        println!("graphics: this card has no such present mode; left as Roblox chose");
        return host(device, info, allocator, out);
    }
    let wanted = with_present_mode(wanted, mode);
    host(device, &wanted, allocator, out)
}

/// The host loader's `vkGetInstanceProcAddr`.
/// The address of one of the host Vulkan loader's exports.
fn host_export(name: &CStr) -> Option<usize> {
    static HOST: OnceLock<Option<usize>> = OnceLock::new();
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::{
            GetProcAddress, LoadLibraryExA, LOAD_LIBRARY_SEARCH_SYSTEM32,
        };
        // Only the system's loader, never a DLL beside the program.
        let lib = (*HOST.get_or_init(|| {
            let lib =
                LoadLibraryExA(c"vulkan-1.dll".as_ptr().cast(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            (!lib.is_null()).then_some(lib as usize)
        }))?;
        GetProcAddress(lib as _, name.as_ptr().cast()).map(|f| f as usize)
    }
    #[cfg(unix)]
    unsafe {
        let lib = (*HOST.get_or_init(|| {
            let lib = libc::dlopen(c"libvulkan.so.1".as_ptr(), libc::RTLD_NOW);
            (!lib.is_null()).then_some(lib as usize)
        }))?;
        let f = libc::dlsym(lib as *mut c_void, name.as_ptr());
        (!f.is_null()).then_some(f as usize)
    }
}

fn host_gipa() -> Result<Gipa, String> {
    let address =
        host_export(c"vkGetInstanceProcAddr").ok_or("no Vulkan on this computer: update the graphics driver")?;
    // SAFETY: that export has this signature.
    Ok(unsafe { std::mem::transmute::<usize, Gipa>(address) })
}

/// What `dlopen("libvulkan.so")` gives a guest: its commands by name.
pub struct Vulkan {
    bridge: Arc<Bridge>,
    getter: Gipa,
}

impl Vulkan {
    pub fn new(surface: Surface) -> Result<Vulkan, String> {
        Ok(Vulkan { bridge: Arc::new(Bridge { surface, stubs: Mutex::default() }), getter: host_gipa()? })
    }

    /// `dlsym`: the guest stub for an export of the loader, or 0.
    pub fn symbol(&self, rt: &Arc<Runtime>, name: &str) -> u64 {
        let asked = if name == "vkCreateAndroidSurfaceKHR" {
            Some(self.bridge.surface.create_command())
        } else {
            None
        };
        let Ok(owned) = std::ffi::CString::new(name) else { return 0 };
        match host_export(asked.unwrap_or(&owned)) {
            Some(host) => stub(&self.bridge, rt, host, name),
            // The host's loader leaves some extension commands to the getter.
            None => stub_for(&self.bridge, rt, self.getter, 0, name),
        }
    }
}

struct Bridge {
    surface: Surface,
    stubs: Mutex<HashMap<(String, usize), u64>>,
}

/// The stub to hand the guest for `vkGetInstanceProcAddr`.
pub fn guest_get_instance_proc_addr(rt: &Arc<Runtime>, surface: Surface) -> Result<u64, String> {
    let gipa = host_gipa()?;
    let bridge = Arc::new(Bridge { surface, stubs: Mutex::default() });
    Ok(rt.register("vkGetInstanceProcAddr", proc_addr(&bridge, gipa)))
}

/// `vkGet{Instance,Device}ProcAddr`, over the host function `getter`.
fn proc_addr(bridge: &Arc<Bridge>, getter: Gipa) -> Handler {
    let bridge = bridge.clone();
    Box::new(move |c| {
        let (handle, name_ptr) = (c.x(0), c.x(1) as *const c_char);
        if name_ptr.is_null() {
            c.set_x(0, 0);
            return Ok(());
        }
        // SAFETY: the guest's NUL-terminated command name.
        let name = unsafe { CStr::from_ptr(name_ptr) }.to_string_lossy().into_owned();
        let stub = stub_for(&bridge, c.runtime(), getter, handle, &name);
        c.set_x(0, stub);
        Ok(())
    })
}

/// The guest stub for command `name`, or 0 where the guest should see none.
fn stub_for(bridge: &Arc<Bridge>, rt: &Arc<Runtime>, getter: Gipa, handle: u64, name: &str) -> u64 {
    // The Android command is answered by the host's own surface command.
    let asked: &CStr = if name == "vkCreateAndroidSurfaceKHR" { bridge.surface.create_command() } else { c"" };
    let owned = std::ffi::CString::new(name).unwrap_or_default();
    let wanted = if asked.is_empty() { owned.as_c_str() } else { asked };
    // SAFETY: the loader's getter with the guest's own handle.
    let host = unsafe { getter(handle, wanted.as_ptr()) };
    stub(bridge, rt, host, name)
}

/// The guest stub answering `name` with the host command at `host`.
fn stub(bridge: &Arc<Bridge>, rt: &Arc<Runtime>, host: usize, name: &str) -> u64 {
    if host == 0 || name.contains("DebugUtilsMessenger") || name.contains("DebugReport") {
        return 0;
    }
    let host = emulated(name, host);
    let key = (name.to_owned(), host);
    if let Some(&s) = bridge.stubs.lock().unwrap().get(&key) {
        return s;
    }
    let found = table::VK.iter().find(|(n, _, _)| *n == name);
    let Some(&(static_name, args, ret)) = found else {
        eprintln!("vulkan: {name} is not in the signature table; answered null");
        return 0;
    };
    let handler = match static_name {
        "vkGetInstanceProcAddr" | "vkGetDeviceProcAddr" => {
            // SAFETY: both getters have the one signature.
            proc_addr(bridge, unsafe { std::mem::transmute::<usize, Gipa>(host) })
        }
        "vkCreateInstance" => create_instance(bridge.surface, host),
        "vkEnumerateInstanceExtensionProperties" => extensions(bridge.surface, host),
        "vkCreateAndroidSurfaceKHR" => create_surface(bridge.surface, host),
        "vkQueuePresentKHR" => present(bridge.surface, command(static_name, host, args, ret)),
        "vkAcquireNextImageKHR" => rested(timed(&timing::ACQUIRE, command(static_name, host, args, ret))),
        "vkWaitForFences" => timed(&timing::FENCES, command(static_name, host, args, ret)),
        _ => command(static_name, host, args, ret),
    };
    let stub = rt.register(static_name, handler);
    bridge.stubs.lock().unwrap().insert(key, stub);
    stub
}

/// `inner`, timed against `cost` when timing is on.
fn timed(cost: &'static timing::Cost, inner: Handler) -> Handler {
    Box::new(move |c| timing::time(cost, || inner(c)))
}

/// `VK_ERROR_OUT_OF_DATE_KHR`: the swapchain no longer fits its window.
#[cfg(windows)]
const OUT_OF_DATE: i32 = -1_000_001_004;

/// Holds the drawing thread while the window is minimised. A minimised window
/// has no size, so the driver calls the swapchain out of date, and the engine
/// never makes another: nothing would be shown after the window comes back.
#[cfg(windows)]
fn wait_while_minimised() {
    while crate::window::minimised() && !crate::window::closed() {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Taking the next image to draw on, held back while the window is minimised.
fn rested(inner: Handler) -> Handler {
    Box::new(move |c| {
        #[cfg(windows)]
        {
            let device = c.x(0);
            loop {
                wait_while_minimised();
                c.set_x(0, device);
                inner(c)?;
                // Minimised between the look and the call.
                if c.x(0) as i32 != OUT_OF_DATE || !crate::window::minimised() || crate::window::closed() {
                    return Ok(());
                }
            }
        }
        #[cfg(not(windows))]
        inner(c)
    })
}
/// Structures in a `pNext` chain that carry a function pointer.
const CALLBACK_STRUCTS: [u32; 4] = [1_000_128_004, 1_000_011_000, 1_000_284_001, 1_000_459_001];

/// Whether a create info or anything chained to it carries a callback.
///
/// # Safety
///
/// `p` is null or points at a Vulkan structure that starts `sType, pNext`.
unsafe fn has_callback(mut p: u64) -> bool {
    while p != 0 {
        // SAFETY: the caller's; every structure in the chain starts so.
        let (kind, next) = unsafe { ((p as *const u32).read_unaligned(), ((p + 8) as *const u64).read_unaligned()) };
        if CALLBACK_STRUCTS.contains(&kind) {
            return true;
        }
        p = next;
    }
    false
}

/// A command passed through by its signature.
fn command(name: &'static str, host: usize, args: &'static [Ty], ret: Ret) -> Handler {
    let allocator = table::ALLOCATOR_ARG.iter().find(|(n, _)| *n == name).map(|&(_, i)| i);
    let chain = table::CHAIN_ARGS.iter().find(|(n, _, _, _)| *n == name).map(|&(_, i, _, array)| (i, array));
    Box::new(move |c| {
        let mut values = collect(c, args);
        if let Some(i) = allocator {
            values[i] = 0;
        }
        if let Some((i, array)) = chain {
            // SAFETY: the guest's `const T*` argument.
            if array || unsafe { has_callback(values[i]) } {
                return Err(Fault::Unsupported { thunk: name.to_owned(), why: "needs a callback".into() });
            }
        }
        // SAFETY: the host command of this name, whose signature the generated
        // table gives, with the guest's own values.
        let out = unsafe { invoke_system(name, host as *const c_void, args, &values) }?;
        write_ret(c, ret, &out);
        Ok(())
    })
}

fn create_instance(surface: Surface, host: usize) -> Handler {
    Box::new(move |c| {
        let (info, out) = (c.x(0), c.x(2));
        // VkInstanceCreateInfo: 64 bytes, the extension count at 48 and the
        // names at 56.
        // SAFETY: the guest's create info.
        let mut copy = unsafe { (info as *const [u64; 8]).read_unaligned() };
        // SAFETY: as above.
        if unsafe { has_callback(copy[1]) } {
            return Err(Fault::Unsupported { thunk: "vkCreateInstance".into(), why: "needs a callback".into() });
        }
        let count = copy[6] as u32 as usize;
        let names: Vec<*const c_char> = (0..count)
            .map(|i| {
                // SAFETY: the guest's array of `count` C strings.
                let p = unsafe { (copy[7] as *const *const c_char).add(i).read_unaligned() };
                // SAFETY: one of those strings.
                if unsafe { CStr::from_ptr(p) }.to_bytes() == ANDROID_EXTENSION {
                    surface.extension().as_ptr()
                } else {
                    p
                }
            })
            .collect();
        copy[7] = names.as_ptr() as u64;
        type Create = unsafe extern "system" fn(*const u64, *const c_void, u64) -> i32;
        // SAFETY: the loader's vkCreateInstance, with a copy that lives for the
        // call and no allocator.
        let r = unsafe {
            std::mem::transmute::<usize, Create>(host)(copy.as_ptr(), std::ptr::null(), out)
        };
        if r == 0 && out != 0 {
            // SAFETY: the guest's `VkInstance*`, just written.
            INSTANCE.store(unsafe { (out as *const u64).read_unaligned() }, Ordering::Relaxed);
        }
        c.set_x(0, r as u32 as u64);
        Ok(())
    })
}

/// The host's extensions, with its surface extension listed as Android's.
fn extensions(surface: Surface, host: usize) -> Handler {
    Box::new(move |c| {
        type Enumerate = unsafe extern "system" fn(u64, u64, u64) -> i32;
        let (layer, count, list) = (c.x(0), c.x(1), c.x(2));
        // SAFETY: the loader's command with the guest's own pointers.
        let r = unsafe { std::mem::transmute::<usize, Enumerate>(host)(layer, count, list) };
        if list != 0 && r >= 0 {
            // SAFETY: the guest's count, updated by the call.
            let n = unsafe { (count as *const u32).read_unaligned() } as u64;
            for i in 0..n {
                // VkExtensionProperties is a 256-byte name and a version.
                let name = (list + i * 260) as *mut u8;
                // SAFETY: entry `i` of the `n` the call wrote.
                if unsafe { CStr::from_ptr(name.cast()) } == surface.extension() {
                    // SAFETY: a 256-byte field.
                    unsafe {
                        std::ptr::write_bytes(name, 0, 256);
                        std::ptr::copy_nonoverlapping(ANDROID_EXTENSION.as_ptr(), name, ANDROID_EXTENSION.len());
                    }
                }
            }
        }
        c.set_x(0, r as u32 as u64);
        Ok(())
    })
}

fn create_surface(surface: Surface, host: usize) -> Handler {
    Box::new(move |c| {
        type Create = unsafe extern "system" fn(u64, *const u64, *const c_void, u64) -> i32;
        let (instance, out) = (c.x(0), c.x(3));
        // sType, pNext, flags, then for Win32 the module and the window.
        let info: [u64; 5] = match surface {
            Surface::Win32 { instance: module, window } => [1_000_009_000, 0, 0, module, window],
            Surface::Headless => [1_000_256_000, 0, 0, 0, 0],
        };
        // SAFETY: the host command for this kind of surface.
        let r = unsafe {
            std::mem::transmute::<usize, Create>(host)(instance, info.as_ptr(), std::ptr::null(), out)
        };
        c.set_x(0, r as u32 as u64);
        Ok(())
    })
}

/// Presenting is once a frame, so it is where the window's messages are taken.
/// A closed window reads to the guest as a lost surface.
fn present(surface: Surface, inner: Handler) -> Handler {
    Box::new(move |c| {
        timing::time(&timing::CAP_HOLD, hold);
        let first = FRAMES.fetch_add(1, Ordering::Relaxed) == 0;
        timing::time(&timing::PRESENT, || inner(c))?;
        // The launcher's loading window waits for this line.
        if first {
            println!("first frame");
        }
        timing::frame();
        note_frame();
        // Minimised between acquire and here: the frame is dropped, not the swapchain.
        #[cfg(windows)]
        if c.x(0) as i32 == OUT_OF_DATE && crate::window::minimised() {
            wait_while_minimised();
            c.set_x(0, 0);
        }
        #[cfg(windows)]
        if matches!(surface, Surface::Win32 { .. }) && !crate::window::pump() {
            c.set_x(0, VK_ERROR_SURFACE_LOST_KHR);
        }
        let _ = (surface, VK_ERROR_SURFACE_LOST_KHR);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_frame_does_not_make_the_next_ones_rush() {
        let t = Instant::now();
        let step = Duration::from_millis(10);
        assert_eq!(pace(t + step, t, step), (t + step, t + step * 2));
        assert_eq!(pace(t, t + step * 5, step), (t + step * 5, t + step * 6));
    }
}
