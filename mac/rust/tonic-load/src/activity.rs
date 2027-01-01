// SPDX-License-Identifier: GPL-3.0-or-later
//! What the player is doing, read from the client's own log as Nightcap reads
//! it (`session/client_log.cc`): for Discord's "Playing ..." line, and for
//! closing the client on leaving a game.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use tonic_discord::Game;

const PUBLIC: [&str; 6] = [
    "::joinGamePostStandard:",
    "::joinGamePostGameInstance:",
    "::joinGamePostSpecificUser:",
    "::joinGamePostPlayTogetherGame:",
    "::initiateTeleportToPlace:",
    "::initiateTeleportToInstance:",
];

#[derive(Debug, PartialEq)]
pub(crate) enum Event {
    Joined { place: i64, server: String },
    /// Back in the menus; `by_player` if they chose to leave.
    Left { by_player: bool },
}

#[derive(Default)]
pub(crate) struct Reader {
    /// Whether the last request to join was for a server others may join.
    public: bool,
    teleported: bool,
    joined_since_teleport: bool,
    after_disconnect: bool,
}

impl Reader {
    pub(crate) fn read(&mut self, line: &str) -> Option<Event> {
        if line.contains("[FLog::GameJoinUtil]") && line.contains("joinGamePost") || line.contains("::initiateTeleportTo") {
            // A private server, party or the like is never offered to others.
            self.public = PUBLIC.iter().any(|method| line.contains(method));
            return None;
        }
        if line.contains("[FLog::SessionTransitionFSM] Teleported.") {
            self.teleported = !self.after_disconnect;
            self.joined_since_teleport = false;
            return None;
        }
        if let Some((_, rest)) = line.split_once("! Joining game '") {
            let (job, rest) = rest.split_once("' place ")?;
            let place = rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok().filter(|p| *p > 0)?;
            self.joined_since_teleport = self.teleported;
            self.after_disconnect = false;
            // It goes into a link, so nothing but what a server's name holds.
            let safe = !job.is_empty() && job.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            let server = if self.public && safe { job.to_owned() } else { String::new() };
            return Some(Event::Joined { place, server });
        }
        let by_player = line.contains("leaveUGCGameInternal");
        let disconnect = line.contains("Time to disconnect replication data");
        if by_player || disconnect {
            // A teleport ends the old server's connection after joining the new.
            let old_server = disconnect && self.teleported && self.joined_since_teleport;
            self.teleported = false;
            self.joined_since_teleport = false;
            self.after_disconnect = disconnect && !old_server;
            return (!old_server).then_some(Event::Left { by_player });
        }
        None
    }
}

/// The lines written to the logs in `folder` since `since`, each handed over
/// once. `read` remembers how far each file has been taken.
pub(crate) fn new_lines(folder: &Path, since: SystemTime, read: &mut HashMap<PathBuf, u64>, mut line: impl FnMut(&str)) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let fresh = entry.metadata().and_then(|m| m.modified()).is_ok_and(|changed| changed >= since);
        if !fresh || !path.extension().is_some_and(|e| e == "log") {
            continue;
        }
        let from = read.get(&path).copied().unwrap_or(0);
        let mut bytes = Vec::new();
        let taken = std::fs::File::open(&path)
            .and_then(|mut f| f.seek(SeekFrom::Start(from)).map(|_| f))
            .and_then(|f| f.take(1 << 20).read_to_end(&mut bytes));
        if taken.is_err() || bytes.is_empty() {
            continue;
        }
        // A line still being written waits for its end.
        let end = match bytes.iter().rposition(|&b| b == b'\n') {
            Some(at) => at + 1,
            None if bytes.len() < 1 << 20 => continue,
            None => bytes.len(),
        };
        read.insert(path, from + end as u64);
        String::from_utf8_lossy(&bytes[..end]).lines().for_each(&mut line);
    }
}

fn fetch(url: &str) -> Option<Vec<u8>> {
    ureq::get(url).call().ok()?.body_mut().read_to_vec().ok()
}

