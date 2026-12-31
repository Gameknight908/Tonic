//! Discord's "Playing ..." line, over Discord's local pipe. The frames are the
//! ones upstream's discord-presence plugin sends (`presence.rs`). Discord not
//! running is nothing to report: it is asked for again later.

use std::io::{Read, Write};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

/// Discord plays a moving picture only from a public web address. The square's
/// spin (`docs/discord`), large in the menus and small on a game's picture.
const LOGO: &str = "https://raw.githubusercontent.com/Gameknight908/Tonic/main/docs/discord/tonic-mark.gif";

/// Where a click on the square goes, and what hovering on it says.
const PROJECT: &str = "https://github.com/Gameknight908/Tonic";
const HOVER: &str = "Get Tonic on GitHub";

const ANDROID_ICON: &str = "https://raw.githubusercontent.com/Gameknight908/Tonic/main/docs/logo/png/tonic-icon-256.png";
const MAC_ICON: &str = "https://raw.githubusercontent.com/Gameknight908/Tonic/main/docs/logo/png/tonic-icon-light-256.png";

/// Which client is running, shown by its icon in the menus.
#[derive(Clone, Copy)]
pub enum Client {
    Android,
    Mac,
}

/// Gets a public web page, however the client does that.
pub type Fetch = fn(&str) -> Option<Vec<u8>>;

/// Tonic's application, which Discord shows as "Tonic".
const APPLICATION: &str = "1586498830608760934";

#[derive(Clone, Default, PartialEq)]
pub struct Game {
    pub place: i64,
    /// The server, or empty where joining it is not for others.
    pub server: String,
}

struct Wanted {
    game: Option<Game>,
    since: u64,
}

static WANTED: OnceLock<Mutex<Wanted>> = OnceLock::new();

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

static AWAY: OnceLock<fn(Option<&Game>)> = OnceLock::new();

/// Hands every change to `to` instead, for a process that cannot reach Discord
/// itself. [`start`] then does nothing.
pub fn forward(to: fn(Option<&Game>)) {
    let _ = AWAY.set(to);
}

/// What is being played now; `None` for the menus.
pub fn playing(game: Option<Game>) {
    if let Some(to) = AWAY.get() {
        return to(game.as_ref());
    }
    if let Some(Ok(mut wanted)) = WANTED.get().map(Mutex::lock) {
        if wanted.game != game {
            *wanted = Wanted { game, since: now() };
        }
    }
}

pub fn frame(op: u32, body: &Value) -> Vec<u8> {
    let text = body.to_string();
    let mut out = op.to_le_bytes().to_vec();
    out.extend((text.len() as u32).to_le_bytes());
    out.extend(text.as_bytes());
    out
}

/// What the player chose to show.
struct Show {
    name: bool,
    time: bool,
    join: bool,
}

/// What Roblox's public pages say about an experience.
#[derive(Clone, Default, PartialEq)]
struct Info {
    name: String,
    /// Empty if not known, as the picture may be.
    creator: String,
    verified: bool,
    picture: String,
}

/// Discord takes no line shorter than two characters.
fn line(text: &str) -> String {
    let mut text: String = text.chars().take(120).collect();
    while text.chars().count() < 2 {
        text.push('\u{2800}');
    }
    text
}

