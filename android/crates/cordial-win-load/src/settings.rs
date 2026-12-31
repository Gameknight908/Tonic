//! What the launcher saves, and how the copy of this program that runs Roblox
//! hears of it: through its environment. The Android client's settings are in
//! `android/config/settings.json`, the launcher's own in
//! `launcher/settings.json`.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value};

use crate::{paths, shaders};

#[derive(Default)]
pub struct Settings(pub Map<String, Value>);

pub fn file() -> PathBuf {
    paths::base().join("config").join("settings.json")
}

fn launcher_file() -> PathBuf {
    paths::launcher().join("settings.json")
}

/// The settings that are the launcher's and not one client's: those here are
/// for both clients. The Mac client reads the same file.
const LAUNCHERS: [&str; 32] = [
    "language",
    // In the launcher's file, which a game in the box can only read.
    "sandbox",
    "animations",
    "warn_running",
    "profile_mac",
    "account_options",
    "backdrop",
    "background",
    "skip_launcher",
    "reopen_after_game",
    "update_app",
    "multi_instance",
    "profile",
    "custom_assets",
    "shader_key",
    "discord",
    "discord_name",
    "discord_time",
    "discord_join",
    "discord_app",
    "custom_font",
    "cursor_arrow",
    "cursor_far",
    "cursor_text",
    "sound_death",
    "sound_jump",
    "sound_land",
    "sound_steps",
    "sound_fall",
    "sound_swim",
    "sound_get_up",
    "sound_splash",
];

