//! `Tonic.exe`: get Roblox once, then run it in the Android client, a program
//! of its own whose output goes to a log, so that a crash still ends
//! with a message that names the log.
//!
//! `CORDIAL_WIN_QUIET` leaves out the message box, for runs nobody watches.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::thread::JoinHandle;
use std::time::Instant;

use cordial_update::provider::{self, Cancel, Progress, Want};
use serde_json::Value;

use crate::console;
use crate::launcher::{self, Choice, Loader, Waited};
use crate::{mac, paths};
use crate::settings::{Settings, PROFILES};
use crate::update;
use crate::{i18n, installer};

/// The engine and the base APK from an earlier run.
fn installed(record: &Path) -> Option<(PathBuf, PathBuf)> {
    let text = fs::read_to_string(record).ok()?;
    let mut lines = text.lines().map(PathBuf::from);
    let (library, apk) = (lines.next()?, lines.next()?);
    (library.is_file() && apk.is_file()).then_some((library, apk))
}

fn write_record(record: &Path, (library, apk): &(PathBuf, PathBuf)) -> Result<(), String> {
    fs::write(record, format!("{}\n{}\n", library.display(), apk.display()))
        .map_err(|e| format!("{}: {e}", record.display()))
}

/// What a step is doing, and how far along in percent if that is known.
type Say<'a> = &'a dyn Fn(&str, Option<u8>);

/// Runs `work` with the loading window saying how it goes, or without one in a
/// console.
fn during<T: Send>(loader: Option<&Loader>, cancel: &Cancel, work: impl FnOnce(Say) -> T + Send) -> T {
    match loader {
        Some(loader) => loader.during(cancel, work),
        None => work(&|text, percent| {
            console::reopen();
            match percent {
                Some(percent) => print!("\r  {text} {percent}%   "),
                None => println!("\n{text}"),
            }
            let _ = std::io::stdout().flush();
        }),
    }
}

/// Download the Roblox the mirror has now into `roblox`.
fn download(roblox: &Path, cancel: &Cancel, say: Say) -> Result<(PathBuf, PathBuf), String> {
    let into = roblox.join("apk");
    fs::create_dir_all(&into).map_err(|e| format!("{}: {e}", into.display()))?;
    say("Downloading Roblox", None);
    let mut shown = None;
    let mut progress = |p: Progress| match p {
        Progress::Fetching { done, total: Some(total), .. } if total > 0 => {
            let percent = done * 100 / total;
            if shown != Some(percent) {
                shown = Some(percent);
                say("Downloading Roblox", Some(percent.min(100) as u8));
            }
        }
        Progress::Verifying { .. } => say("Checking Roblox's signature", None),
        _ => {}
    };
    // The archive is refused unless Roblox's own signature verifies.
    let got = provider::obtain(Some("apkpure"), Want::Newest, cancel, &into, &mut progress)
        .map_err(|e| format!("the download failed: {e:?}"))?;
    let library = cordial_update::apk::extract(
        &got.archives.split,
        "lib/arm64-v8a/libroblox.so",
        &roblox.join("lib").join("arm64-v8a"),
    )
    .map_err(|e| format!("downloaded, but the engine could not be unpacked: {e}"))?;
    Ok((library, got.archives.base))
}

/// Which newer Roblox to leave alone: one that did not start with this build.
fn refused(roblox: &Path) -> String {
    fs::read_to_string(roblox.join("refused.txt")).unwrap_or_default()
}

fn refusal(version: &str) -> String {
    format!("{version} {}", update::BUILD.unwrap_or("local"))
}