#[cfg(not(windows))]
fn close(_id: u32) {}

/// Closes the windows of the process `id`, as their close buttons would.
#[cfg(windows)]
fn close(id: u32) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };

    unsafe extern "system" fn one(window: HWND, id: LPARAM) -> windows::core::BOOL {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            if owner == id.0 as u32 && IsWindowVisible(window).as_bool() {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: the callback only reads the number passed to it.
    let _ = unsafe { EnumWindows(Some(one), LPARAM(id as isize)) };
}

/// Follows the client running as process `id`, whose logs are in `folder`, for
/// as long as this program runs. `tonic` has the launcher's settings.
pub fn watch(folder: PathBuf, tonic: Option<PathBuf>, id: u32, close_on_leave: bool) {
    let shared = tonic.map(|tonic| crate::mods::launchers(&tonic)).unwrap_or_default();
    let discord = shared.get("discord").and_then(serde_json::Value::as_bool) == Some(true);
    if !discord && !close_on_leave {
        return;
    }
    tonic_discord::start(tonic_discord::Client::Mac, &shared, fetch);
    let since = SystemTime::now() - Duration::from_secs(1);
    std::thread::spawn(move || {
        let mut reader = Reader::default();
        let mut read = HashMap::new();
        loop {
            new_lines(&folder, since, &mut read, |line| match reader.read(line) {
                Some(Event::Joined { place, server }) => tonic_discord::playing(Some(Game { place, server })),
                Some(Event::Left { by_player }) => {
                    tonic_discord::playing(None);
                    if by_player && close_on_leave {
                        close(id);
                    }
                }
                None => {}
            });
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOIN: &str = "[FLog::Output] ! Joining game 'ab-12' place 1818 at 10.0.0.1";

    fn joined(server: &str) -> Option<Event> {
        Some(Event::Joined { place: 1818, server: server.into() })
    }

    #[test]
    fn only_a_public_server_is_offered() {
        let mut reader = Reader::default();
        assert_eq!(reader.read(JOIN), joined(""));
        assert_eq!(reader.read("[FLog::GameJoinUtil] GameJoinUtil::joinGamePostStandard: x"), None);
        assert_eq!(reader.read(JOIN), joined("ab-12"));
        assert_eq!(reader.read("[FLog::GameJoinUtil] GameJoinUtil::joinGamePostPrivateServer: x"), None);
        assert_eq!(reader.read(JOIN), joined(""));
        assert_eq!(reader.read("leaveUGCGameInternal"), Some(Event::Left { by_player: true }));
        assert_eq!(reader.read("nothing to see"), None);
    }

    #[test]
    fn a_teleport_does_not_look_like_leaving() {
        let mut reader = Reader::default();
        assert!(reader.read(JOIN).is_some());
        assert_eq!(reader.read("[FLog::SessionTransitionFSM] Teleported."), None);
        assert!(reader.read(JOIN).is_some());
        assert_eq!(reader.read("Time to disconnect replication data: 1"), None);
        assert_eq!(reader.read("Time to disconnect replication data: 1"), Some(Event::Left { by_player: false }));
    }

    #[test]
    fn each_whole_line_is_read_once() {
        let at = std::env::temp_dir().join(format!("tonic-mac-activity-{}", std::process::id()));
        std::fs::create_dir_all(&at).unwrap();
        let log = at.join("a.log");
        let mut read = HashMap::new();
        let take = |read: &mut HashMap<PathBuf, u64>| {
            let mut lines = Vec::new();
            new_lines(&at, SystemTime::UNIX_EPOCH, read, |l| lines.push(l.to_owned()));
            lines
        };
        std::fs::write(&log, "one\ntw").unwrap();
        assert_eq!(take(&mut read), ["one"]);
        std::fs::write(&log, "one\ntwo\n").unwrap();
        assert_eq!(take(&mut read), ["two"]);
        assert!(take(&mut read).is_empty());
        std::fs::remove_dir_all(at).unwrap();
    }
}
