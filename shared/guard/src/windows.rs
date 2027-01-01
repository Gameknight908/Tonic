// SPDX-License-Identifier: GPL-3.0-or-later
//! The box itself, and both ends of the pipes through its wall.

use std::ffi::{c_void, OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{FromRawHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::Security::Isolation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ClipCursor, FindWindowExW, GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId,
    IsWindowVisible, MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_SETFOREGROUND, MB_TOPMOST, MB_YESNO, SW_SHOWNORMAL,
};

use crate::{is_effects_request, is_roblox_address, Grant, Hold, Note};

/// The write end for notes to the program outside, and the two ends for the
/// effect downloader (which Fizz's menu reads itself).
const NOTES: &str = "TONIC_NOTES";
const EFFECTS: &str = "TONIC_EFFECTS";
/// Something sealed outside, to check the box can still open a saved sign-in.
const SEALED: &str = "TONIC_CHECK";

const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn last(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

/// A handle that closes itself.
struct Owned(HANDLE);

// SAFETY: kernel handles may be used from any thread.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

/// Whether this process is in the box.
pub fn inside() -> bool {
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let token = Owned(token);
        let (mut is, mut length) = (0u32, 0u32);
        GetTokenInformation(token.0, TokenIsAppContainer, (&raw mut is).cast(), 4, &mut length) != 0 && is != 0
    }
}

// ---- The program outside.

/// What the program outside does for the game.
pub struct Outside {
    /// Discord's line: a place and server, or `None` for the menus.
    pub playing: Box<dyn Fn(Option<(i64, String)>) + Send>,
    /// Where effect packs go.
    pub fizz: PathBuf,
}

/// A program running in the box. It ends if this is dropped, or if the program
/// holding it ends.
pub struct Sandboxed {
    process: Owned,
    id: u32,
    _job: Owned,
}

impl Sandboxed {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Waits for it to end, and says how it did.
    pub fn wait(self) -> u32 {
        let mut code = 1;
        unsafe {
            WaitForSingleObject(self.process.0, INFINITE);
            GetExitCodeProcess(self.process.0, &mut code);
        }
        code
    }
}

/// The box of this name, made the first time.
fn container(name: &str) -> Result<PSID, String> {
    let (name, about) = (wide(name), wide("Keeps Roblox away from the rest of the PC"));
    let mut sid = null_mut();
    let made = unsafe { CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), about.as_ptr(), null(), 0, &mut sid) };
    if made >= 0 {
        return Ok(sid);
    }
    let found = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
    if found >= 0 {
        Ok(sid)
    } else {
        Err(format!("Windows would not make the box ({made:#010x}, {found:#010x})"))
    }
}

/// Whether `acl` already lets `sid` do `mask`, here and (for a folder) below.
unsafe fn has(acl: *const ACL, sid: PSID, mask: u32, folder: bool) -> bool {
    if acl.is_null() {
        return false;
    }
    unsafe {
        (0..u32::from((*acl).AceCount)).any(|i| {
            let mut ace: *mut c_void = null_mut();
            if GetAce(acl, i, &mut ace) == 0 {
                return false;
            }
            let ace = ace.cast::<ACCESS_ALLOWED_ACE>();
            let inherits = u32::from((*ace).Header.AceFlags) & 3;
            (*ace).Header.AceType == 0
                && (*ace).Mask & mask == mask
                && (!folder || inherits == 3)
                && EqualSid((&raw const (*ace).SidStart) as PSID, sid) != 0
        })
    }
}

