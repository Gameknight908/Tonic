// SPDX-License-Identifier: GPL-3.0-or-later
//! Copied from Tonic for Windows (`cordial-win-load/src/packs.rs`), as the menu
//! asks the game's own program to download.
//!
//! Effect packs for the depth shaders: what Extravi's Bloxshade installs, and
//! ReShade's `EffectPackages.ini` as Extravi keeps it. The panel in the game
//! lists them and downloads the ones the player ticks. Nothing of theirs ships
//! with Tonic: each pack has its own licence.

use std::io::{Read as _, Seek, Write as _};
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use ureq::http::Uri;

/// The first argument that makes this program the panel's downloader.
pub const COMMAND: &str = "--effects";

const CATALOGUE: &str = "https://raw.githubusercontent.com/Extravi/effect-catalogue/main/EffectPackages.ini";

const BLOXSHADE: &str = "Bloxshade";

/// One archive, and which folders of it go where. No folders means it is laid
/// out as ReShade expects.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    url: String,
    /// A folder of the archive, without what is below it, and the folder its
    /// effects get under `Shaders`.
    folders: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Default, PartialEq)]
pub struct Pack {
    /// Also the name of its folder.
    pub name: String,
    pub about: String,
    sources: Vec<Source>,
    /// Others build on it, so it comes with whatever is picked first.
    pub required: bool,
    /// From Extravi's Bloxshade rather than from the catalogue.
    pub bloxshade: bool,
    deny: Vec<String>,
    /// An archive of presets made for it.
    presets: Option<&'static str>,
}

/// What Bloxshade's installer downloads, at the same commits and in the same
/// order: where two archives have a file of one name, the first one's is kept.
const BLOXSHADE_SOURCES: &[(&str, &[(&str, &str)])] = &[
    ("crosire/reshade-shaders/archive/6b452c4a101ccb228c4986560a51c571473c517b", &[("ShadersAndTextures", "")]),
    ("CeeJayDK/SweetFX/archive/a792aee788c6203385a858ebdea82a77f81c67f0", &[("Shaders", ""), ("Textures", "")]),
    (
        "Extravi/prod80-ReShade-Repository/archive/75060ee709b6aa9eff9d0f8fbaaa18c9c3ab8e9f",
        &[("Shaders", ""), ("Textures", "")],
    ),
    ("crosire/reshade-shaders/archive/fb9dcb99034759cd437610b7657307d52f8086ff", &[("Shaders", ""), ("Textures", "")]),
    ("martymcmodding/qUINT/archive/98fed77b26669202027f575a6d8f590426c21ebd", &[("Shaders", "")]),
    ("crosire/reshade-shaders/archive/1258f18337a1f186740a6c4cb747c1aa6f0d79a9", &[("Shaders", ""), ("Textures", "")]),
    (
        "Not-Smelly-Garbage/OldReshadeShaders/archive/86772ee94877f82a97c49af05b8bca84d9065de7",
        &[("Shaders", ""), ("Textures", "")],
    ),
    ("Fubaxiusz/fubax-shaders/archive/c83190dd11b26c75a51a1b452106c8d170771e28", &[("Shaders", ""), ("Textures", "")]),
    (
        "Otakumouse/stormshade/archive/6dad6589fe505e998b01295dc6c647b031386e74",
        &[
            ("v4.X/reshade-shaders/Shader Library/Recommended", ""),
            ("v4.X/reshade-shaders/Shaders", ""),
            ("v4.X/reshade-shaders/Textures", ""),
        ],
    ),
    ("Extravi/NiceGuy-Shaders/archive/4e9c00f0fb00b74fbc2bd0e63d290c140e23d493", &[("Shaders", ""), ("Textures", "")]),
    ("rj200/Glamarye_Fast_Effects_for_ReShade/archive/9dd9b826fa2cbea818ef1bc487e5f2e7f427c750", &[("Shaders", "")]),
    (
        "AlucardDH/dh-reshade-shaders/archive/f3ca553f9012caced93f273890d20ea427865fd5",
        &[("Shaders", ""), ("Textures", "")],
    ),
    ("BlueSkyDefender/AstrayFX/archive/910e3213a846b34dd65d94e84b61b61fca69dd6d", &[("Shaders", "")]),
    (
        "luluco250/FXShaders/archive/76365e35c48e30170985ca371e67d8daf8eb9a98",
        &[("Shaders", ""), ("Shaders/FXShaders", "FXShaders"), ("Textures", "")],
    ),
    (
        "Extravi/ansel-shaders/archive/c286b39f3dc680c6c98f154f512a5109e213aa67",
        &[("cMotionBlur", ""), ("Zeal_RimLight", "")],
    ),
    ("bituq/ZealShaders/archive/e4753908efda49d5423f4e0395161608c9207e2e", &[("Shaders", "")]),
    (
        "Fubaxiusz/fubax-shaders-dev/archive/023c080ac489fbe09b1c8e2975eaee340d7a0745",
        &[("Shaders", ""), ("Textures", "")],
    ),
];