/// In a game: its picture with Tonic's mark in the corner, its name and who made
/// it. In the menus: Tonic's logo, with the client's icon in the corner.
fn activity(client: Client, show: &Show, game: Option<&Game>, info: Option<&Info>, since: u64) -> Value {
    let logo = json!({ "large_image": LOGO, "large_text": HOVER, "large_url": PROJECT });
    let known = info.filter(|_| show.name && game.is_some());
    let mut activity = match known {
        Some(info) => {
            let mut activity = json!({ "details": line(&info.name), "assets": logo });
            if !info.creator.is_empty() {
                let badge = if info.verified { " \u{2611}\u{fe0f}" } else { "" };
                activity["state"] = json!(line(&format!("by {}{badge}", info.creator)));
            }
            if !info.picture.is_empty() {
                activity["assets"] = json!({
                    "large_image": info.picture,
                    "large_text": line(&info.name),
                    "small_image": LOGO,
                    "small_text": HOVER,
                    "small_url": PROJECT,
                });
            }
            activity
        }
        None => json!({ "assets": logo }),
    };
    if game.is_none() {
        let (icon, name) = match client {
            Client::Android => (ANDROID_ICON, "Tonic for Android"),
            Client::Mac => (MAC_ICON, "Tonic for Mac"),
        };
        activity["details"] = json!("In the menus");
        activity["assets"]["small_image"] = json!(icon);
        activity["assets"]["small_text"] = json!(name);
        activity["assets"]["small_url"] = json!(PROJECT);
    } else if known.is_none() {
        activity["details"] = json!("In a game");
    }
    if show.time {
        activity["timestamps"] = json!({ "start": since });
    }
    let mut buttons = Vec::new();
    if let Some(game) = game.filter(|g| show.join && !g.server.is_empty()) {
        let url = format!(
            "https://www.roblox.com/games/start?placeId={}&gameInstanceId={}",
            game.place, game.server
        );
        buttons.push(json!({ "label": "Join server", "url": url }));
    }
    if let (Some(game), Some(_)) = (game, known) {
        let url = format!("https://www.roblox.com/games/{}", game.place);
        buttons.push(json!({ "label": "See game page", "url": url }));
    }
    if !buttons.is_empty() {
        activity["buttons"] = Value::Array(buttons);
    }
    activity
}

/// The experience's name, maker and picture, from Roblox's public pages for it.
fn info_of(place: i64, fetch: Fetch) -> Option<Info> {
    let get = |url: String| -> Option<Value> { serde_json::from_slice(&fetch(&url)?).ok() };
    let universe = get(format!("https://apis.roblox.com/universes/v1/places/{place}/universe"))?["universeId"].as_i64()?;
    let games = get(format!("https://games.roblox.com/v1/games?universeIds={universe}"))?;
    let icons = get(format!(
        "https://thumbnails.roblox.com/v1/games/icons?universeIds={universe}&returnPolicy=PlaceHolder&size=512x512&format=Png&isCircular=false"
    ));
    info_from(&games, icons.as_ref())
}

fn info_from(games: &Value, icons: Option<&Value>) -> Option<Info> {
    let game = &games["data"][0];
    let picture = icons.and_then(|i| i["data"][0]["imageUrl"].as_str());
    Some(Info {
        name: game["name"].as_str()?.to_owned(),
        creator: game["creator"]["name"].as_str().unwrap_or("").to_owned(),
        verified: game["creator"]["hasVerifiedBadge"].as_bool() == Some(true),
        // Discord takes an address of up to 256 characters.
        picture: picture.filter(|p| p.starts_with("https://") && p.len() <= 256).unwrap_or("").to_owned(),
    })
}

fn pipe() -> Option<std::fs::File> {
    (0..10).find_map(|n| {
        std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok()
    })
}

/// Send one frame and take the answer, which Discord gives to every one.
fn exchange(pipe: &mut std::fs::File, op: u32, body: &Value) -> std::io::Result<()> {
    pipe.write_all(&frame(op, body))?;
    let mut head = [0u8; 8];
    pipe.read_exact(&mut head)?;
    let length = u32::from_le_bytes([head[4], head[5], head[6], head[7]]).min(65_536);
    let mut answer = vec![0; length as usize];
    pipe.read_exact(&mut answer)
}