/// `path` for a Windows call that otherwise stops at 260 letters.
fn long(path: &Path) -> Vec<u16> {
    let text = path.as_os_str();
    let drive = matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)));
    if drive && path.is_absolute() && text.len() >= 240 {
        let mut whole = OsString::from(r"\\?\");
        whole.push(text.to_string_lossy().replace('/', r"\"));
        wide(whole)
    } else {
        wide(text)
    }
}

/// Lets `sid` use one file or folder. A link to somewhere else, or a file with
/// a second name elsewhere, is left alone and not followed: the game may have
/// made it. Says whether it was a real folder.
fn allow_one(path: &Path, sid: PSID, mask: u32) -> Result<bool, String> {
    let failed = |e: String| format!("{}: {e}", path.display());
    unsafe {
        let handle = CreateFileW(
            long(path).as_ptr(),
            READ_CONTROL | WRITE_DAC | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(failed(last("cannot open it")));
        }
        let handle = Owned(handle);
        let mut about: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(handle.0, &mut about) == 0 {
            return Err(failed(last("cannot look at it")));
        }
        if about.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Ok(false);
        }
        let folder = about.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        if !folder && about.nNumberOfLinks > 1 {
            return Ok(false);
        }
        let (mut acl, mut descriptor) = (null_mut(), null_mut());
        let got = GetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut acl,
            null_mut(),
            &mut descriptor,
        );
        if got != 0 {
            return Err(failed(format!("cannot read who may use it ({got})")));
        }
        let result = if has(acl, sid, mask, folder) {
            Ok(folder)
        } else {
            add(handle.0, descriptor, acl, sid, mask, folder).map(|()| folder).map_err(failed)
        };
        LocalFree(descriptor.cast());
        result
    }
}

unsafe fn add(
    handle: HANDLE,
    descriptor: PSECURITY_DESCRIPTOR,
    acl: *mut ACL,
    sid: PSID,
    mask: u32,
    folder: bool,
) -> Result<(), String> {
    unsafe {
        let entry = EXPLICIT_ACCESS_W {
            grfAccessPermissions: mask,
            grfAccessMode: SET_ACCESS,
            grfInheritance: if folder { SUB_CONTAINERS_AND_OBJECTS_INHERIT } else { 0 },
            Trustee: TRUSTEE_W {
                pMultipleTrustee: null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: sid.cast(),
            },
        };
        let mut new = null_mut();
        let made = SetEntriesInAclW(1, &entry, acl, &mut new);
        if made != 0 {
            return Err(format!("cannot add to who may use it ({made})"));
        }
        let (mut control, mut revision) = (0u16, 0u32);
        GetSecurityDescriptorControl(descriptor, &mut control, &mut revision);
        let mut changed: SECURITY_DESCRIPTOR = std::mem::zeroed();
        let at = (&raw mut changed).cast();
        InitializeSecurityDescriptor(at, 1);
        SetSecurityDescriptorDacl(at, 1, new, 0);
        // Kept as it was marked: inherited from above, or cut off from it.
        let mut marks = control & SE_DACL_PROTECTED;
        if control & SE_DACL_AUTO_INHERITED != 0 {
            marks |= SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ;
        }
        SetSecurityDescriptorControl(at, SE_DACL_PROTECTED | SE_DACL_AUTO_INHERITED | SE_DACL_AUTO_INHERIT_REQ, marks);
        // This object alone: nothing is passed down through links.
        let set = SetKernelObjectSecurity(handle, DACL_SECURITY_INFORMATION, at);
        let result = if set != 0 { Ok(()) } else { Err(last("cannot change who may use it")) };
        LocalFree(new.cast());
        result
    }
}

