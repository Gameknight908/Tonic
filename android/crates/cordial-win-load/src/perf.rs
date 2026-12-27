//! The timing log: every few seconds, where the time went, written to
//! `logs/timings.log`. Turned on by the "Timing log" setting. It holds
//! numbers, imported function names and the game's thread names, nothing
//! about the person or what they play.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cordial_guest::{timing, Runtime};

use crate::paths;

const EVERY: Duration = Duration::from_secs(5);

pub fn asked_for() -> bool {
    std::env::var_os("TONIC_TIMINGS").is_some_and(|v| v == "1")
}

/// Starts writing. A file that cannot be written means no log, not no game.
pub fn start(rt: Arc<Runtime>) {
    let dir = paths::base().join("logs");
    let path = dir.join("timings.log");
    let file = std::fs::create_dir_all(&dir).and_then(|()| std::fs::File::create(&path));
    let mut file = match file {
        Ok(f) => f,
        Err(e) => return println!("no timing log: {}: {e}", path.display()),
    };
    let _ = writeln!(file, "{}", header());
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut last = (Instant::now(), Totals::take(&rt));
        loop {
            std::thread::sleep(EVERY);
            let now = (Instant::now(), Totals::take(&rt));
            let seconds = now.0.duration_since(last.0).as_secs_f64();
            let mut text = format!("\n== at {:.0} s ({seconds:.1} s)\n", start.elapsed().as_secs_f64());
            report(&mut text, &last.1, &now.1, seconds, timing::take_frames());
            if file.write_all(text.as_bytes()).and_then(|()| file.flush()).is_err() {
                return;
            }
            last = now;
        }
    });
}

fn header() -> String {
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    let mut out = format!("Tonic timing log, {cores} logical processors");
    for name in ["TONIC_FPS", "CORDIAL_WIN_PRESENT", "TONIC_WINDOW", "TONIC_PERFORMANCE", "TONIC_PRIORITY"] {
        if let Ok(v) = std::env::var(name) {
            let _ = write!(out, ", {name}={v}");
        }
    }
    out
}

/// How often the log that is always written says how fast the game is.
const SPEED_EVERY: Duration = Duration::from_secs(30);

/// Writes a line on speed to the ordinary log now and then, so that a log sent
/// by someone who finds it slow says how slow, and what was busy.
pub fn watch() {
    let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
    let cap = std::env::var("TONIC_FPS").unwrap_or_else(|_| "Roblox's own".into());
    let mode = std::env::var("TONIC_PERFORMANCE").unwrap_or_else(|_| "standard".into());
    let shaders = if std::env::var_os("VK_INSTANCE_LAYERS").is_some() { "installed" } else { "not installed" };
    println!("speed: {cores} logical processors, frame cap {cap}, performance {mode}, shaders {shaders}");
    std::thread::spawn(move || {
        let mut last = (Instant::now(), process_cpu(), game_threads());
        loop {
            std::thread::sleep(SPEED_EVERY);
            let now = (Instant::now(), process_cpu(), game_threads());
            let seconds = now.0.duration_since(last.0).as_secs_f64();
            let busiest = now
                .2
                .iter()
                .map(|(id, cpu)| cpu.saturating_sub(last.2.get(id).copied().unwrap_or(0)))
                .max()
                .unwrap_or(0);
            let share = |ns: u64| ns as f64 / (seconds * 1e9);
            let frames = cordial_win_gfx::vk::take_frame_times();
            if let Some(line) =
                speed_line(frames, seconds, share(now.1.saturating_sub(last.1)), share(busiest), cores)
            {
                let (width, height) = crate::android::size();
                println!("{line}; window {width}x{height}");
            }
            last = now;
        }
    });
}

fn game_threads() -> HashMap<i32, u64> {
    cordial_guest::guest_threads().iter().map(|t| (t.tid, thread_cpu(t.tid))).collect()
}

/// `busy` and `busiest` are in processors. Nothing drawn, nothing said.
fn speed_line(mut ms: Vec<f32>, seconds: f64, busy: f64, busiest: f64, cores: usize) -> Option<String> {
    if ms.is_empty() {
        return None;
    }
    ms.sort_by(f32::total_cmp);
    Some(format!(
        "speed: {:.0} frames a second; ms a frame: middle {:.1}, 99% under {:.1}; {} over {:.0} ms; \
         processor {busy:.1} of {cores} busy, busiest thread {:.0}%",
        ms.len() as f64 / seconds,
        percentile(&ms, 0.5),
        percentile(&ms, 0.99),
        ms.iter().filter(|&&t| t > timing::SLOW_MS).count(),
        timing::SLOW_MS,
        busiest * 100.0,
    ))
}