/// Remove the downloads of updates that neither record names any more.
fn tidy(roblox: &Path) {
    let kept: Vec<PathBuf> = ["installed.txt", "previous.txt"]
        .iter()
        .filter_map(|r| installed(&roblox.join(r)))
        .map(|(library, _)| library)
        .collect();
    let Ok(versions) = fs::read_dir(roblox.join("versions")) else { return };
    for dir in versions.flatten().map(|e| e.path()) {
        if !kept.iter().any(|library| library.starts_with(&dir)) {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Fetch a newer Roblox if there is one, keeping the old one beside it. The
/// new version's name, or nothing when what is installed stays.
fn update_roblox(roblox: &Path, cancel: &Cancel, say: Say) -> Option<String> {
    let record = roblox.join("installed.txt");
    let old = installed(&record)?;
    say("Checking for a new Roblox", None);
    let version = update::newer_roblox(&roblox_version(&record))?;
    if refused(roblox).trim() == refusal(&version) {
        return None;
    }
    println!("Roblox {version} is out.");
    let got = download(&roblox.join("versions").join(&version), cancel, say)
        .and_then(|new| write_record(&roblox.join("previous.txt"), &old).map(|()| new))
        .and_then(|new| write_record(&record, &new));
    match got {
        Ok(()) => Some(version),
        Err(e) => {
            println!("{e}\nStarting the version already here.");
            None
        }
    }
}

/// The version of the engine an earlier run downloaded, or nothing.
fn roblox_version(record: &Path) -> String {
    installed(record)
        .and_then(|(library, _)| library.parent().and_then(cordial_update::engine::installed_version))
        .unwrap_or_default()
}

/// One started copy of Roblox and what to look at when it ends.
struct Run {
    child: Child,
    /// The version just downloaded for it, if one was.
    updated: Option<String>,
    started: Instant,
    log: PathBuf,
}

enum Ended {
    Fine,
    /// The new Roblox fell over at once and the old one is back.
    PutBack,
    Failed(String, PathBuf),
}

impl Run {
    fn wait(mut self, roblox: &Path) -> Result<Ended, String> {
        let status = self.child.wait().map_err(|e| format!("could not wait for Roblox: {e}"))?;
        // A Roblox that was just fetched and falls over at once is put back.
        let young = self.started.elapsed().as_secs() < 120;
        if let Some(version) = self.updated.filter(|_| !status.success() && young) {
            if let Some(previous) = installed(&roblox.join("previous.txt")) {
                println!("Roblox {version} did not start; going back to the one before.");
                let _ = fs::copy(&self.log, self.log.with_file_name("tonic-update.log"));
                write_record(&roblox.join("installed.txt"), &previous)?;
                let _ = fs::write(roblox.join("refused.txt"), refusal(&version));
                return Ok(Ended::PutBack);
            }
        }
        Ok(if status.success() {
            Ended::Fine
        } else {
            Ended::Failed(stopped_with(status), self.log)
        })
    }
}

/// The account to start: the one chosen, or with several copies allowed the
/// next one free.
fn free_account(chosen: u32, several: bool, busy: impl Fn(u32) -> bool) -> Option<u32> {
    if !busy(chosen) {
        return Some(chosen);
    }
    several.then(|| (1..=PROFILES).find(|&n| !busy(n))).flatten()
}

fn in_use(account: u32) -> bool {
    paths::held(&paths::account_dir(account))
}

/// Why no account is free to start.
fn all_taken(several: bool) -> &'static str {
    if several {
        "Every account is already running."
    } else {
        "This account is already running.\n\nTurn on Multi instance in Settings, on the Tonic tab, to run more than one."
    }
}

/// The Android client, in the `android` folder beside this program.
fn client() -> Result<PathBuf, String> {
    std::env::current_exe()
        .ok()
        .and_then(|me| Some(me.parent()?.join("android").join("TonicAndroid.exe")))
        .filter(|program| program.is_file())
        .ok_or_else(|| "The Android client is not here. build.ps1 puts it in an android folder beside Tonic.exe.".into())
}

fn launch(settings: &Settings, account: u32, (library, apk): &(PathBuf, PathBuf), log: &Path) -> Result<Child, String> {
    // The run before this one is kept, to compare with.
    let _ = fs::rename(log, log.with_extension("previous.log"));
    let out = fs::File::create(log).map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let mut run = Command::new(client()?);
    settings.for_android(account).apply(&mut run);
    if account > 1 {
        run.env("CORDIAL_WIN_DATA", paths::account_dir(account));
    }
    console::none_for(&mut run);
    run.arg(library).arg(apk).stdout(out).stderr(err).spawn().map_err(|e| format!("could not start: {e}"))
}

fn start() -> Result<(), (String, Option<PathBuf>)> {
    let fail = |e: String| (e, None);
    let base = paths::base();
    let (roblox, logs) = (base.join("roblox"), base.join("logs"));
    let record = roblox.join("installed.txt");
    let unwatched = std::env::var_os("CORDIAL_WIN_QUIET").is_some();
    let running = (1..=PROFILES).any(|n| in_use(n) || mac::in_use(n));
    if !unwatched && !running && !Settings::load().off("update_app") {
        if update::this_program() {
            return Ok(());
        }
        update::shader_add_on();
    }
    let mut settings = Settings::load();
    let mut wanted = launcher::asked_for() || !settings.on("skip_launcher");
    // A run nobody watches goes straight on, unless it is there to see the window.
    if unwatched && std::env::var_os("CORDIAL_WIN_LAUNCHER_SECONDS").is_none() {
        wanted = false;
    }
    // Copies still running behind the window, when several are allowed.
    let mut others: Vec<(u32, JoinHandle<()>)> = Vec::new();
    let mut macs: Vec<(u32, JoinHandle<()>)> = Vec::new();
    loop {
        // Again after a download, whose console has no more to say.
        if !unwatched || std::env::var_os("CORDIAL_WIN_LAUNCHER_SECONDS").is_some() {
            console::close_if_ours();
        }
        // The account the window asked for by number, if it did.
        let mut exact = None;
        if wanted {
            let apk = installed(&record).map(|(_, apk)| apk);
            match launcher::show(&mut settings, &roblox_version(&record), apk.as_deref()) {
                Ok(Choice::Play(asked)) => exact = asked,
                Ok(Choice::PlayMac(asked)) => {
                    let several = settings.on("multi_instance");
                    macs.retain(|(_, waiting)| !waiting.is_finished());
                    let taken = |n: u32| macs.iter().any(|(a, _)| *a == n) || mac::in_use(n);
                    let account = match asked {
                        Some(n) => (!taken(n)).then_some(n),
                        None => free_account(settings.mac_profile(), several, taken),
                    };
                    let Some(account) = account else {
                        match asked {
                            Some(n) => tell(&said("Account {} is already running.").replace("{}", &n.to_string())),
                            None => tell(&said(all_taken(several))),
                        }
                        continue;
                    };
                    let shaders = settings.account_option("mac", account, "shaders").and_then(Value::as_bool);
                    let renderer = settings.account_option("mac", account, "renderer").and_then(Value::as_str);
                    crate::shaders::choose(settings.word("shader_key"), settings.word("language"));
                    let (mut child, log) = match mac::launch(account, shaders, renderer) {
                        Ok(started) => started,
                        Err(e) => {
                            tell(&e);
                            continue;
                        }
                    };
                    // The same loading window as Android's, until the game has one.
                    if let Some(loader) = Loader::open(&settings, "Starting Roblox", "Cancel") {
                        let said = || mac::progress(&String::from_utf8_lossy(&fs::read(&log).unwrap_or_default()));
                        if loader.wait(&mut child, None, "Starting Roblox", &said) == Waited::Cancelled {
                            // This program started it just now, so it may stop it.
                            mac::stop(&mut child);
                            continue;
                        }
                    }
                    let mut watch = move || match child.wait() {
                        Ok(status) if !status.success() => {
                            tell(&send_this(&stopped_with(status), &log))
                        }
                        Ok(_) => {}
                        Err(e) => tell(&format!("could not wait for Roblox: {e}")),
                    };
                    if several {
                        // Straight back to the window, for the next one.
                        macs.push((account, std::thread::spawn(watch)));
                        continue;
                    }
                    watch();
                    if settings.on("reopen_after_game") {
                        continue;
                    }
                    break;
                }
                Ok(Choice::Quit) => break,
                // The game still runs on a computer that cannot show the window.
                Err(e) => println!("{e}"),
            }
        }
        for dir in [&roblox, &logs] {
            fs::create_dir_all(dir).map_err(|e| fail(format!("{}: {e}", dir.display())))?;
        }
        let several = settings.on("multi_instance");
        others.retain(|(_, waiting)| !waiting.is_finished());
        let taken = |n: u32| others.iter().any(|(a, _)| *a == n) || in_use(n);
        let account = match exact {
            Some(n) => (!taken(n)).then_some(n),
            None => free_account(settings.profile(), several, taken),
        };
        let Some(account) = account else {
            let why = if exact.is_some() { "That account is already running." } else { all_taken(several) };
            if unwatched || !wanted {
                return Err(fail(why.to_owned()));
            }
            tell(&said(why));
            continue;
        };
        // A Roblox that is in use stays where it is.
        let alone = !(1..=PROFILES).any(taken);
        let loader = if unwatched { None } else { Loader::open(&settings, "Starting Roblox", "Cancel") };
        let cancel = Cancel::new();
        let stopped = || loader.as_ref().is_some_and(Loader::cancelled);
        let updated = if unwatched || !alone || settings.off("update_roblox") {
            None
        } else {
            during(loader.as_ref(), &cancel, |say| update_roblox(&roblox, &cancel, say))
        };
        // Stopped from the loading window: back to the menu, or out.
        if stopped() {
            if wanted {
                continue;
            }
            break;
        }
        let found = match installed(&record) {
            Some(found) => found,
            None => match during(loader.as_ref(), &cancel, |say| download(&roblox, &cancel, say)) {
                Ok(got) => {
                    write_record(&record, &got).map_err(fail)?;
                    got
                }
                Err(_) if stopped() && wanted => continue,
                Err(_) if stopped() => break,
                Err(e) => return Err(fail(e)),
            },
        };
        let log = logs.join(if account == 1 { "tonic.log".into() } else { format!("tonic-{account}.log") });
        println!("Starting Roblox. Close its window to stop.\nLog: {}", log.display());
        console::close_if_ours();
        let mut child = launch(&settings, account, &found, &log).map_err(fail)?;
        let started = Instant::now();
        if let Some(loader) = &loader {
            if loader.wait(&mut child, Some(&log), "Starting Roblox", &|| None) == Waited::Cancelled {
                // This program started it just now, so it may stop it.
                let _ = child.kill();
                let _ = child.wait();
                if wanted {
                    continue;
                }
                break;
            }
        }
        drop(loader);
        let run = Run { child, updated, started, log };
        if several && wanted {
            // Straight back to the window, for the next one.
            let roblox = roblox.clone();
            let waiting = std::thread::spawn(move || match run.wait(&roblox) {
                Ok(Ended::Failed(why, log)) => tell(&send_this(&why, &log)),
                Ok(_) => {}
                Err(e) => tell(&e),
            });
            others.push((account, waiting));
            continue;
        }
        match run.wait(&roblox).map_err(fail)? {
            Ended::PutBack => {
                wanted = false;
                continue;
            }
            Ended::Failed(why, log) => return Err((why, Some(log))),
            Ended::Fine => {}
        }
        if alone {
            tidy(&roblox);
        }
        if unwatched || !settings.on("reopen_after_game") {
            break;
        }
        wanted = true;
    }
    // Stay behind, unseen, to say so if one of them falls over.
    for (_, waiting) in others.into_iter().chain(macs) {
        let _ = waiting.join();
    }
    Ok(())
}

/// `english` in the chosen language, for a message box.
fn said(english: &str) -> String {
    i18n::tr(i18n::of(Settings::load().word("language")), english)
}

fn stopped_with(status: std::process::ExitStatus) -> String {
    said("Roblox stopped ({}).").replace("{}", &status.to_string())
}

/// `why`, and the log that says more.
fn send_this(why: &str, log: &Path) -> String {
    format!("{why}\n\n{}\n{}", said("Send this file:"), log.display())
}

#[cfg(windows)]
fn tell(message: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(message), wide("Tonic"));
    // SAFETY: two NUL-terminated strings that live through the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

#[cfg(not(windows))]
fn tell(_message: &str) {}

/// TonicSetup.exe: asks what to install, installs it and starts it.
fn setup() -> ExitCode {
    console::close_if_ours();
    let mut settings = Settings::load();
    #[cfg(windows)]
    if wry::webview_version().is_err() {
        let language = i18n::of(settings.word("language"));
        // Enter says yes: nothing works without it.
        if !ask(&i18n::tr(language, "Tonic needs Microsoft Edge WebView2, which this PC does not have. Download and install it now?"), true) {
            return ExitCode::SUCCESS;
        }
        if let Err(e) = installer::install_webview() {
            let help = i18n::tr(language, "WebView2 could not be installed. Check your internet connection and run the setup again.");
            tell(&format!("{help}\n\n{e}"));
            return ExitCode::FAILURE;
        }
    }
    let Some(window) = Loader::setup(&settings, installer::installed_program().is_file()) else {
        tell("Tonic's setup could not open its window. Is Microsoft Edge WebView2 installed?");
        return ExitCode::FAILURE;
    };
    let Some(choice) = window.choose() else { return ExitCode::SUCCESS };
    settings.0.insert("language".into(), choice["language"].clone());
    if let Err(e) = settings.save() {
        println!("settings not saved: {e}");
    }
    let wanted = |key: &str| choice[key].as_bool().unwrap_or(true);
    let choices = installer::Choices {
        start_menu: wanted("start_menu"),
        desktop: wanted("desktop"),
        mac: wanted("mac"),
        fizz: wanted("fizz"),
    };
    let installed = window.during(&Cancel::new(), |say| installer::install(choices, say));
    drop(window);
    let started = installed.and_then(|program| {
        let mut next = Command::new(&program);
        console::none_for(&mut next);
        next.spawn().map(drop).map_err(|e| format!("installed, but it did not start: {e}"))
    });
    match started {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tell(&i18n::tr(i18n::of(settings.word("language")), &e));
            ExitCode::FAILURE
        }
    }
}

/// `--uninstall`, as Windows' list of apps runs it.
pub fn uninstall() -> ExitCode {
    console::close_if_ours();
    let settings = Settings::load();
    let language = i18n::of(settings.word("language"));
    if installer::in_use() {
        tell(&i18n::tr(language, "Close Roblox first, then remove Tonic."));
        return ExitCode::FAILURE;
    }
    if confirm(&i18n::tr(language, "Remove Tonic from this computer?")) {
        installer::remove(confirm(&i18n::tr(language, "Also delete your accounts, settings and mods?")));
    }
    ExitCode::SUCCESS
}

/// A yes or no, with no as what Enter picks.
fn confirm(question: &str) -> bool {
    ask(question, false)
}

/// A yes or no, where Enter picks `yes`.
#[cfg(windows)]
fn ask(question: &str, yes: bool) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON1, MB_DEFBUTTON2, MB_ICONQUESTION, MB_YESNO};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(question), wide("Tonic"));
    // SAFETY: two NUL-terminated strings that live through the call.
    let answer = unsafe {
        let enter = if yes { MB_DEFBUTTON1 } else { MB_DEFBUTTON2 };
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_YESNO | MB_ICONQUESTION | enter)
    };
    answer == IDYES
}

#[cfg(not(windows))]
fn ask(_question: &str, _yes: bool) -> bool {
    false
}

pub fn run() -> ExitCode {
    paths::adopt_old();
    if installer::is_setup() {
        return setup();
    }
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err((e, log)) => {
            let message = match log {
                Some(log) => send_this(&e, &log),
                None => e,
            };
            eprintln!("{message}");
            if std::env::var_os("CORDIAL_WIN_QUIET").is_none() {
                tell(&message);
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_takes_the_next_account() {
        assert_eq!(free_account(2, false, |_| false), Some(2));
        assert_eq!(free_account(1, false, |n| n == 1), None);
        assert_eq!(free_account(1, true, |n| n == 1), Some(2));
        assert_eq!(free_account(3, true, |_| true), None);
    }
}