/// Lets `sid` use `grant` and all that is in it now. What is made there later
/// takes the same from its folder; what is moved in later is found next time.
fn allow(grant: &Grant, sid: PSID) -> Result<(), String> {
    // Read and run, or also change and delete.
    let mask = if grant.write { 0x0013_01BF } else { 0x0012_00A9 };
    if grant.write {
        std::fs::create_dir_all(&grant.path).map_err(|e| format!("{}: {e}", grant.path.display()))?;
        // The game could have turned an empty folder of its own into a link.
        let is_link = std::fs::symlink_metadata(&grant.path)
            .is_ok_and(|m| std::os::windows::fs::MetadataExt::file_attributes(&m) & FILE_ATTRIBUTE_REPARSE_POINT != 0);
        if is_link {
            return Err(format!("{} is a link to somewhere else", grant.path.display()));
        }
    } else if !grant.path.exists() {
        return Ok(());
    }
    let mut left = vec![grant.path.clone()];
    while let Some(path) = left.pop() {
        match allow_one(&path, sid, mask) {
            Ok(true) => left.extend(std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| e.path())),
            Ok(false) => {}
            // One odd file is not worth stopping for; the folder itself is.
            Err(e) if path != grant.path => println!("[tonic] sandbox: {e}"),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// `args` as one command line, the way programs built with Microsoft's C read it.
fn command_line(program: &Path, args: &[OsString]) -> Vec<u16> {
    let mut line = Vec::new();
    for arg in std::iter::once(program.as_os_str()).chain(args.iter().map(OsString::as_os_str)) {
        if !line.is_empty() {
            line.push(u16::from(b' '));
        }
        line.push(u16::from(b'"'));
        let mut slashes = 0;
        for c in arg.encode_wide() {
            if c == u16::from(b'\\') {
                slashes += 1;
            } else {
                if c == u16::from(b'"') {
                    line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes + 1));
                }
                slashes = 0;
            }
            line.push(c);
        }
        line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
        line.push(u16::from(b'"'));
    }
    line.push(0);
    line
}