/// Every running total at one moment.
#[derive(Default)]
struct Totals {
    costs: [(u64, u64); 6],
    counts: [u64; 1],
    translated: u64,
    jits: u64,
    calls: HashMap<String, u64>,
    call_ns: HashMap<String, u64>,
    process_cpu: u64,
    /// By thread: its name and CPU nanoseconds.
    threads: HashMap<i32, (String, u64)>,
}

const COSTS: [&timing::Cost; 6] = [
    &timing::GUEST_LOCK,
    &timing::CACHE_FLUSH,
    &timing::PRESENT,
    &timing::ACQUIRE,
    &timing::FENCES,
    &timing::CAP_HOLD,
];

const COUNTS: [&AtomicU64; 1] = [&timing::NETWORK_CHECKS];

impl Totals {
    fn take(rt: &Runtime) -> Totals {
        let guest = cordial_guest::guest_threads();
        let threads = guest
            .iter()
            .map(|t| {
                let name = timing::thread_name(t.pthread).unwrap_or_else(|| format!("thread {}", t.tid));
                (t.tid, (name, thread_cpu(t.tid)))
            })
            .collect();
        Totals {
            costs: COSTS.map(timing::Cost::total),
            counts: COUNTS.map(|c| c.load(Relaxed)),
            translated: cordial_guest::translated_instructions(),
            jits: rt.stats().jits_created.load(Relaxed),
            calls: rt.call_counts().into_iter().collect(),
            call_ns: rt.call_times().into_iter().collect(),
            process_cpu: process_cpu(),
            threads,
        }
    }
}

/// The biggest differences between two sets of totals.
fn top(before: &HashMap<String, u64>, now: &HashMap<String, u64>, keep: usize) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = now
        .iter()
        .map(|(k, n)| (k.clone(), n.saturating_sub(before.get(k).copied().unwrap_or(0))))
        .filter(|(_, n)| *n > 0)
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(keep);
    v
}

/// The value that `share` of the sorted values are at or below.
fn percentile(sorted: &[f32], share: f64) -> f32 {
    let at = ((sorted.len() as f64 * share).ceil() as usize).clamp(1, sorted.len().max(1));
    sorted.get(at - 1).copied().unwrap_or(0.0)
}

fn report(out: &mut String, before: &Totals, now: &Totals, seconds: f64, mut frames: timing::Frames) {
    let ms = |ns: u64| ns as f64 / 1e6;
    let cost = |i: usize| (now.costs[i].0 - before.costs[i].0, ms(now.costs[i].1 - before.costs[i].1));
    let worst = |i: usize| COSTS[i].worst().as_secs_f64() * 1000.0;
    let count = |i: usize| now.counts[i] - before.counts[i];

    frames.ms.sort_by(f32::total_cmp);
    let n = frames.ms.len();
    let _ = writeln!(
        out,
        "frames {n}, {:.1} a second; ms each: middle {:.1}, 95% under {:.1}, 99% under {:.1}, worst {:.1}",
        n as f64 / seconds,
        percentile(&frames.ms, 0.5),
        percentile(&frames.ms, 0.95),
        percentile(&frames.ms, 0.99),
        frames.ms.last().copied().unwrap_or(0.0),
    );
    for s in &frames.slow {
        let _ = writeln!(
            out,
            "  slow frame {:.0} ms: {} instructions translated, {:.1} ms waiting on locks, {:.1} ms on the card, \
             {} code flushes",
            s.ms, s.translated, s.lock_ms, s.gpu_ms, s.flushes
        );
    }

    let mut threads: Vec<(&str, f64)> = now
        .threads
        .iter()
        .map(|(id, (name, cpu))| {
            let was = before.threads.get(id).map_or(0, |t| t.1);
            (name.as_str(), ms(cpu.saturating_sub(was)) / (seconds * 10.0))
        })
        .collect();
    threads.sort_by(|a, b| b.1.total_cmp(&a.1));
    let busiest: Vec<String> =
        threads.iter().take(8).filter(|t| t.1 >= 1.0).map(|(name, share)| format!("{name} {share:.0}%")).collect();
    let _ = writeln!(
        out,
        "processor: {:.1} cores busy; busiest game threads (100% is one core): {}",
        ms(now.process_cpu.saturating_sub(before.process_cpu)) / (seconds * 1000.0),
        busiest.join(", ")
    );
    let (flushes, flush_ms) = cost(1);
    let _ = writeln!(
        out,
        "translator: {} instructions translated, {flushes} code flushes ({flush_ms:.1} ms, worst {:.1}), {} threads, \
         {} new translators",
        now.translated - before.translated,
        worst(1),
        now.threads.len(),
        now.jits - before.jits,
    );
    let (held, held_ms) = cost(0);
    let _ = writeln!(out, "locks: held by another thread {held} times ({held_ms:.1} ms, worst {:.1})", worst(0));
    let gpu = |i: usize| {
        let (n, total) = cost(i);
        format!("{n} times, {total:.0} ms, worst {:.1}", worst(i))
    };
    let _ = writeln!(out, "card and screen: present {}; next image {}; fences {}", gpu(2), gpu(3), gpu(4));
    let _ = writeln!(out, "frame cap held frames {:.0} ms; network looked {} times", cost(5).1, count(0));

    let calls = top(&before.calls, &now.calls, 12);
    let total: u64 = now.calls.values().sum::<u64>() - before.calls.values().sum::<u64>();
    let list: Vec<String> = calls.iter().map(|(name, n)| format!("{name} {n}")).collect();
    let _ = writeln!(out, "calls out of the translator: {total}; most: {}", list.join(", "));
    let list: Vec<String> =
        top(&before.call_ns, &now.call_ns, 12).iter().map(|(name, ns)| format!("{name} {:.0} ms", ms(*ns))).collect();
    let _ = writeln!(out, "time in them, waits included, all threads: {}", list.join(", "));
}