/// The effects its installer takes out again, and the shared headers: its own
/// are for Nvidia's Ansel, and the Standard pack brings ReShade's.
const BLOXSHADE_DENY: &[&str] =
    &["DOF.fx", "FakeMotionBlur.fx", "MotionBlur.fx", "NiceGuy_Lamps.fx", "ReShade.fxh", "ReShadeUI.fxh"];

/// The presets its installer adds, at a fixed commit.
const BLOXSHADE_PRESETS: &str = "https://raw.githubusercontent.com/Extravi/extravi.github.io/0a603d7c44640c62719a4b67aed65eb47c8c4ed9/update/ansel-presets.zip";

/// Bloxshade's effects as one pack, and the two Extravi keeps beside it.
fn extravi() -> Vec<Pack> {
    let of = |name: &str, about: &str, sources: Vec<Source>| Pack {
        name: name.to_owned(),
        about: about.to_owned(),
        sources,
        bloxshade: true,
        ..Pack::default()
    };
    let main = |repository: &str| {
        vec![Source {
            url: format!("https://github.com/Extravi/{repository}/archive/refs/heads/main.zip"),
            folders: &[],
        }]
    };
    let all = BLOXSHADE_SOURCES
        .iter()
        .map(|&(at, folders)| Source { url: format!("https://github.com/{at}.zip"), folders })
        .collect();
    vec![
        Pack {
            deny: BLOXSHADE_DENY.iter().map(|&f| f.to_owned()).collect(),
            presets: Some(BLOXSHADE_PRESETS),
            ..of(BLOXSHADE, "Extravi's Bloxshade: all its effects and presets. A large download.", all)
        },
        of("GILT by Extravi", "Global illumination.", main("GILT")),
        of(
            "SimpleDisplayDepth by Extravi",
            "Shows the depth buffer, to check that depth works.",
            main("SimpleDisplayDepth"),
        ),
    ]
}

/// Whether `name` can be a folder of its own and nothing else.
fn is_folder_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', '-', ' '])
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
}

fn parse(ini: &str) -> Vec<Pack> {
    let mut packs: Vec<Pack> = Vec::new();
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            packs.push(Pack::default());
            continue;
        }
        let (Some((key, value)), Some(pack)) = (line.split_once('='), packs.last_mut()) else { continue };
        match key {
            "PackageName" => pack.name = value.to_owned(),
            "PackageDescription" => pack.about = value.replace('\t', " "),
            "DownloadUrl" if value.starts_with("https://github.com/") => {
                pack.sources = vec![Source { url: value.to_owned(), folders: &[] }];
            }
            "Required" => pack.required = value == "1",
            "DenyEffectFiles" => pack.deny = value.split(',').map(|f| f.trim().to_owned()).collect(),
            _ => {}
        }
    }
    packs.retain(|p| is_folder_name(&p.name) && !p.sources.is_empty());
    packs
}

/// https, to GitHub and its file hosts only.
fn allowed(url: &str) -> bool {
    let Ok(uri) = url.parse::<Uri>() else { return false };
    let host = uri.host().unwrap_or_default();
    uri.scheme_str() == Some("https")
        && !uri.authority().is_some_and(|a| a.as_str().contains('@'))
        && ["github.com", "githubusercontent.com"].iter().any(|a| host == *a || host.ends_with(&format!(".{a}")))
}