/// This process's environment with `more` over it, as `CreateProcessW` takes it.
fn environment(more: &[(&str, String)]) -> Vec<u16> {
    let mut block = Vec::new();
    let kept = std::env::vars_os()
        .filter(|(name, _)| !more.iter().any(|(n, _)| name.eq_ignore_ascii_case(n)));
    for (name, value) in kept.chain(more.iter().map(|(n, v)| (OsString::from(n), OsString::from(v)))) {
        block.extend(name.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// A pipe, neither end of it passed on yet.
fn pipe() -> Result<(Owned, Owned), String> {
    let (mut read, mut write) = (null_mut(), null_mut());
    if unsafe { CreatePipe(&mut read, &mut write, null(), 0) } == 0 {
        return Err(last("cannot make a pipe"));
    }
    Ok((Owned(read), Owned(write)))
}

/// A copy of `handle` that a new process is given.
fn passed_on(handle: HANDLE) -> Result<Owned, String> {
    let mut copy = null_mut();
    let here = unsafe { GetCurrentProcess() };
    if unsafe { DuplicateHandle(here, handle, here, &mut copy, 0, 1, DUPLICATE_SAME_ACCESS) } == 0 {
        return Err(last("cannot pass a handle on"));
    }
    Ok(Owned(copy))
}

fn file_of(handle: Owned) -> std::fs::File {
    let raw = handle.0 as RawHandle;
    std::mem::forget(handle);
    // SAFETY: ours alone from here.
    unsafe { std::fs::File::from_raw_handle(raw) }
}

/// Starts `program` in the box called `name`, able to use `grants` and the
/// internet. What it prints goes to `output`, or where this program's goes.
pub fn run(
    name: &str,
    program: &Path,
    args: &[OsString],
    more: &[(&str, String)],
    grants: &[Grant],
    output: Option<RawHandle>,
    outside: Outside,
) -> Result<Sandboxed, String> {
    let sid = container(name)?;
    for grant in grants {
        match allow(grant, sid) {
            Ok(()) => {}
            Err(e) if grant.write => return Err(e),
            // Program Files and the like are open to the box as they are.
            Err(e) => println!("[tonic] sandbox: {e}"),
        }
    }

    let (notes_in, notes_out) = pipe()?;
    let (asked_in, asked_out) = pipe()?;
    let (told_in, told_out) = pipe()?;
    // What the game gets: its ends of the pipes, and somewhere to print.
    let notes_out = passed_on(notes_out.0)?;
    let asked_out = passed_on(asked_out.0)?;
    let told_in = passed_on(told_in.0)?;
    let printed = |ours: u32| {
        let handle = output.map_or_else(|| unsafe { GetStdHandle(ours) }, |h| h as HANDLE);
        (!handle.is_null() && handle != INVALID_HANDLE_VALUE).then(|| passed_on(handle)).and_then(Result::ok)
    };
    let (out, err) = (printed(STD_OUTPUT_HANDLE), printed(STD_ERROR_HANDLE));

    let mut env = vec![
        (NOTES, (notes_out.0 as usize).to_string()),
        (EFFECTS, format!("{},{}", asked_out.0 as usize, told_in.0 as usize)),
        (SEALED, seal(b"tonic").unwrap_or_default()),
    ];
    // Temporary files go in the game's own folder.
    if let Some(own) = grants.iter().find(|g| g.write) {
        let tmp = own.path.join("tmp");
        if std::fs::create_dir_all(&tmp).is_ok() {
            let tmp = tmp.to_string_lossy().into_owned();
            env.extend([("TEMP", tmp.clone()), ("TMP", tmp)]);
        }
    }
    env.extend(more.iter().cloned());
    let block = environment(&env);

    // The internet, and nothing else: not even the home network.
    let mut internet = null_mut();
    if unsafe { ConvertStringSidToSidW(wide("S-1-15-3-1").as_ptr(), &mut internet) } == 0 {
        return Err(last("cannot name the internet permission"));
    }
    let mut may = [SID_AND_ATTRIBUTES { Sid: internet, Attributes: 4 }];
    let mut capabilities =
        SECURITY_CAPABILITIES { AppContainerSid: sid, Capabilities: may.as_mut_ptr(), CapabilityCount: 1, Reserved: 0 };

    let mut handles = vec![notes_out.0, asked_out.0, told_in.0];
    handles.extend([&out, &err].into_iter().flatten().map(|h| h.0));

    let mut size = 0;
    unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size) };
    // Room in whole words, so that it lines up.
    let mut room = vec![0usize; size.div_ceil(size_of::<usize>())];
    let list = room.as_mut_ptr().cast();
    let job = Owned(unsafe { CreateJobObjectW(null(), null()) });
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    unsafe {
        if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
            return Err(last("cannot describe the box"));
        }
        let described = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            (&raw mut capabilities).cast(),
            size_of::<SECURITY_CAPABILITIES>(),
            null_mut(),
            null(),
        ) != 0
            && UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                size_of_val(handles.as_slice()),
                null_mut(),
                null(),
            ) != 0;
        if !described {
            let e = last("cannot describe the box");
            DeleteProcThreadAttributeList(list);
            return Err(e);
        }
        let mut start: STARTUPINFOEXW = std::mem::zeroed();
        start.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdOutput = out.as_ref().map_or(null_mut(), |h| h.0);
        start.StartupInfo.hStdError = err.as_ref().map_or(null_mut(), |h| h.0);
        start.lpAttributeList = list;
        let mut line = command_line(program, args);
        // A folder the box may stand in: its own.
        let home = program.parent().map(wide);
        let started = CreateProcessW(
            wide(program).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | CREATE_NO_WINDOW_FLAG,
            block.as_ptr().cast(),
            home.as_ref().map_or(null(), |h| h.as_ptr()),
            &start.StartupInfo,
            &mut info,
        );
        let e = last("cannot start it in the box");
        DeleteProcThreadAttributeList(list);
        LocalFree(internet.cast());
        if started == 0 {
            return Err(e);
        }
        // It ends with this program.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let held = SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ) != 0
            && AssignProcessToJobObject(job.0, info.hProcess) != 0;
        if !held {
            println!("[tonic] sandbox: {}", last("it will not be closed along with Tonic"));
        }
        ResumeThread(info.hThread);
        CloseHandle(info.hThread);
    }

    let notes = file_of(notes_in);
    let Outside { playing, fizz } = outside;
    let pointer = pointer_for(info.dwProcessId);
    std::thread::spawn(move || notes_from(notes, &*playing, &pointer));
    let (asked, told) = (file_of(asked_in), file_of(told_out));
    std::thread::spawn(move || downloads(asked, told, &fizz));
    Ok(Sandboxed { process: Owned(info.hProcess), id: info.dwProcessId, _job: job })
}