/// CPU time a thread of this process has had, in nanoseconds.
#[cfg(windows)]
fn thread_cpu(tid: i32) -> u64 {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME};
    use windows_sys::Win32::System::Threading::{GetThreadTimes, OpenThread, THREAD_QUERY_LIMITED_INFORMATION};
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    // SAFETY: a handle to one of our own threads, closed again, and four
    // structures of our own.
    unsafe {
        let thread = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, 0, tid as u32);
        if thread.is_null() {
            return 0;
        }
        let [a, b, c, d] = &mut t;
        let ok = GetThreadTimes(thread, a, b, c, d);
        CloseHandle(thread);
        if ok == 0 {
            return 0;
        }
    }
    filetime_ns(t[2]) + filetime_ns(t[3])
}

#[cfg(windows)]
fn process_cpu() -> u64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [a, b, c, d] = &mut t;
    // SAFETY: this process and four structures of our own.
    if unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d) } == 0 {
        return 0;
    }
    filetime_ns(t[2]) + filetime_ns(t[3])
}

#[cfg(windows)]
fn filetime_ns(t: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) * 100
}

// Elsewhere (the test runs) there is no CPU time to show.
#[cfg(not(windows))]
fn thread_cpu(_: i32) -> u64 {
    0
}

#[cfg(not(windows))]
fn process_cpu() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_speed_line_says_how_fast() {
        assert_eq!(speed_line(Vec::new(), 30.0, 1.0, 1.0, 12), None);
        let line = speed_line(vec![16.0, 40.0, 17.0, 15.0], 2.0, 4.25, 0.98, 12).unwrap();
        assert!(line.starts_with("speed: 2 frames a second; ms a frame: middle 16.0, 99% under 40.0"), "{line}");
        assert!(line.contains("1 over 33 ms; processor 4.2 of 12 busy, busiest thread 98%"), "{line}");
    }

    #[test]
    fn the_report_says_what_changed() {
        let before = Totals { calls: HashMap::from([("memcpy".into(), 5)]), ..Totals::default() };
        let mut now = Totals {
            calls: HashMap::from([("memcpy".into(), 9), ("poll".into(), 1)]),
            call_ns: HashMap::from([("poll".into(), 2_000_000)]),
            ..Totals::default()
        };
        now.costs[0] = (3, 4_000_000);
        let frames = timing::Frames {
            ms: vec![16.0, 120.0, 17.0, 15.0],
            slow: vec![timing::Slow { ms: 120.0, translated: 7, lock_ms: 1.5, gpu_ms: 0.0, flushes: 2 }],
        };
        let mut out = String::new();
        report(&mut out, &before, &now, 2.0, frames);
        assert!(out.contains("frames 4, 2.0 a second; ms each: middle 16.0"), "{out}");
        assert!(out.contains("worst 120.0"), "{out}");
        assert!(out.contains("slow frame 120 ms: 7 instructions translated, 1.5 ms"), "{out}");
        assert!(out.contains("locks: held by another thread 3 times (4.0 ms"), "{out}");
        assert!(out.contains("calls out of the translator: 5; most: memcpy 4, poll 1"), "{out}");
        assert!(out.contains("poll 2 ms"), "{out}");
    }
}
