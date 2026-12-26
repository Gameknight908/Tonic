// SPDX-License-Identifier: GPL-3.0-or-later
//! Picks what Roblox draws with: Metal on Vulkan where Vulkan 1.3 works,
//! OpenGL otherwise, or whichever the `graphics.renderer` setting names.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

static CHOSEN: OnceLock<&str> = OnceLock::new();

/// What the frames are drawn with, for the log.
pub fn name() -> &'static str {
    CHOSEN.get().copied().unwrap_or("OpenGL")
}

/// Decides, says why in the log, and returns whether Metal is to be offered.
/// `asked` is "auto", "metal" or "opengl".
pub fn choose(asked: &str) -> bool {
    let found = match asked {
        "opengl" => Err("the renderer setting is OpenGL".to_owned()),
        // Asked for by name, a software Vulkan will do.
        _ => check(asked == "metal"),
    };
    match found {
        Ok(gpu) => {
            println!("[tonic] renderer: Metal on Vulkan, {gpu}");
            let _ = CHOSEN.set("Metal");
            true
        }
        Err(why) => {
            println!("[tonic] renderer: OpenGL, as {why}");
            let _ = CHOSEN.set("OpenGL");
            false
        }
    }
}

/// The graphics card Metal would use, if everything it needs is here.
fn check(software_will_do: bool) -> Result<String, String> {
    // The shader translator: LLVM, which needs Microsoft's C++ runtime.
    let llvm = crate::dl::beside_program("libLLVM.dll");
    let wide: Vec<u16> = llvm.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    };
    let search = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;
    if unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), search) }.is_null() {
        let missing = if llvm.is_file() {
            "libLLVM.dll did not load (install Microsoft's Visual C++ 2015-2022 x64 runtime)"
        } else {
            "libLLVM.dll is not beside the program"
        };
        return Err(missing.to_owned());
    }
    unsafe { vulkan(software_will_do) }
}

type Proc = unsafe extern "system" fn();
type GetProc = unsafe extern "system" fn(*mut c_void, *const c_char) -> Option<Proc>;

/// The head of VkPhysicalDeviceProperties; the driver writes the rest, which is
/// under 1 KiB, into the space after.
#[repr(C, align(8))]
struct Properties {
    api_version: u32,
    driver_version: u32,
    vendor: u32,
    device: u32,
    kind: u32,
    name: [c_char; 256],
    rest: [u64; 256],
}

#[repr(C)]
struct ApplicationInfo {
    kind: u32,
    next: *const c_void,
    name: *const c_char,
    version: u32,
    engine: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct InstanceInfo {
    kind: u32,
    next: *const c_void,
    flags: u32,
    application: *const ApplicationInfo,
    layer_count: u32,
    layers: *const *const c_char,
    extension_count: u32,
    extensions: *const *const c_char,
}

const VULKAN_1_3: u32 = (1 << 22) | (3 << 12);
const CPU_DEVICE: u32 = 4;
const DISCRETE_DEVICE: u32 = 2;

fn version(v: u32) -> String {
    format!("{}.{}.{}", v >> 22 & 0x7f, v >> 12 & 0x3ff, v & 0xfff)
}

unsafe fn vulkan(software_will_do: bool) -> Result<String, String> {
    unsafe {
        let name: Vec<u16> = "vulkan-1.dll".encode_utf16().chain([0]).collect();
        let library = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if library.is_null() {
            return Err("there is no Vulkan on this PC (vulkan-1.dll)".into());
        }
        let get = GetProcAddress(library, c"vkGetInstanceProcAddr".as_ptr().cast())
            .ok_or("vulkan-1.dll is not a Vulkan loader")?;
        let get: GetProc = std::mem::transmute(get);
        let function = |instance: *mut c_void, name: &CStr| {
            get(instance, name.as_ptr()).ok_or_else(|| format!("Vulkan has no {}", name.to_string_lossy()))
        };
        let create: unsafe extern "system" fn(*const InstanceInfo, *const c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(function(std::ptr::null_mut(), c"vkCreateInstance")?);
        let application = ApplicationInfo {
            kind: 0,
            next: std::ptr::null(),
            name: c"Tonic".as_ptr(),
            version: 0,
            engine: std::ptr::null(),
            engine_version: 0,
            api_version: VULKAN_1_3,
        };
        let info = InstanceInfo {
            kind: 1,
            next: std::ptr::null(),
            flags: 0,
            application: &application,
            layer_count: 0,
            layers: std::ptr::null(),
            extension_count: 0,
            extensions: std::ptr::null(),
        };
        let mut instance = std::ptr::null_mut();
        let result = create(&info, std::ptr::null(), &mut instance);
        if result != 0 {
            return Err(format!("Vulkan would not start (vkCreateInstance {result})"));
        }
        let list: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(function(instance, c"vkEnumeratePhysicalDevices")?);
        let properties: unsafe extern "system" fn(*mut c_void, *mut Properties) =
            std::mem::transmute(function(instance, c"vkGetPhysicalDeviceProperties")?);
        let destroy: unsafe extern "system" fn(*mut c_void, *const c_void) =
            std::mem::transmute(function(instance, c"vkDestroyInstance")?);
        let mut count = 16u32;
        let mut devices = [std::ptr::null_mut(); 16];
        list(instance, &mut count, devices.as_mut_ptr());
        let mut best: Option<(u32, String)> = None;
        for &device in devices.iter().take(count as usize) {
            let mut found: Box<Properties> = Box::new(std::mem::zeroed());
            properties(device, &mut *found);
            if found.api_version < VULKAN_1_3 || (found.kind == CPU_DEVICE && !software_will_do) {
                continue;
            }
            let rank = match found.kind {
                DISCRETE_DEVICE => 0,
                CPU_DEVICE => 2,
                _ => 1,
            };
            if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                let gpu = CStr::from_ptr(found.name.as_ptr()).to_string_lossy();
                best = Some((rank, format!("{gpu} (Vulkan {})", version(found.api_version))));
            }
        }
        destroy(instance, std::ptr::null());
        best.map(|(_, gpu)| gpu).ok_or_else(|| "no graphics card here has Vulkan 1.3".into())
    }
}
