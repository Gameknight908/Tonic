//! Joining and leaving a game. On Android the app's Java hears the app shell
//! publish `Game.launch` and starts the game half of the engine; this does the
//! same. It follows upstream's `game_launch.rs`.
//!
//! The message can carry a private server's codes, so only the place and the
//! names of what came with it are printed.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use cordial_win_java::engine::{Engine, StartGame};

const NATIVES: &str = "com_roblox_engine_jni_NativeGLInterface_";

struct Setup {
    assets: String,
}

static SETUP: OnceLock<Setup> = OnceLock::new();
static ASKED: Mutex<Vec<String>> = Mutex::new(Vec::new());
static SHADERS: Mutex<Shaders> = Mutex::new(Shaders { loads: 0, due: None });

/// How long after the engine says a game loaded before shaders come on.
const SETTLE: Duration = Duration::from_secs(3);

/// Keeps shaders to games: none in the app's menus, on once a game has loaded,
/// off again on leaving.
struct Shaders {
    loads: u32,
    due: Option<Instant>,
}

impl Shaders {
    /// `Some` when Fizz is to be told whether to hold effects. `place` is asked
    /// only once the wait is over, when it is sure to belong to the latest load.
    fn step(&mut self, left: bool, loads: u32, place: impl FnOnce() -> i64, now: Instant) -> Option<bool> {
        let mut held = None;
        if left {
            self.due = None;
            held = Some(true);
        }
        if loads != self.loads {
            self.loads = loads;
            self.due = Some(now + SETTLE);
        }
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            held = Some(place() <= 0);
        }
        held
    }
}

/// Called on the engine's thread; the join is made from [`tick`].
fn asked(message: &str) {
    if let Ok(mut asked) = ASKED.lock() {
        asked.push(message.to_owned());
    }
}

/// Listens for the Play button.
pub fn watch(e: &Engine, assets: &str) -> Result<(), String> {
    let _ = SETUP.set(Setup { assets: assets.to_owned() });
    e.watch_launches(asked)
}

/// Tells both halves of the engine the window's new size, as Android does when
/// a surface changes.
pub fn resized(e: &Engine) {
    let Some(setup) = SETUP.get() else { return };
    let (width, height) = crate::android::size();
    println!("window: now {width}x{height}");
    cordial_win_java::engine::set_display(width, height);
    let app = format!("{NATIVES}nativeAppBridgeV2UpdateSurfaceAppWithPlatformParams");
    if let Err(error) = e.update_surface(&app, &setup.assets, width, height) {
        println!("window: {error}");
    }
    let game = format!("{NATIVES}nativeAppBridgeV2UpdateSurfaceGameWithPlatformParams");
    if let Err(error) = e.update_game_surface(&game, &setup.assets, width, height) {
        println!("window: {error}");
    }
}

const STRING_KEYS: [&str; 13] = [
    "accessCode",
    "callId",
    "eventId",
    "gameId",
    "gameIdToExclude",
    "gameJoinContext",
    "isoContext",
    "joinAttemptId",
    "joinAttemptOrigin",
    "launchData",
    "linkCode",
    "referralPage",
    "reservedServerAccessCode",
];

/// What the message asks to join, and the names of the fields it came with.
/// Errors never quote a value.
fn parse(message: &str) -> Result<(StartGame, Vec<String>), String> {
    let value: serde_json::Value = serde_json::from_str(message).map_err(|_| "not JSON")?;
    let object = value.as_object().ok_or("not an object")?;
    let mut game = StartGame::default();
    let mut names = Vec::new();
    for (key, value) in object {
        let number = || match value {
            serde_json::Value::Number(n) => n.as_i64(),
            serde_json::Value::String(s) => s.parse().ok(),
            _ => None,
        }
        .ok_or_else(|| format!("{key} is not a whole number"));
        if let Some(i) = STRING_KEYS.iter().position(|k| k == key) {
            game.strings[i] = match value {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::Null => String::new(),
                _ => return Err(format!("{key} is not text")),
            };
        } else {
            match key.as_str() {
                "placeId" => game.place_id = number()?,
                "conversationId" => game.conversation_id = number()?,
                "referredByPlayerId" => game.referred_by_player_id = number()?,
                "joinRequestType" => {
                    game.join_request_type = i32::try_from(number()?).map_err(|_| "joinRequestType out of range")?;
                }
                _ => continue,
            }
        }
        names.push(key.clone());
    }
    if game.place_id <= 0 {
        return Err("no placeId".into());
    }
    Ok((game, names))
}