/// Redirects are followed by hand, so that each one is checked too.
fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let mut at = url.to_owned();
    for _ in 0..8 {
        if !allowed(&at) {
            return Err(format!("{at} is not on GitHub"));
        }
        let mut response = agent.get(&at).call().map_err(|e| e.to_string())?;
        match response.status().as_u16() {
            200 => {
                let mut bytes = Vec::new();
                let body = response.body_mut().with_config().limit(limit);
                body.reader().read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                return Ok(bytes);
            }
            301 | 302 | 303 | 307 | 308 => {
                let to = response.headers().get("location").and_then(|v| v.to_str().ok());
                at = to.ok_or("a redirect to nowhere")?.to_owned();
            }
            _ => return Err(format!("the answer was {}", response.status())),
        }
    }
    Err("too many redirects".into())
}

/// Extravi's own first, then the catalogue.
fn all() -> Result<Vec<Pack>, String> {
    let listed = parse(&String::from_utf8_lossy(&fetch(CATALOGUE, 1024 * 1024)?));
    if listed.is_empty() {
        return Err("the list has no packs in it".into());
    }
    Ok(extravi().into_iter().chain(listed).collect())
}

/// Where packs go, a folder each: inside the one VKIntox already searches.
fn folder(shaders: &Path) -> PathBuf {
    shaders.join("config").join("VKIntox").join("reshade").join("catalogue")
}

fn installed(shaders: &Path, pack: &Pack) -> bool {
    folder(shaders).join(&pack.name).is_dir()
}

/// Download `pack` into the add-on in `shaders`. It takes its place whole, or
/// what was there stays. Tells of the archives a new pack had to do without.
fn install(shaders: &Path, pack: &Pack) -> Result<Vec<String>, String> {
    let said = |e: std::io::Error| e.to_string();
    let new = shaders.join("downloading");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(said)?;
    let got: Vec<_> = std::thread::scope(|s| {
        let running: Vec<_> = pack.sources.iter().map(|from| s.spawn(|| fetch(&from.url, 500 * 1024 * 1024))).collect();
        running.into_iter().map(|r| r.join().unwrap_or_else(|_| Err("the download stopped".into()))).collect()
    });
    let mut without = Vec::new();
    for (from, bytes) in pack.sources.iter().zip(got) {
        if let Err(e) = bytes.and_then(|b| unpack(&new, from, &pack.deny, std::io::Cursor::new(b))) {
            without.push(format!("{}: {e}", from.url));
        }
    }
    let nothing = without.len() == pack.sources.len();
    if let Some(url) = pack.presets {
        let got = fetch(url, 10 * 1024 * 1024);
        if let Err(e) = got.and_then(|b| unpack_presets(&new.join(PRESETS), std::io::Cursor::new(b))) {
            without.push(format!("its presets: {e}"));
        }
    }
    let result = if nothing || (!without.is_empty() && installed(shaders, pack)) {
        Err(without.join("; "))
    } else {
        remove(shaders, &pack.name)
            .and_then(|()| std::fs::create_dir_all(folder(shaders)))
            .and_then(|()| std::fs::rename(&new, folder(shaders).join(&pack.name)))
            .and_then(|()| add_presets(shaders, &pack.name))
            .map(|()| without)
            .map_err(said)
    };
    let _ = std::fs::remove_dir_all(&new);
    result
}

/// The folder of a pack that keeps its presets as they came.
const PRESETS: &str = "Presets";

/// Each preset of a pack: as it came, and its place in the panel's list.
fn presets(shaders: &Path, name: &str) -> Vec<(PathBuf, PathBuf)> {
    let list = shaders.join("config").join("VKIntox").join("configs").join("shaders");
    let Ok(files) = std::fs::read_dir(folder(shaders).join(name).join(PRESETS)) else { return Vec::new() };
    files.flatten().map(|f| (f.path(), list.join(f.file_name()))).collect()
}

