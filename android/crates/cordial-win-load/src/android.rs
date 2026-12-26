//! The Android parts the engine imports: `AAsset*` over the APK's `assets/`,
//! and an `ANativeWindow` that only has a size until the graphics bridge is in
//! this program.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use cordial_guest::{Call, Handler};

use crate::fd;
use crate::guest::{cstr, handler, leak, write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// The window's size since the person last changed it, as two halves; zero
/// until they do.
static RESIZED: AtomicU64 = AtomicU64::new(0);

/// The window is another size now.
pub fn set_size(width: i32, height: i32) {
    RESIZED.store((width as u64) << 32 | height as u64, Ordering::Relaxed);
}

/// The picture's size: the window's, or what `TONIC_WINDOW` asked for it to
/// start as: "1920x1080", or "fullscreen" for the whole of the main screen.
pub fn size() -> (i32, i32) {
    let now = RESIZED.load(Ordering::Relaxed);
    if now != 0 {
        return ((now >> 32) as i32, now as u32 as i32);
    }
    static SIZE: OnceLock<(i32, i32)> = OnceLock::new();
    *SIZE.get_or_init(|| {
        let asked = std::env::var("TONIC_WINDOW").unwrap_or_default();
        #[cfg(windows)]
        if asked == "fullscreen" {
            use windows_sys::Win32::UI::HiDpi::{
                SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            };
            use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
            // SAFETY: a setting of this process, then plain queries.
            let screen = unsafe {
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
                (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
            };
            if screen.0 > 0 && screen.1 > 0 {
                // One row past the screen. A window that covers it exactly is
                // taken over by the display driver, which flickers.
                return (screen.0, screen.1 + 1);
            }
        }
        parse_size(&asked).unwrap_or((1280, 720))
    })
}

fn parse_size(s: &str) -> Option<(i32, i32)> {
    let (w, h) = s.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    ((640..=7680).contains(&w) && (360..=4320).contains(&h)).then_some((w, h))
}

static APK: OnceLock<PathBuf> = OnceLock::new();

/// Asset calls the engine finds with `dlsym`.
pub const BY_NAME: [&str; 7] = [
    "AAsset_read",
    "AAsset_seek",
    "AAsset_seek64",
    "AAsset_getLength64",
    "AAsset_getRemainingLength",
    "AAsset_getRemainingLength64",
    "AAsset_openFileDescriptor64",
];

/// The player's files that stand in for some of the APK's.
static OWN: OnceLock<HashMap<String, PathBuf>> = OnceLock::new();

struct Asset {
    /// The player's file it was read from, if it was.
    own: Option<&'static Path>,
    /// How far it has been read.
    at: AtomicUsize,
    data: &'static [u8],
    /// Where the bytes are in the APK, when stored there uncompressed.
    stored_at: Option<u64>,
}

/// Each asset is read once and kept: callers hold the pointer past `close`.
static CACHE: Mutex<Option<HashMap<String, Found>>> = Mutex::new(None);

type Found = (&'static [u8], Option<u64>, Option<&'static Path>);

fn archive() -> Option<zip::ZipArchive<fs::File>> {
    zip::ZipArchive::new(fs::File::open(APK.get()?).ok()?).ok()
}

fn read_asset(name: &str) -> Option<Found> {
    let mut cache = CACHE.lock().ok()?;
    let cache = cache.get_or_insert_with(HashMap::new);
    if let Some(&hit) = cache.get(name) {
        return Some(hit);
    }
    if let Some(file) = OWN.get().and_then(|own| own.get(name)) {
        if let Ok(bytes) = fs::read(file) {
            let hit: Found = (&*Box::leak(bytes.into_boxed_slice()), None, Some(file.as_path()));
            cache.insert(name.to_owned(), hit);
            return Some(hit);
        }
    }
    let mut zip = archive()?;
    let mut entry = zip.by_name(&format!("assets/{name}")).ok()?;
    let stored_at = (entry.compression() == zip::CompressionMethod::Stored).then(|| entry.data_start()).flatten();
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut bytes).ok()?;
    let hit: Found = (&*Box::leak(bytes.into_boxed_slice()), stored_at, None);
    cache.insert(name.to_owned(), hit);
    Some(hit)
}

/// The names under `assets/` in the APK.
pub fn asset_names(apk: &Path) -> Vec<String> {
    let Some(zip) = fs::File::open(apk).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else { return Vec::new() };
    zip.file_names().filter_map(|n| n.ok()?.strip_prefix("assets/").map(String::from)).collect()
}

fn mark(file: &Path) -> Result<String, String> {
    let meta = fs::metadata(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(format!("{} {:?}", meta.len(), meta.modified().ok()))
}

/// Unpacks `assets/` into `dir`, once per APK and set of the player's files:
/// the engine reads much of its content by path.
pub fn extract_assets(apk: &Path, dir: &Path, own: &[(String, PathBuf)]) -> Result<(), String> {
    let _ = APK.set(apk.to_path_buf());
    let _ = OWN.set(own.iter().cloned().collect());
    let mut stamp = mark(apk)?;
    for (name, file) in own {
        stamp.push_str(&format!("\n{name} {}", mark(file)?));
    }
    let marker = dir.join(".extracted");
    if fs::read_to_string(&marker).is_ok_and(|s| s == stamp) {
        return Ok(());
    }
    let mut zip = archive().ok_or_else(|| format!("cannot read {}", apk.display()))?;
    // A file the player has since taken away must not stay behind.
    let _ = fs::remove_file(&marker);
    if dir.is_dir() {
        fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        // `enclosed_name` refuses names that would land outside `dir`.
        let Some(name) = entry.enclosed_name() else { continue };
        let Ok(rel) = name.strip_prefix("assets") else { continue };
        if entry.is_dir() {
            continue;
        }
        let out = dir.join(rel);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        let mut file = fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut entry, &mut file).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    for (name, file) in own {
        // The names are ours or were found inside the player's folder.
        let out = dir.join(name);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::copy(file, &out).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    fs::write(&marker, stamp).map_err(|e| e.to_string())
}

fn answer(f: impl Fn(&Call) -> u64 + Send + Sync + 'static) -> Handler {
    handler(move |c| {
        let v = f(c);
        c.set_x(0, v);
        Ok(())
    })
}

/// # Safety
/// `p` must be an `AAsset*` from `AAssetManager_open` not yet closed.
unsafe fn asset<'a>(p: u64) -> &'a Asset {
    // SAFETY: the caller's.
    unsafe { &*(p as *const Asset) }
}

fn open_descriptor(c: &Call) -> u64 {
    // SAFETY: the guest passes back its own asset.
    let a = unsafe { asset(c.x(0)) };
    let fail = u64::MAX;
    let (at, from) = match (a.own, a.stored_at, APK.get()) {
        (Some(own), _, _) => (0, own),
        (None, Some(at), Some(apk)) => (at, apk.as_path()),
        _ => return fail,
    };
    let Ok(mut file) = fs::File::open(from) else { return fail };
    if file.seek(SeekFrom::Start(at)).is_err() {
        return fail;
    }
    // SAFETY: the guest's two `off_t` out-pointers.
    unsafe {
        write(c.x(1), at as i64);
        write(c.x(2), a.data.len() as i64);
    }
    fd::add(fd::Node::File(file), 0) as u64
}

pub fn find(name: &str) -> Option<Handler> {
    Some(match name {
        // One asset manager and one window in the process; neither is read.
        "AAssetManager_fromJava" => {
            let manager = leak(8);
            answer(move |_| manager)
        }
        "AAssetManager_open" => answer(|c| {
            // SAFETY: the guest's C string.
            let name = unsafe { cstr(c.x(1)) };
            let Some((data, stored_at, own)) = std::str::from_utf8(name).ok().and_then(read_asset) else { return 0 };
            Box::into_raw(Box::new(Asset { own, at: AtomicUsize::new(0), data, stored_at })) as u64
        }),
        // SAFETY (the three below): the guest passes back its own asset.
        "AAsset_getBuffer" => answer(|c| unsafe { asset(c.x(0)) }.data.as_ptr() as u64),
        "AAsset_getLength" | "AAsset_getLength64" => answer(|c| unsafe { asset(c.x(0)) }.data.len() as u64),
        "AAsset_getRemainingLength" | "AAsset_getRemainingLength64" => answer(|c| {
            // SAFETY: as above.
            let a = unsafe { asset(c.x(0)) };
            a.data.len().saturating_sub(a.at.load(Ordering::Relaxed)) as u64
        }),
        "AAsset_read" => answer(|c| {
            // SAFETY: as above.
            let a = unsafe { asset(c.x(0)) };
            let from = a.at.load(Ordering::Relaxed).min(a.data.len());
            let n = (a.data.len() - from).min(c.x(2) as usize);
            // SAFETY: the guest's buffer of x2 bytes.
            unsafe { std::ptr::copy_nonoverlapping(a.data[from..].as_ptr(), c.x(1) as *mut u8, n) };
            a.at.store(from + n, Ordering::Relaxed);
            n as u64
        }),
        "AAsset_seek" | "AAsset_seek64" => answer(|c| {
            // SAFETY: as above.
            let a = unsafe { asset(c.x(0)) };
            let base = match c.x(2) as i32 {
                0 => 0,
                1 => a.at.load(Ordering::Relaxed) as i64,
                2 => a.data.len() as i64,
                _ => return u64::MAX,
            };
            match base.checked_add(c.x(1) as i64).filter(|&to| (0..=a.data.len() as i64).contains(&to)) {
                Some(to) => {
                    a.at.store(to as usize, Ordering::Relaxed);
                    to as u64
                }
                None => u64::MAX,
            }
        }),
        "AAsset_close" => answer(|c| {
            // SAFETY: made by `Box::into_raw` above, closed once.
            drop(unsafe { Box::from_raw(c.x(0) as *mut Asset) });
            0
        }),
        "AAsset_openFileDescriptor" | "AAsset_openFileDescriptor64" => answer(open_descriptor),
        "ANativeWindow_fromSurface" => {
            let window = leak(8);
            answer(move |_| window)
        }
        "ANativeWindow_getWidth" => answer(|_| size().0 as u64),
        "ANativeWindow_getHeight" => answer(|_| size().1 as u64),
        "ANativeWindow_acquire" | "ANativeWindow_release" => answer(|_| 0),
        _ => return None,
    })
}