/// What Discord may offer to others: a server only where it is a public one.
fn for_others(game: &StartGame) -> crate::discord::Game {
    // accessCode, linkCode and reservedServerAccessCode mark a private one.
    let private = [0, 10, 12].iter().any(|&i| !game.strings[i].is_empty());
    let server = &game.strings[3];
    let plain = server.len() <= 64 && server.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    crate::discord::Game {
        place: game.place_id,
        server: if private || !plain { String::new() } else { server.clone() },
    }
}

/// A native of no arguments; says so if it fails.
fn call(e: &Engine, name: &str) {
    if let Err(error) = e.bare_bridge_call(&format!("{NATIVES}{name}")) {
        println!("game: {name}: {error}");
    }
}

/// The main thread's share: starts a game that was asked for, and tidies up
/// after one the engine has left.
pub fn tick(e: &Engine) {
    let Some(setup) = SETUP.get() else { return };
    let asked = ASKED.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default();
    for message in asked {
        let (game, names) = match parse(&message) {
            Ok(parsed) => parsed,
            Err(why) => {
                println!("game: a join was asked for but not understood: {why}");
                continue;
            }
        };
        println!("game: joining place {}, with [{}]", game.place_id, names.join(", "));
        let start = format!("{NATIVES}nativeAppBridgeV2StartGameWithParam");
        let (width, height) = crate::android::size();
        match e.start_game(&start, &setup.assets, width, height, &game) {
            Ok(code) => {
                println!("game: the engine answered {code}");
                crate::discord::playing(Some(for_others(&game)));
                crate::perf::IN_GAME.store(true, std::sync::atomic::Ordering::Relaxed);
                call(e, "nativeOnExperienceSessionResume");
                call(e, "nativeOnFragmentStart");
            }
            Err(error) => println!("game: could not start: {error}"),
        }
    }
    let left = cordial_win_java::engine::game_left();
    if let Ok(mut shaders) = SHADERS.lock() {
        use cordial_win_java::engine::{games_loaded, last_place};
        if let Some(held) = shaders.step(left, games_loaded(), last_place, Instant::now()) {
            // Elsewhere there is no window of this kind, and no Fizz.
            #[cfg(windows)]
            cordial_win_gfx::window::hold_shaders(held);
            #[cfg(not(windows))]
            let _ = held;
        }
    }
    if left {
        crate::discord::playing(None);
        crate::perf::IN_GAME.store(false, std::sync::atomic::Ordering::Relaxed);
        if std::env::var_os("CORDIAL_WIN_CLOSE_ON_LEAVE").is_some() {
            println!("game: left, closing as the settings say");
            crate::end(0);
        }
        println!("game: left");
        call(e, "nativeOnExperienceSessionPause");
        call(e, "nativeOnFragmentStop");
        call(e, "nativeAppBridgeV2LeaveGame");
        // The app has the screen again.
        let surface = format!("{NATIVES}nativeAppBridgeV2UpdateSurfaceAppWithPlatformParams");
        let (width, height) = crate::android::size();
        if let Err(error) = e.update_surface(&surface, &setup.assets, width, height) {
            println!("game: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shaders_wait_for_a_game_and_stop_with_it() {
        let mut shaders = Shaders { loads: 0, due: None };
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        // The app's own screens.
        assert_eq!(shaders.step(false, 2, || 0, at(0)), None);
        assert_eq!(shaders.step(false, 2, || 0, at(3)), Some(true));
        // A game, told twice, on only after the wait.
        assert_eq!(shaders.step(false, 4, || 1818, at(10)), None);
        assert_eq!(shaders.step(false, 4, || 1818, at(12)), None);
        assert_eq!(shaders.step(false, 4, || 1818, at(13)), Some(false));
        assert_eq!(shaders.step(false, 4, || 1818, at(20)), None);
        assert_eq!(shaders.step(true, 4, || 1818, at(30)), Some(true));
        // Left before the wait was over.
        assert_eq!(shaders.step(false, 6, || 1818, at(40)), None);
        assert_eq!(shaders.step(true, 6, || 1818, at(41)), Some(true));
        assert_eq!(shaders.step(false, 6, || 1818, at(50)), None);
    }

    #[test]
    fn a_play_message() {
        let (game, names) =
            parse(r#"{"placeId":1818,"referralPage":"Home","instanceId":"x","conversationId":"5"}"#).unwrap();
        assert_eq!((game.place_id, game.conversation_id), (1818, 5));
        assert_eq!(game.strings[11], "Home");
        assert_eq!(names.len(), 3);
        assert!(parse(r#"{"referralPage":"Home"}"#).is_err());
        assert!(parse(r#"{"placeId":1,"joinRequestType":"soon"}"#).is_err());
    }
}
