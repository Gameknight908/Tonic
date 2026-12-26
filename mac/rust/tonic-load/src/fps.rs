// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame rate, written to the log every few seconds, counted where each
//! frame reaches the window so that OpenGL and Metal compare like for like.

use std::sync::Mutex;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Count {
    since: Option<Instant>,
    frames: u32,
    longest: Duration,
    last: Option<Instant>,
}

static COUNT: Mutex<Count> = Mutex::new(Count { since: None, frames: 0, longest: Duration::ZERO, last: None });

/// Called for every frame shown; `game` is whether it came from a game.
#[unsafe(no_mangle)]
pub extern "C" fn tonic_frame(game: bool) {
    let Ok(mut count) = COUNT.lock() else { return };
    let now = Instant::now();
    if let Some(last) = count.last.replace(now) {
        count.longest = count.longest.max(now - last);
    }
    let Some(since) = count.since else {
        count.since = Some(now);
        return;
    };
    count.frames += 1;
    let time = now - since;
    if time >= WINDOW {
        let renderer = crate::renderer::name();
        println!(
            "[tonic] fps: {:.1} ({renderer}{}), slowest frame {:.0} ms",
            f64::from(count.frames) / time.as_secs_f64(),
            if game { ", in game" } else { "" },
            count.longest.as_secs_f64() * 1000.0,
        );
        count.since = Some(now);
        count.frames = 0;
        count.longest = Duration::ZERO;
    }
}