/// Put a pack's presets in the panel's list, but not over one that is there:
/// the panel saves the player's changes into it. One without effects is what
/// the panel leaves of a preset it opened while the pack was away.
fn add_presets(shaders: &Path, name: &str) -> std::io::Result<()> {
    for (from, to) in presets(shaders, name) {
        let empty = std::fs::read_to_string(&to).is_ok_and(|t| t.lines().any(|l| l.trim() == "Techniques="));
        if empty {
            // The panel's own list of its effects, which counts before the preset.
            let file = to.file_name().unwrap_or_default().to_string_lossy();
            let _ = std::fs::remove_file(to.with_file_name(format!(".{file}_disabled-effectvalues")));
        }
        if empty || !to.exists() {
            std::fs::create_dir_all(to.parent().expect("it is in a folder"))?;
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}

/// Take a pack away, with those of its presets that are still as they came.
fn remove(shaders: &Path, name: &str) -> std::io::Result<()> {
    for (from, to) in presets(shaders, name) {
        if std::fs::read(&to).is_ok_and(|now| std::fs::read(from).is_ok_and(|then| now == then)) {
            std::fs::remove_file(to)?;
        }
    }
    match std::fs::remove_dir_all(folder(shaders).join(name)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Bloxshade's presets, as ReShade writes them and under names without the
/// marks that only sort them.
fn unpack_presets(into: &Path, archive: impl std::io::Read + Seek) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(archive).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(into).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(path) = entry.enclosed_name() else { continue };
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ini")) {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        let name = name.trim_start_matches(['!', '-', ' ']);
        if !is_folder_name(name) {
            continue;
        }
        let mut text = String::new();
        entry.read_to_string(&mut text).map_err(|e| format!("{name}: {e}"))?;
        std::fs::write(into.join(name), preset(&text)).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

/// Ansel names an effect by its file alone; ReShade wants a technique and a file.
fn preset(ansel: &str) -> String {
    let mut out = String::new();
    for line in ansel.lines().map(str::trim) {
        if let Some(list) = line.strip_prefix("Techniques=") {
            let named: Vec<_> = list.split(',').filter(|t| !t.is_empty()).map(|t| format!("{t}@{t}.fx")).collect();
            out += &format!("Techniques={}\n", named.join(","));
        } else if !line.starts_with("TechniquesSorting=") {
            out += line;
            out.push('\n');
        }
    }
    out
}
/// The effects and textures of an archive, into `Shaders` and `Textures`.
fn unpack(into: &Path, from: &Source, deny: &[String], archive: impl std::io::Read + Seek) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(archive).map_err(|e| e.to_string())?;
    let names: Vec<String> = zip.file_names().map(str::to_owned).collect();
    let in_shaders = names.iter().any(|n| n.split('/').any(|p| p.eq_ignore_ascii_case("Shaders")));
    let mut found = 0;
    for name in names {
        let mut entry = zip.by_name(&name).map_err(|e| e.to_string())?;
        // None for a path that climbs out.
        let Some(path) = entry.enclosed_name() else { continue };
        let is = |kinds: &[&str]| path.extension().is_some_and(|e| kinds.iter().any(|k| e.eq_ignore_ascii_case(k)));
        let effect = is(&["fx", "fxh"]);
        let parts: Vec<Component> = path.components().collect();
        let at = |top: &str| parts.iter().position(|p| p.as_os_str().eq_ignore_ascii_case(top));
        let below = |from: usize| parts.get(from..).unwrap_or_default().iter().collect::<PathBuf>();
        let to = if !from.folders.is_empty() {
            // The first part is the archive's own folder.
            let inside = below(1);
            let Some((_, sub)) = from.folders.iter().find(|(f, _)| inside.parent() == Some(Path::new(f))) else {
                continue;
            };
            let Some(file) = path.file_name() else { continue };
            if effect {
                Path::new("Shaders").join(sub).join(file)
            } else if is(&["png", "jpg", "jpeg", "bmp", "dds", "tga"]) {
                Path::new("Textures").join(file)
            } else {
                continue;
            }
        } else if let Some(i) = at("Textures") {
            Path::new("Textures").join(below(i + 1))
        } else if let Some(i) = at("Shaders") {
            Path::new("Shaders").join(below(i + 1))
        } else if effect && !in_shaders {
            Path::new("Shaders").join(below(1))
        } else {
            continue;
        };
        let denied = path.file_name().is_some_and(|f| deny.iter().any(|d| f.eq_ignore_ascii_case(d)));
        if entry.is_dir() || denied || to.components().count() < 2 {
            continue;
        }
        found += 1;
        let to = into.join(to);
        if to.exists() {
            continue;
        }
        std::fs::create_dir_all(to.parent().expect("it is in a folder")).map_err(|e| e.to_string())?;
        let mut file = std::fs::File::create(&to).map_err(|e| format!("{}: {e}", to.display()))?;
        let written = if to.ends_with("NGLighting-Shader.fxh") && !from.folders.is_empty() {
            // Bloxshade's copy leans on the header it has for Ansel.
            let mut text = String::new();
            entry.read_to_string(&mut text).and_then(|_| {
                file.write_all(
                    text.replace("= AspectRatio", "= ReShade::AspectRatio")
                        .replace("getPix()", "ReShade::PixelSize")
                        .as_bytes(),
                )
            })
        } else {
            std::io::copy(&mut entry, &mut file).map(drop)
        };
        written.map_err(|e| format!("{}: {e}", to.display()))?;
    }
    if found == 0 {
        return Err("there are no effects or textures in the download".into());
    }
    Ok(())
}

/// The panel in the game runs this program with [`COMMAND`] and reads a line
/// for each thing that happens, its parts split by tabs:
///
/// - `list`: `pack`, group, name, `1` if installed, about
/// - `get` and names: `note` and a text; `installed` and a name
/// - `remove` and names: `removed` and a name
/// - any of them: `failed` and a text
pub fn run(args: &[String]) -> ExitCode {
    let Some(shaders) = crate::shaders::folder() else { return ExitCode::FAILURE };
    let Some((what, names)) = args.split_first() else { return ExitCode::FAILURE };
    if what == "remove" {
        for name in names.iter().filter(|n| is_folder_name(n)) {
            match remove(&shaders, name) {
                Ok(()) => println!("removed\t{name}"),
                Err(e) => println!("failed\t{name}: {e}"),
            }
        }
        return ExitCode::SUCCESS;
    }
    let packs = match all() {
        Ok(packs) => packs,
        Err(e) => {
            println!("failed\tCould not get the list: {e}");
            return ExitCode::FAILURE;
        }
    };
    match what.as_str() {
        "list" => {
            for p in &packs {
                let group = if p.bloxshade { "Bloxshade" } else { "More packs" };
                println!("pack\t{group}\t{}\t{}\t{}", p.name, u8::from(installed(&shaders, p)), p.about);
            }
        }
        "get" => {
            let picked: Vec<_> =
                packs.iter().filter(|p| names.contains(&p.name) || (p.required && !installed(&shaders, p))).collect();
            for (n, pack) in picked.iter().enumerate() {
                println!("note\tDownloading {} of {}: {}", n + 1, picked.len(), pack.name);
                match install(&shaders, pack) {
                    Ok(without) => {
                        println!("installed\t{}", pack.name);
                        for e in without {
                            println!("failed\t{} is there, but without {e}", pack.name);
                        }
                    }
                    Err(e) => println!("failed\t{}: {e}", pack.name),
                }
            }
        }
        _ => return ExitCode::FAILURE,
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[00]\nRequired=1\nPackageName=Standard\nDownloadUrl=https://github.com/a/b/archive/slim.zip\n\n\
        [01]\nPackageName=Otis\nDownloadUrl=https://github.com/c/d/archive/master.zip\nDenyEffectFiles=Template.fx\n\
        [02]\nPackageName=Elsewhere\nDownloadUrl=https://example.com/x.zip\n\
        [03]\nPackageName=..\\Out\nDownloadUrl=https://github.com/e/f/archive/master.zip\n";

    fn archive(names: &[&str]) -> std::io::Cursor<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in names {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(name.as_bytes()).unwrap();
        }
        zip.finish().unwrap()
    }

    #[test]
    fn only_https_on_github_is_fetched() {
        assert!(allowed("https://github.com/a") && allowed("https://codeload.github.com/a"));
        for no in ["http://github.com/a", "https://evilgithub.com/a", "https://github.com@evil.example/a", "/a"] {
            assert!(!allowed(no), "{no}");
        }
    }

    #[test]
    fn the_list_is_read_and_nothing_climbs_or_leaves_github() {
        let packs = parse(INI);
        assert_eq!(packs.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Standard", "Otis"]);
        assert!(packs[0].required && !packs[1].required);
        assert!(extravi().iter().all(|p| is_folder_name(&p.name) && p.bloxshade));
    }

    #[test]
    fn a_pack_laid_out_for_reshade_is_unpacked() {
        let at = std::env::temp_dir().join(format!("tonic-packs-{}", std::process::id()));
        let zip = archive(&[
            "r-main/Shaders/a/A.fx",
            "r-main/Shaders/Template.fx",
            "r-main/Textures/t.png",
            "r-main/README.md",
        ]);
        let pack = &parse(INI)[1];
        unpack(&at, &pack.sources[0], &pack.deny, zip).unwrap();
        assert!(at.join("Shaders/a/A.fx").is_file() && at.join("Textures/t.png").is_file());
        assert!(!at.join("Shaders/Template.fx").exists());
        assert!(unpack(&at, &pack.sources[0], &[], archive(&["r-main/README.md"])).is_err());
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn a_preset_is_rewritten_and_an_edited_one_is_kept() {
        let ansel = "Techniques=,qUINT_dof,SMAA\nTechniquesSorting=SMAA\n\n[SMAA.fx]\nOn=1.000000\n";
        let ours = "Techniques=qUINT_dof@qUINT_dof.fx,SMAA@SMAA.fx\n\n[SMAA.fx]\nOn=1.000000\n";
        assert_eq!(preset(ansel), ours);

        let at = std::env::temp_dir().join(format!("tonic-presets-{}", std::process::id()));
        let kept = folder(&at).join(BLOXSHADE).join(PRESETS);
        unpack_presets(&kept, archive(&["p/!- Bloxshade Ultra.ini", "p/- Bloxshade Low.ini", "p/x.txt"])).unwrap();
        add_presets(&at, BLOXSHADE).unwrap();
        let list = at.join("config/VKIntox/configs/shaders");
        assert_eq!(std::fs::read_dir(&list).unwrap().count(), 2);
        std::fs::write(list.join("Bloxshade Low.ini"), "mine").unwrap();
        add_presets(&at, BLOXSHADE).unwrap();
        remove(&at, BLOXSHADE).unwrap();
        assert!(!list.join("Bloxshade Ultra.ini").exists() && !kept.exists());
        assert_eq!(std::fs::read_to_string(list.join("Bloxshade Low.ini")).unwrap(), "mine");

        let beside = list.join(".Bloxshade Low.ini_disabled-effectvalues");
        std::fs::write(list.join("Bloxshade Low.ini"), "Techniques=\nTechniqueSorting=\n").unwrap();
        std::fs::write(&beside, "[VKINTOX]\nEffects=\n").unwrap();
        unpack_presets(&kept, archive(&["p/- Bloxshade Low.ini"])).unwrap();
        add_presets(&at, BLOXSHADE).unwrap();
        assert_eq!(std::fs::read_to_string(list.join("Bloxshade Low.ini")).unwrap(), "p/- Bloxshade Low.ini\n");
        assert!(!beside.exists());
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn bloxshade_takes_only_its_folders_and_the_first_of_a_name() {
        let at = std::env::temp_dir().join(format!("tonic-bloxshade-{}", std::process::id()));
        let pack = &extravi()[0];
        let zips = [
            archive(&["r/ShadersAndTextures/A.fx", "r/ShadersAndTextures/t.png", "r/ShadersAndTextures/ReShade.fxh"]),
            archive(&["s/Shaders/A.fx", "s/Shaders/deeper/B.fx", "s/Shaders/C.fx", "s/Shaders/DOF.fx"]),
        ];
        for (from, zip) in pack.sources.iter().zip(zips) {
            unpack(&at, from, &pack.deny, zip).unwrap();
        }
        assert_eq!(std::fs::read_to_string(at.join("Shaders/A.fx")).unwrap(), "r/ShadersAndTextures/A.fx");
        assert!(at.join("Shaders/C.fx").is_file() && at.join("Textures/t.png").is_file());
        for none in ["B.fx", "deeper", "DOF.fx", "ReShade.fxh"] {
            assert!(!at.join("Shaders").join(none).exists(), "{none}");
        }
        std::fs::remove_dir_all(at).unwrap();
    }
}