/// Lines from the game, none longer than an address with room to spare.
fn lines(from: std::fs::File, mut each: impl FnMut(&str)) {
    let mut reader = BufReader::new(from);
    let mut line = Vec::new();
    loop {
        line.clear();
        match std::io::Read::take(&mut reader, 65_536).read_until(b'\n', &mut line) {
            Ok(1..) => {}
            _ => return,
        }
        if line.pop() == Some(b'\n') {
            if let Ok(text) = std::str::from_utf8(&line) {
                each(text.trim_end_matches('\r'));
            }
        }
    }
}

fn notes_from(from: std::fs::File, playing: &dyn Fn(Option<(i64, String)>), pointer: &Sender<Hold>) {
    let mut opened: Option<Instant> = None;
    lines(from, |line| match Note::read(line) {
        Some(Note::Playing { place, server }) => playing(Some((place, server))),
        Some(Note::Menus) => playing(None),
        Some(Note::Pointer(hold)) => drop(pointer.send(hold)),
        Some(Note::Browse(url)) => {
            // Not a flood of tabs or of questions.
            if opened.is_none_or(|at| at.elapsed() >= Duration::from_secs(3)) {
                browse(&url);
                opened = Some(Instant::now());
            }
        }
        None => {}
    });
}

/// Keeps the pointer still while the game asks. Only on the game's own window
/// and only while that is in front, so the game can never trap it elsewhere.
fn pointer_for(game: u32) -> Sender<Hold> {
    let (ask, asked) = channel();
    std::thread::spawn(move || {
        // Screen places as they are, however the display is scaled.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let (mut wanted, mut held) = (Hold::Free, None::<RECT>);
        loop {
            // Windows lets go when windows change, so keep at it while asked.
            let next = if wanted == Hold::Free {
                asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
            } else {
                asked.recv_timeout(Duration::from_millis(10))
            };
            match next {
                Ok(how) => wanted = how,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let front = (wanted != Hold::Free).then(|| in_front(game)).flatten();
            let at = front.filter(|&window| !page_over(window)).and_then(|window| match wanted {
                // Found afresh each time, to follow the window.
                Hold::Centre => spot(window, true),
                _ => held.or_else(|| spot(window, false)),
            });
            match &at {
                // Keeping it to one point also moves it there.
                Some(point) => unsafe { ClipCursor(point) },
                None if held.is_some() => unsafe { ClipCursor(null()) },
                None => 0,
            };
            held = at;
        }
        if held.is_some() {
            unsafe { ClipCursor(null()) };
        }
    });
    ask
}

/// The window in front, if it is the game's.
fn in_front(game: u32) -> Option<HWND> {
    let (window, mut owner) = (unsafe { GetForegroundWindow() }, 0);
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    (owner == game).then_some(window)
}

/// Whether a web page covers `window`, which then needs the pointer.
fn page_over(window: HWND) -> bool {
    ["TonicWeb", "CordialWinPage"].iter().any(|class| {
        let page = unsafe { FindWindowExW(window, null_mut(), wide(class).as_ptr(), null()) };
        !page.is_null() && unsafe { IsWindowVisible(page) } != 0
    })
}

/// The one point to hold the pointer on: the middle of `window`'s inside if
/// asked for or if the pointer is not over that, else where the pointer is.
fn spot(window: HWND, middle: bool) -> Option<RECT> {
    unsafe {
        let (mut inside, mut corner, mut at): (RECT, POINT, POINT) = std::mem::zeroed();
        if GetClientRect(window, &mut inside) == 0 || ClientToScreen(window, &mut corner) == 0 || GetCursorPos(&mut at) == 0 {
            return None;
        }
        let (x, y) = (at.x - corner.x, at.y - corner.y);
        if middle || x < 0 || y < 0 || x >= inside.right || y >= inside.bottom {
            at = POINT { x: corner.x + inside.right / 2, y: corner.y + inside.bottom / 2 };
        }
        Some(RECT { left: at.x, top: at.y, right: at.x + 1, bottom: at.y + 1 })
    }
}

/// Opens Roblox's own pages; asks the person first about any other.
fn browse(url: &str) {
    if !is_roblox_address(url) {
        let text = wide(format!("Roblox wants to open this page in your browser:\n\n{url}\n\nOpen it?"));
        let flags = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND;
        if unsafe { MessageBoxW(null_mut(), text.as_ptr(), wide("Tonic").as_ptr(), flags) } != IDYES {
            return;
        }
    }
    unsafe { ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

/// Whether anything at or under `folder` leads somewhere else.
fn has_links(folder: &Path) -> bool {
    let Ok(about) = std::fs::symlink_metadata(folder) else { return false };
    if std::os::windows::fs::MetadataExt::file_attributes(&about) & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return true;
    }
    about.is_dir() && std::fs::read_dir(folder).into_iter().flatten().flatten().any(|e| has_links(&e.path()))
}

/// Runs this program's effect downloader (`--effects`) for the menu in the
/// game, which may not start it itself.
fn downloads(asked: std::fs::File, mut told: std::fs::File, fizz: &Path) {
    lines(asked, |line| {
        let args: Vec<&str> = line.split('\t').collect();
        let mut code = 1;
        if !is_effects_request(&args) {
            let _ = writeln!(told, "failed\tTonic refused that request.");
        } else if has_links(fizz) {
            // The game can write there, and this would follow it out.
            let _ = writeln!(told, "failed\tThe shader folder holds a link, so nothing was changed.");
        } else if let Ok(program) = std::env::current_exe() {
            let mut run = Command::new(program);
            run.arg("--effects").args(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
            std::os::windows::process::CommandExt::creation_flags(&mut run, CREATE_NO_WINDOW_FLAG);
            if let Ok(mut child) = run.spawn() {
                if let Some(out) = child.stdout.take() {
                    for line in BufReader::new(out).lines().map_while(Result::ok) {
                        let _ = writeln!(told, "{line}");
                    }
                }
                code = i32::from(!child.wait().is_ok_and(|s| s.success()));
            }
        }
        let _ = writeln!(told, "end\t{code}");
    });
}

// ---- The game, inside.

/// Sends a note to the program outside. False when there is none.
pub fn send(note: &Note) -> bool {
    let Some(handle) = std::env::var(NOTES).ok().and_then(|h| h.parse::<usize>().ok()) else { return false };
    let line = format!("{}\n", note.line());
    let mut written = 0;
    // One write, so that two threads' notes do not mix.
    unsafe {
        WriteFile(handle as HANDLE, line.as_ptr(), line.len() as u32, &mut written, null_mut()) != 0
            && written as usize == line.len()
    }
}

/// `plain`, sealed to this Windows account, as hex.
fn seal(plain: &[u8]) -> Option<String> {
    let given = CRYPT_INTEGER_BLOB { cbData: plain.len() as u32, pbData: plain.as_ptr().cast_mut() };
    let mut made = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let done = unsafe {
        CryptProtectData(&given, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut made)
    };
    if done == 0 {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(made.pbData, made.cbData as usize) };
    let hex = bytes.iter().map(|b| format!("{b:02x}")).collect();
    unsafe { LocalFree(made.pbData.cast()) };
    Some(hex)
}

fn opens(hex: &str) -> bool {
    let bytes: Option<Vec<u8>> =
        (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else { return false };
    let given = CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
    let mut made = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let done = unsafe {
        CryptUnprotectData(&given, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut made)
    };
    if done != 0 {
        unsafe { LocalFree(made.pbData.cast()) };
    }
    done != 0
}

/// Tries the walls from inside and prints what it found, for the log.
pub fn report_walls() {
    println!("[tonic] sandbox: on");
    let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) else { return };
    let look = |what: &str, at: PathBuf| {
        let found = match std::fs::read_dir(at) {
            Ok(_) => "CAN BE READ",
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "not there",
            Err(_) => "blocked",
        };
        println!("[tonic] sandbox check: {what}: {found}");
    };
    look("Edge data", home.join(r"AppData\Local\Microsoft\Edge\User Data"));
    look("Chrome data", home.join(r"AppData\Local\Google\Chrome\User Data"));
    look("Documents", home.join("Documents"));
    let startup = home.join(r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\tonic-check.tmp");
    let found = match std::fs::File::create_new(&startup) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&startup);
            "CAN BE WRITTEN"
        }
        Err(_) => "blocked",
    };
    println!("[tonic] sandbox check: startup folder: {found}");
    let sealed = std::env::var(SEALED).is_ok_and(|hex| opens(&hex));
    println!("[tonic] sandbox check: saved sign-in can be opened: {}", if sealed { "yes" } else { "NO" });
}

/// Whether this process can start Windows' command prompt, which is what an
/// attack reaches for. When it cannot, says what stopped it.
fn can_start_a_program() -> Result<(), String> {
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let program = root.join(r"System32\cmd.exe");
    // Not `command_line`: cmd does not understand a quoted "/c".
    let mut line = wide(format!(r#""{}" /d /c exit 0"#, program.display()));
    unsafe {
        let mut start: STARTUPINFOW = std::mem::zeroed();
        start.cb = size_of::<STARTUPINFOW>() as u32;
        let mut info: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessW(
            wide(&program).as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW_FLAG,
            null(),
            null(),
            &start,
            &mut info,
        ) != 0;
        if !started {
            return Err(last("CreateProcessW"));
        }
        // A full job can let it start and end it at once.
        let mut code = 1;
        WaitForSingleObject(info.hProcess, 10_000);
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hThread);
        CloseHandle(info.hProcess);
        if code == 0 { Ok(()) } else { Err(format!("it ended with code {code:#x}")) }
    }
}

/// From here on this process starts no programs, and cannot take that back.
/// Call once whatever it needs running is running. Prints whether it holds.
/// With `before`, first says whether it could until now, so that a later
/// "blocked" is known to be this and not the box.
pub fn block_new_programs(before: bool) {
    if before {
        let found = can_start_a_program().map_or_else(|why| format!("blocked ({why})"), |()| "possible".into());
        println!("[tonic] sandbox check: starting a program, before the lock: {found}");
    }
    let policy = 1u32;
    let by_policy = unsafe { SetProcessMitigationPolicy(ProcessChildProcessPolicy, (&raw const policy).cast(), 4) } != 0;
    // A second lock: a job that holds this process and no more.
    let by_job = unsafe {
        let job = CreateJobObjectW(null(), null());
        let mut limits: JOBOBJECT_BASIC_LIMIT_INFORMATION = std::mem::zeroed();
        limits.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        limits.ActiveProcessLimit = 1;
        !job.is_null()
            && SetInformationJobObject(
                job,
                JobObjectBasicLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ) != 0
            && AssignProcessToJobObject(job, GetCurrentProcess()) != 0
    };
    let after = can_start_a_program().map_or_else(|why| format!("blocked ({why})"), |()| "STILL POSSIBLE".into());
    println!("[tonic] sandbox check: starting a program: {after} (policy {by_policy}, job {by_job})");
}