fn read(file: &Path) -> Map<String, Value> {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn write(file: &Path, settings: &Map<String, Value>) -> Result<(), String> {
    let dir = file.parent().expect("the file is in a folder");
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(file, text).map_err(|e| format!("{}: {e}", file.display()))
}

impl Settings {
    /// A missing or broken file is every setting at its default.
    pub fn load() -> Settings {
        let mut all = read(&file());
        // Those from before the split are still in the Android file.
        all.extend(read(&launcher_file()));
        Settings(all)
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn save(&self) -> Result<(), String> {
        let (launchers, android): (Map<_, _>, Map<_, _>) =
            self.0.clone().into_iter().partition(|(k, _)| LAUNCHERS.contains(&k.as_str()));
        write(&file(), &android)?;
        write(&launcher_file(), &launchers)
    }

    pub fn on(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    /// For what is on unless turned off.
    pub fn off(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool) == Some(false)
    }

    pub fn word(&self, key: &str) -> &str {
        self.0.get(key).and_then(Value::as_str).unwrap_or("")
    }

    /// A number the page saved, as itself or as text.
    pub fn number(&self, key: &str) -> Option<f64> {
        let value = self.0.get(key)?;
        value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).filter(|n| n.is_finite())
    }

    /// The frame cap, or Roblox's own.
    pub fn fps_cap(&self) -> Option<u32> {
        self.number("fps_cap").filter(|n| *n >= 1.0).map(|n| n.min(MAX_TARGET_FPS.into()) as u32)
    }

    /// Which account the Android client starts: 1 to [`PROFILES`].
    pub fn profile(&self) -> u32 {
        self.number("profile").map_or(1, |n| (n as u32).clamp(1, PROFILES))
    }

    /// Which the Mac client starts: its own choice, else Android's.
    pub fn mac_profile(&self) -> u32 {
        self.number("profile_mac").map_or_else(|| self.profile(), |n| (n as u32).clamp(1, PROFILES))
    }

    /// What was chosen for one account of one client, `android` or `mac`, in
    /// the account manager.
    pub fn account_option(&self, client: &str, account: u32, key: &str) -> Option<&Value> {
        self.0.get("account_options")?.get(format!("{client}-{account}"))?.get(key)
    }

    /// These settings as `account` of the Android client takes them.
    pub fn for_android(&self, account: u32) -> Settings {
        let mut own = Settings(self.0.clone());
        if let Some(shaders) = self.account_option("android", account, "shaders") {
            own.0.insert("depth_shaders".to_owned(), shaders.clone());
        }
        own
    }

    pub fn apply(&self, run: &mut Command) {
        let present = match (self.word("present_mode"), self.word("vsync")) {
            (mode @ ("fifo" | "mailbox" | "immediate"), _) => mode,
            (_, "on") => "fifo",
            (_, "off") => "immediate",
            // Or the display's refresh rate would hold a higher cap back.
            _ if self.fps_cap().is_some() => "mailbox",
            _ => "",
        };
        if !present.is_empty() {
            run.env("CORDIAL_WIN_PRESENT", present);
        }
        match self.word("compress_textures") {
            "on" => drop(run.env("CORDIAL_FORCE_ETC_BC", "1")),
            "off" => drop(run.env("CORDIAL_NO_ETC_BC", "1")),
            _ => {}
        }
        if self.on("high_dpi") {
            run.env("CORDIAL_WIN_HIGH_DPI", "1");
        }
        if self.on("close_on_leave") {
            run.env("CORDIAL_WIN_CLOSE_ON_LEAVE", "1");
        }
        for (key, name) in [
            ("output_device", "CORDIAL_WIN_AUDIO_DEVICE"),
            ("fflags", "CORDIAL_WIN_FFLAGS"),
            ("window", "TONIC_WINDOW"),
            ("performance", "TONIC_PERFORMANCE"),
            ("priority", "TONIC_PRIORITY"),
        ] {
            if !self.word(key).is_empty() {
                run.env(name, self.word(key));
            }
        }
        if let Some(fps) = self.fps_cap() {
            run.env("TONIC_FPS", fps.to_string());
        }
        for (key, name) in
            [("sensitivity", "TONIC_SENSITIVITY"), ("deadzone", "TONIC_DEADZONE"), ("volume", "TONIC_VOLUME")]
        {
            if let Some(n) = self.number(key) {
                run.env(name, n.to_string());
            }
        }
        if self.on("depth_shaders") && shaders::installed() {
            shaders::apply(run, self.word("shader_key"), self.word("language"));
        }
        if self.on("debug") {
            run.env("TONIC_DEBUG", "1");
        }
        for (key, name) in [
            ("mouse_lock", "TONIC_MOUSE_LOCK"),
            ("raw_mouse", "TONIC_RAW_MOUSE"),
            ("gamepad", "TONIC_GAMEPAD"),
            ("sandbox", "TONIC_SANDBOX"),
        ] {
            if self.off(key) {
                run.env(name, "0");
            }
        }
    }
}

pub const PROFILES: u32 = 8;

/// The engine reads its scheduler's target as no more than this. Above it is
/// out of reach, so this is also the highest cap taken.
const MAX_TARGET_FPS: u32 = 240;

/// The engine's flags that a frame cap and a performance mode come to, as
/// Nightcap (`frame_rate_policy.cc`) and upstream Cordial (`flags.rs`) set
/// them. The player's own flags go over these.
pub fn engine_flags(fps: Option<u32>, performance: &str, cores: u32) -> Map<String, Value> {
    let mut flags = Map::new();
    let mut set = |name: &str, value: String| {
        flags.insert(name.to_owned(), Value::String(value));
    };
    if let Some(fps) = fps {
        // The name Nightcap sets, and the one engine 2.749 has.
        set("FFlagGameBasicSettingsFramerateCap5", "True".into());
        set("FFlagGameBasicSettingsFramerateCap", "True".into());
        set("DFIntTaskSchedulerTargetFps", fps.min(MAX_TARGET_FPS).to_string());
    }
    match performance {
        "throughput" => {
            set("FIntTaskSchedulerThreadMin", "0".into());
            set("FIntTaskSchedulerAsyncTasksMinimumThreadCount", cores.min(3).to_string());
            set("FIntTaskSchedulerAutoThreadLimit", cores.to_string());
            set("FIntSmoothClusterTaskQueueMaxParallelTasks", cores.to_string());
            set("FIntOcclusionWorkerThreadCount", cores.div_ceil(2).to_string());
            set("FFlagMovePrerenderV2", "True".into());
            set("FFlagGcInParallelWithRenderPrepare3", "True".into());
            set("DFIntSimMidPhaseContactPipelineBatchSize", "128".into());
        }
        "latency" => {
            set("DFIntSimMidPhaseContactPipelineBatchSize", "128".into());
            set("FIntTaskSchedulerThreadMin", "0".into());
        }
        _ => {}
    }
    flags
}

const TAG: &str = "<int name=\"FramerateCap\">";

/// The frame cap in Roblox's own saved settings; -1 is its default.
fn framerate_cap(xml: &str) -> Option<i32> {
    let rest = &xml[xml.find(TAG)? + TAG.len()..];
    rest[..rest.find('<')?].trim().parse().ok()
}

/// Puts the frame cap in Roblox's own saved settings, and without one puts
/// back what was there before the first.
pub fn save_framerate_cap(data: &Path, fps: Option<u32>) -> std::io::Result<()> {
    let file = data.join("files/appData/GlobalBasicSettings_13.xml");
    let before = data.join("frame-cap-before.txt");
    let Ok(xml) = std::fs::read_to_string(&file) else { return Ok(()) };
    let now = framerate_cap(&xml);
    // Roblox's own menu stops there, so more can only be from Tonic.
    let ours = now.is_some_and(|n| n > MAX_TARGET_FPS as i32);
    let kept = std::fs::read_to_string(&before).ok();
    let wanted = match (fps, &kept) {
        (Some(fps), _) => fps as i32,
        (None, Some(kept)) => kept.trim().parse().unwrap_or(-1),
        (None, None) if ours => -1,
        (None, None) => return Ok(()),
    };
    if fps.is_some() && kept.is_none() {
        std::fs::write(&before, now.filter(|_| !ours).unwrap_or(-1).to_string())?;
    }
    if let Some(xml) = with_framerate_cap(&xml, wanted) {
        std::fs::write(&file, xml)?;
    }
    if fps.is_none() && kept.is_some() {
        std::fs::remove_file(&before)?;
    }
    Ok(())
}

/// Nothing to do in a file that is not one.
fn with_framerate_cap(xml: &str, fps: i32) -> Option<String> {
    if let Some(at) = xml.find(TAG) {
        let from = at + TAG.len();
        let to = from + xml[from..].find('<')?;
        return Some(format!("{}{fps}{}", &xml[..from], &xml[to..]));
    }
    let at = xml.find("<Properties>")? + "<Properties>".len();
    Some(format!("{}\n{TAG}{fps}</int>{}", &xml[..at], &xml[at..]))
}

/// The engine's settings document with the player's flags over it.
pub fn with_flags(document: &str, flags: &str) -> Result<String, String> {
    let mut document: Value = serde_json::from_str(document).map_err(|e| e.to_string())?;
    let flags: Map<String, Value> = serde_json::from_str(flags).map_err(|e| e.to_string())?;
    let all = document["applicationSettings"].as_object_mut().ok_or("no applicationSettings")?;
    for (name, value) in flags {
        let value = match value {
            Value::String(s) => s,
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Number(n) => n.to_string(),
            _ => return Err(format!("{name} is not a word, a number or true/false")),
        };
        all.insert(name, Value::String(value));
    }
    Ok(document.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_go_over_the_document() {
        let out = with_flags(r#"{"applicationSettings":{"A":"1","B":"False"}}"#, r#"{"B":true,"C":5}"#).unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["applicationSettings"], serde_json::json!({"A":"1","B":"True","C":"5"}));
        assert!(with_flags(r#"{"applicationSettings":{}}"#, r#"{"A":[1]}"#).is_err());
    }

    #[test]
    fn present_mode_outranks_vsync() {
        let env = |json: &str| {
            let mut run = Command::new("x");
            Settings(serde_json::from_str(json).unwrap()).apply(&mut run);
            run.get_envs()
                .find(|(k, _)| *k == "CORDIAL_WIN_PRESENT")
                .and_then(|(_, v)| v.map(|v| v.to_string_lossy().into_owned()))
        };
        assert_eq!(env(r#"{"vsync":"off","present_mode":"mailbox"}"#).as_deref(), Some("mailbox"));
        assert_eq!(env(r#"{"vsync":"off"}"#).as_deref(), Some("immediate"));
        assert_eq!(env("{}"), None);
        assert_eq!(env(r#"{"fps_cap":500}"#).as_deref(), Some("mailbox"));
    }

    #[test]
    fn the_sandbox_is_on_unless_turned_off() {
        let env = |json: &str| {
            let mut run = Command::new("x");
            Settings(serde_json::from_str(json).unwrap()).apply(&mut run);
            run.get_envs().find(|(k, _)| *k == "TONIC_SANDBOX").and_then(|(_, v)| v.map(|v| v.to_owned()))
        };
        assert_eq!(env(r#"{"sandbox":false}"#).as_deref(), Some("0".as_ref()));
        assert_eq!(env(r#"{"sandbox":true}"#), None);
        assert_eq!(env("{}"), None);
    }

    #[test]
    fn a_frame_cap() {
        let at = |json: &str| Settings(serde_json::from_str(json).unwrap()).fps_cap();
        assert_eq!(at(r#"{"fps_cap":9999}"#), Some(240));
        assert_eq!(at(r#"{"fps_cap":"1"}"#), Some(1));
        assert_eq!(at(r#"{"fps_cap":0}"#), None);
        assert_eq!(at(r#"{"fps_cap":""}"#), None);
        assert_eq!(engine_flags(Some(240), "", 8)["DFIntTaskSchedulerTargetFps"], "240");
        let over = engine_flags(Some(241), "", 8);
        assert_eq!(over["DFIntTaskSchedulerTargetFps"], "240");
        assert!(!over.contains_key("FFlagApplicationFrameRatePolicy"));
        assert!(!over.contains_key("FFlagApplicationFrameRateClampToDisplay"));
        assert!(!over.contains_key("FLogApplicationFrameRate"));
        assert!(engine_flags(None, "balanced", 8).is_empty());
        let xml = "<roblox><Properties></Properties></roblox>";
        let once = with_framerate_cap(xml, 500).unwrap();
        assert!(once.contains("<int name=\"FramerateCap\">500</int>"));
        assert_eq!(with_framerate_cap(&once, 75).unwrap(), once.replace(">500<", ">75<"));
        assert_eq!(with_framerate_cap("not it", 75), None);
    }

    #[test]
    fn clearing_the_cap_puts_robloxs_back() {
        let data = std::env::temp_dir().join(format!("tonic-cap-{}", std::process::id()));
        std::fs::create_dir_all(data.join("files/appData")).unwrap();
        let file = data.join("files/appData/GlobalBasicSettings_13.xml");
        let start = |n: i32| std::fs::write(&file, format!("<Properties>\n{TAG}{n}</int></Properties>")).unwrap();
        let now = || framerate_cap(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let run = |fps| save_framerate_cap(&data, fps).unwrap();
        start(144);
        run(None);
        assert_eq!(now(), 144);
        run(Some(60));
        run(Some(90));
        assert_eq!(now(), 90);
        run(None);
        assert_eq!(now(), 144);
        // Left by a Tonic that kept no note of it.
        start(9999);
        run(None);
        assert_eq!(now(), -1);
        start(9999);
        run(Some(60));
        run(None);
        assert_eq!(now(), -1);
        std::fs::remove_dir_all(&data).unwrap();
    }}