fn run(client: Client, application: String, show: Show, fetch: Fetch) {
    let mut connection = None;
    let mut sent: Option<(Option<Game>, u64)> = None;
    let mut info: Option<(i64, Option<Info>)> = None;
    let mut nonce = 0u64;
    loop {
        if connection.is_none() {
            sent = None;
            connection = pipe();
            if let Some(p) = &mut connection {
                if exchange(p, 0, &json!({ "v": 1, "client_id": application })).is_err() {
                    connection = None;
                }
            }
            if connection.is_none() {
                std::thread::sleep(Duration::from_secs(30));
                continue;
            }
        }
        let (game, since) = {
            let Some(Ok(wanted)) = WANTED.get().map(Mutex::lock) else { return };
            (wanted.game.clone(), wanted.since)
        };
        if sent.as_ref() != Some(&(game.clone(), since)) {
            if let Some(g) = game.as_ref().filter(|g| show.name && info.as_ref().is_none_or(|n| n.0 != g.place)) {
                info = Some((g.place, info_of(g.place, fetch)));
            }
            let known = game.as_ref().and_then(|g| info.as_ref().filter(|n| n.0 == g.place)?.1.as_ref());
            nonce += 1;
            let message = json!({
                "cmd": "SET_ACTIVITY",
                "args": { "pid": std::process::id(), "activity": activity(client, &show, game.as_ref(), known, since) },
                "nonce": nonce.to_string(),
            });
            match connection.as_mut().map(|p| exchange(p, 1, &message)) {
                Some(Ok(())) => sent = Some((game, since)),
                _ => connection = None,
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// Starts the line, if the settings ask for it.
pub fn start(client: Client, settings: &Map<String, Value>, fetch: Fetch) {
    let on = |key: &str| settings.get(key).and_then(Value::as_bool);
    if !cfg!(windows) || AWAY.get().is_some() || on("discord") != Some(true) {
        return;
    }
    if WANTED.set(Mutex::new(Wanted { game: None, since: now() })).is_err() {
        return;
    }
    let asked = settings.get("discord_app").and_then(Value::as_str).unwrap_or("").trim();
    let application = match asked {
        id if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => id.to_owned(),
        _ => APPLICATION.to_owned(),
    };
    let show = Show {
        name: on("discord_name") != Some(false),
        time: on("discord_time") != Some(false),
        join: on("discord_join") == Some(true),
    };
    std::thread::spawn(move || run(client, application, show, fetch));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_discord_is_told() {
        let bytes = frame(1, &json!({"a":1}));
        assert_eq!(&bytes[..8], [1, 0, 0, 0, 7, 0, 0, 0]);
        let all = Show { name: true, time: true, join: true };
        let game = Game { place: 1818, server: "abc".into() };
        let games = json!({"data": [{"name": "Crossroads", "creator": {"name": "Roblox", "hasVerifiedBadge": true}}]});
        let icons = json!({"data": [{"imageUrl": "https://tr.rbxcdn.com/x/512/512/Image/Png"}]});
        let info = info_from(&games, Some(&icons)).unwrap();
        let a = activity(Client::Android, &all, Some(&game), Some(&info), 5);
        assert_eq!(a["details"], "Crossroads");
        assert_eq!(a["state"], "by Roblox \u{2611}\u{fe0f}");
        assert_eq!(a["assets"]["large_image"], "https://tr.rbxcdn.com/x/512/512/Image/Png");
        assert_eq!(a["assets"]["small_image"], LOGO);
        assert_eq!((&a["assets"]["small_url"], &a["assets"]["small_text"]), (&json!(PROJECT), &json!(HOVER)));
        assert!(a["assets"].get("large_url").is_none());
        assert_eq!(a["timestamps"]["start"], 5);
        assert!(a["buttons"][0]["url"].as_str().unwrap().ends_with("gameInstanceId=abc"));
        assert_eq!(a["buttons"][1]["url"], "https://www.roblox.com/games/1818");

        // The menus show Tonic.
        let a = activity(Client::Android, &all, None, None, 5);
        assert_eq!((a["details"].as_str(), a.get("state"), a.get("buttons")), (Some("In the menus"), None, None));
        assert_eq!(a["assets"]["small_image"], ANDROID_ICON);
        assert_eq!(activity(Client::Mac, &all, None, None, 5)["assets"]["small_image"], MAC_ICON);
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert_eq!(a["assets"]["large_url"], PROJECT);

        // With the name hidden, nothing of the game shows.
        let private = Game { place: 1818, server: String::new() };
        let none = Show { name: false, time: false, join: true };
        let a = activity(Client::Android, &none, Some(&private), Some(&info), 5);
        assert_eq!((a["details"].as_str(), a.get("buttons"), a.get("timestamps")), (Some("In a game"), None, None));
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert_eq!(line("a").chars().count(), 2);
        assert!(info_from(&json!({"data": []}), None).is_none());
    }
}
