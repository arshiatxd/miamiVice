//! The Mod Manager's catalog: script hooks and mods the launcher installs
//! from their GitHub release, pinned to a version and its SHA-256, scanned

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct CatalogMod {
    pub id: &'static str,
    pub name: &'static str,
    pub author: &'static str,
    pub license: &'static str,
    pub version: &'static str,
    pub repo: &'static str,
    pub allow_prerelease: bool,
    pub page: &'static str,
    pub about: &'static str,
    /// Optional small-font setup/activation hint shown under `about`.
    pub note: &'static str,
    /// The release package; `None` for a mod with no direct download.
    pub url: Option<&'static str>,
    pub sha256: &'static str,
    /// `(entry or entry prefix in the zip, destination beside the runtime)`.
    pub takes: &'static [(&'static str, &'static str)],
    /// Destinations kept when they already exist (the user's settings).
    pub keep: &'static [&'static str],
    /// Files renamed to `.disabled` to switch it off.
    pub switch: &'static [&'static str],
    /// Files and folders deleted on uninstall.
    pub owns: &'static [&'static str],
    /// The id of the hook it needs.
    pub requires: Option<&'static str>,
}

pub const CATALOG: &[CatalogMod] = &[
    CatalogMod {
        id: "vicehook",
        name: "ViceHook",
        author: "0x000NULL",
        license: "MIT",
        version: "0.28.1",
        repo: "0x000NULL/vicehook",
        allow_prerelease: false,
        page: "https://github.com/0x000NULL/vicehook/releases",
        about: "Active open-source script hook, .asi plugin loader, ViceMenu, and Lua/Luau/JS runtime (installed to mods\\). Note: Kerosene already bundles ViceHook.dll.",
        note: "",
        url: Some("https://github.com/0x000NULL/vicehook/releases/download/v0.28.1/ViceHook-0.28.1-windows-x64.zip"),
        sha256: "1f680106b9502a3d7cdaec89749875ab07e2cb22f9b08ca73a4272abf6870834",
        takes: &[("bin/", "mods/")],
        keep: &[],
        switch: &["mods/ViceHook.dll"],
        owns: &[
            "mods/ViceHook.dll",
            "mods/ViceJS.asi",
            "mods/ViceLua.asi",
            "mods/ViceLuau.asi",
            "mods/ViceMenu.asi",
            "mods/ViceModSdk.asi",
        ],
        requires: None,
    },
    CatalogMod {
        id: "kerosene",
        name: "Kerosene",
        author: "ACDevkit",
        license: "MIT",
        version: "0.10.2-alpha",
        repo: "ACDevkit/Kerosene",
        allow_prerelease: true,
        page: "https://github.com/ACDevkit/Kerosene",
        about: "Story-mode mod menu and trainer on the ViceHook script hook (included). Open it with F2, or RB + d-pad left on a controller.",
        note: "",
        url: Some("https://github.com/ACDevkit/Kerosene/releases/download/v0.10.2-alpha/Kerosene-0.10.2-alpha-larp.zip"),
        sha256: "09f676c91e06bfd9a51e638588f7f458307cdb94a07adc0d8b2ce0551d1b7c2b",
        takes: &[("mods/", "mods/")],
        keep: &[],
        switch: &["mods/Kerosene.asi", "mods/ViceHook.dll"],
        owns: &["mods/Kerosene.asi", "mods/ViceHook.dll", "mods/Kerosene"],
        requires: None,
    },
    CatalogMod {
        id: "vise",
        name: "VISE",
        author: "letilav0",
        license: "MIT",
        version: "0.9.5",
        repo: "letilav0/VISE",
        allow_prerelease: false,
        page: "https://github.com/letilav0/VISE",
        about: "VI Script Extender: loader for C++ .asi and Luau script plugins, with the VISE Menu (F10) and a mouse and keyboard plugin. Loaded through an xinput1_4.dll beside the runtime.",
        note: "Controller open chord is automatically disabled while Kerosene is enabled and restored to default when Kerosene is off.",
        url: Some("https://github.com/letilav0/VISE/releases/download/v0.9.5/VISE-Runner-Bundle-0.9.5-windows-x64.zip"),
        sha256: "d4295e512904354bd1932d01a71ea2cd91a9fd6718635e68794f2c75e584622e",
        takes: &[
            ("VISE-Runner-Bundle-0.9.5-windows-x64/xinput1_4.dll", "xinput1_4.dll"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/vise_core.dll", "vise_core.dll"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/vise.ini", "vise.ini"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/vise-bundle.json", "vise-bundle.json"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/plugins/vise-", "plugins/vise-"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/plugins/locales/", "plugins/locales/"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/profiles/", "profiles/"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/scripts/lib/", "scripts/lib/"),
            ("VISE-Runner-Bundle-0.9.5-windows-x64/licenses/", "licenses/vise/"),
        ],
        keep: &["vise.ini"],
        switch: &["xinput1_4.dll"],
        owns: &[
            "xinput1_4.dll",
            "vise_core.dll",
            "vise.ini",
            "vise-bundle.json",
            "vise.log",
            "plugins/vise-luau.asi",
            "plugins/vise-menu.asi",
            "plugins/vise-mnk.asi",
            "plugins/vise-textures.asi",
            "plugins/vise-vfs.asi",
            "plugins/locales",
            "profiles",
            "scripts/lib",
            "licenses/vise",
        ],
        requires: None,
    },
    CatalogMod {
        id: "vi_emotes",
        name: "VI Emotes",
        author: "skicarver522",
        license: "MIT",
        version: "2.0.1",
        repo: "skicarver522/VI-Emotes",
        allow_prerelease: false,
        page: "https://github.com/skicarver522/VI-Emotes",
        about: "157 Fortnite-style emotes and dances with custom skeletal poses, music, and NPC party sync (~594 MB). Prerequisite: VISE v0.9.5+ must be installed and switched on first. Hold B for the emote wheel, F10 for VISE menu settings, and Y for party sync.",
        note: "",
        url: Some("https://github.com/skicarver522/VI-Emotes/releases/download/v2.0.1/VI-Emotes-v2.0.1.zip"),
        sha256: "7812e1754d6a95b3b2e4d2173a0cd0e122dea43dd109e8db102c2d680005c652",
        takes: &[
            ("plugins/", "plugins/"),
            ("scripts/", "scripts/"),
            ("vi_emotes/", "vi_emotes/"),
        ],
        keep: &["plugins/vi-emotes-pose.ini"],
        switch: &["plugins/vi-emotes-pose.asi"],
        owns: &[
            "plugins/vi-emotes-pose.asi",
            "plugins/vi-emotes-pose.ini",
            "scripts/vi_emotes.luau",
            "scripts/lib/vi_emotes_list.luau",
            "scripts/lib/vi_emotes_rdr.luau",
            "scripts/lib/vi_emotes_queue.luau",
            "scripts/lib/vi_emotes_wpn.luau",
            "scripts/vi_emotes",
            "vi_emotes",
        ],
        requires: Some("vise"),
    },
    CatalogMod {
        id: "modmee",
        name: "Modmee Character Editor",
        author: "Modmee",
        license: "GPL-3.0",
        version: "0.30.1",
        repo: "Modmee/modmee-character-editor",
        allow_prerelease: false,
        page: "https://github.com/Modmee/modmee-character-editor",
        about: "In-game character editor: body, hair, clothes and whole looks. Press F5, or hold RB and press d-pad right. A VISE plugin.",
        note: "",
        url: Some("https://github.com/Modmee/modmee-character-editor/releases/download/v0.30.1/ModmeeCharacterEditor-0.30.1.zip"),
        sha256: "4d764aed15611eea7c3d45ef7016d5f6bc79b3fff42d7340bca692fa81110a66",
        takes: &[("plugins/", "plugins/"), ("LICENSE", "plugins/modmee_core/LICENSE")],
        keep: &[],
        switch: &["plugins/modmee.asi"],
        owns: &[
            "plugins/modmee.asi",
            "plugins/modmee_core",
            "plugins/modmee_controls_default.txt",
            "plugins/modmee_controls_default_072b3ff4.txt",
            "plugins/modmee_people.txt",
            "plugins/modmee_src_shape.txt",
        ],
        requires: Some("vise"),
    },
    CatalogMod {
        id: "spotify_radio",
        name: "GTA VI Spotify Radio",
        author: "c4k3ss",
        license: "MIT",
        version: "0.3.3",
        repo: "c4k3ss/GTA-VI-Spotify-Radio",
        allow_prerelease: false,
        page: "https://github.com/c4k3ss/GTA-VI-Spotify-Radio",
        about: "Adds your Spotify as a live station on the in-game radio wheel, played through the game's car speakers and audio mix.",
        note: "How to activate: install the Spotify desktop app (not web), turn ON Settings > Display > 'Show desktop overlay when using media keys', keep Normalize volume On (Normal) and Spotify volume at 100%, then enter a car and pick 'Spotify' on the radio wheel. Hold D-Pad Left + B/X (Circle/Square) to skip songs. Tested on Windows 11.",
        url: Some("https://github.com/c4k3ss/GTA-VI-Spotify-Radio/releases/download/v0.3.3/vi_radio.zip"),
        sha256: "5c2dad7fb0f85a396c52df0cb9ade1db6d9668092d4ff58827868a24e534faaf",
        takes: &[("vi_radio.asi", "mods/vi_radio.asi")],
        keep: &[],
        switch: &["mods/vi_radio.asi"],
        owns: &[
            "mods/vi_radio.asi",
            "mods/vi_radio.toml",
            "mods/vi_radio_loudness.txt",
        ],
        requires: None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Missing,
    On,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModIntegrity {
    Verified,
    ModifiedOnDisk,
    Partial,
    NotInstalled,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct InstalledModRecord {
    pub version: String,
    pub release_tag: String,
    #[serde(default)]
    pub installed_at_secs: u64,
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct ModInspection {
    pub state: State,
    pub integrity: ModIntegrity,
    pub installed_version: Option<String>,
    pub installed_tag: Option<String>,
    pub present_owned: usize,
    pub total_owned: usize,
    pub missing_owned: Vec<String>,
    pub modified_files: Vec<String>,
    pub installed_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedModDownload {
    pub version: String,
    pub release_tag: String,
    pub url: String,
    pub sha256: Option<String>,
    pub html_url: String,
}

#[derive(Clone, Debug)]
pub struct ModUpdateNotice {
    pub id: String,
    pub name: String,
    pub installed_ver: String,
    pub latest_ver: String,
    pub release_url: String,
    pub resolved: ResolvedModDownload,
}

#[derive(Clone, Debug, Default)]
pub struct ModUpdateState {
    pub checking: bool,
    pub checked_once: bool,
    pub last_checked_at: Option<Instant>,
    pub notices: Vec<ModUpdateNotice>,
    pub error: Option<String>,
}

struct ModInspectSnapshot {
    runtime_dir: String,
    updated_at: Instant,
    invalidated: bool,
    map: BTreeMap<&'static str, ModInspection>,
}

static MOD_INSPECT_CACHE: Mutex<Option<ModInspectSnapshot>> = Mutex::new(None);
static MOD_INSPECT_REFRESHING: AtomicBool = AtomicBool::new(false);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn manifest_path(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("miamivice_mod_versions.json")
}

fn load_manifest(runtime_dir: &str) -> BTreeMap<String, InstalledModRecord> {
    std::fs::read_to_string(manifest_path(runtime_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_manifest_record(runtime_dir: &str, id: &str, rec: InstalledModRecord) {
    let mut map = load_manifest(runtime_dir);
    map.insert(id.to_owned(), rec);
    if let Ok(json) = serde_json::to_string_pretty(&map) {
        let _ = std::fs::write(manifest_path(runtime_dir), json);
    }
}

fn remove_manifest_record(runtime_dir: &str, id: &str) {
    let mut map = load_manifest(runtime_dir);
    if map.remove(id).is_some()
        && let Ok(json) = serde_json::to_string_pretty(&map)
    {
        let _ = std::fs::write(manifest_path(runtime_dir), json);
    }
}

/// Invalidates cached mod inspections so freshly changed files re-verify on the next poll.
pub fn invalidate_inspection_cache() {
    if let Some(snap) = MOD_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        snap.invalidated = true;
    }
}

fn is_optional_owned(f: &str) -> bool {
    matches!(
        f.to_ascii_lowercase().as_str(),
        "vise.log"
            | "mods/vi_radio.toml"
            | "mods/vi_radio_loudness.txt"
            | "plugins/modmee_people.txt"
            | "plugins/modmee_src_shape.txt"
            | "plugins/modmee_controls_default.txt"
            | "plugins/modmee_controls_default_072b3ff4.txt"
    )
}

fn dir_size_bytes(path: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(path) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total += dir_size_bytes(&p);
        } else if let Ok(m) = std::fs::metadata(&p) {
            total += m.len();
        }
    }
    total
}

fn active_switch_path(root: &Path, rel: &str) -> Option<PathBuf> {
    let p = root.join(rel);
    if p.is_file() {
        return Some(p);
    }
    let off = disabled(&p);
    off.is_file().then_some(off)
}

/// Reads an installed mod's version from its bundle manifest or PE version header.
pub fn detect_on_disk_version(runtime_dir: &str, m: &CatalogMod) -> Option<String> {
    let root = Path::new(runtime_dir);
    if m.id == "vise" {
        let raw = std::fs::read_to_string(root.join("vise-bundle.json")).ok()?;
        let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
        let ver = val.get("version").and_then(|v| v.as_str())?.trim();
        if !ver.is_empty() {
            return Some(ver.to_owned());
        }
    }
    for rel in m.switch {
        if let Some(p) = active_switch_path(root, rel)
            && let Some(pe) = crate::file_track::cached_pe_version(&p)
        {
            return Some(pe.preferred().to_owned());
        }
    }
    None
}

/// Inspects one catalog mod's live state, owned file completeness, size, version, and hash integrity.
pub fn inspect_one(runtime_dir: &str, m: &CatalogMod) -> ModInspection {
    let manifest = load_manifest(runtime_dir);
    inspect_one_with_manifest(runtime_dir, m, &manifest)
}

fn inspect_one_with_manifest(
    runtime_dir: &str,
    m: &CatalogMod,
    manifest: &BTreeMap<String, InstalledModRecord>,
) -> ModInspection {
    let root = Path::new(runtime_dir);
    let st = state(runtime_dir, m);
    let rec = manifest.get(m.id);
    let mut present_owned = 0usize;
    let mut total_owned = 0usize;
    let mut missing_owned = Vec::new();
    let mut bytes = 0u64;

    for rel in m.owns {
        let optional = is_optional_owned(rel);
        let p = root.join(rel);
        let off = disabled(&p);
        let exists = if p.is_dir() {
            bytes += dir_size_bytes(&p);
            true
        } else if p.is_file() {
            bytes += std::fs::metadata(&p).map_or(0, |meta| meta.len());
            true
        } else if off.is_file() {
            bytes += std::fs::metadata(&off).map_or(0, |meta| meta.len());
            true
        } else {
            false
        };
        if !optional {
            total_owned += 1;
            if exists {
                present_owned += 1;
            } else {
                missing_owned.push((*rel).to_owned());
            }
        }
    }

    let mut modified_files = Vec::new();
    let mut manifest_verified = rec.is_some_and(|r| !r.files.is_empty());
    if st != State::Missing {
        if let Some(r) = rec {
            for (rel, want_sha) in &r.files {
                let Some(actual) = active_switch_path(root, rel) else {
                    modified_files.push(rel.clone());
                    manifest_verified = false;
                    continue;
                };
                if let Ok(got) = crate::file_track::cached_sha256(&actual)
                    && !got.eq_ignore_ascii_case(want_sha)
                {
                    modified_files.push(rel.clone());
                    manifest_verified = false;
                }
            }
        }
    } else {
        manifest_verified = false;
    }

    let integrity = if st == State::Missing && present_owned == 0 {
        ModIntegrity::NotInstalled
    } else if st == State::Missing || !missing_owned.is_empty() {
        ModIntegrity::Partial
    } else if !modified_files.is_empty() {
        ModIntegrity::ModifiedOnDisk
    } else {
        ModIntegrity::Verified
    };

    let installed_version = if st == State::Missing {
        None
    } else if manifest_verified {
        rec.map(|r| r.version.clone()).or_else(|| detect_on_disk_version(runtime_dir, m))
    } else {
        detect_on_disk_version(runtime_dir, m)
    };
    let installed_tag = if st == State::Missing {
        None
    } else if manifest_verified {
        rec.map(|r| r.release_tag.clone())
    } else {
        installed_version.as_ref().map(|v| format!("v{v}"))
    };

    ModInspection {
        state: st,
        integrity,
        installed_version,
        installed_tag,
        present_owned,
        total_owned,
        missing_owned,
        modified_files,
        installed_bytes: bytes,
    }
}

pub fn inspect_all(runtime_dir: &str) -> BTreeMap<&'static str, ModInspection> {
    let manifest = load_manifest(runtime_dir);
    CATALOG
        .iter()
        .map(|m| (m.id, inspect_one_with_manifest(runtime_dir, m, &manifest)))
        .collect()
}

/// Non-blocking cached catalog inspection; refreshes hashes off-thread when stale or invalidated.
pub fn inspect_all_cached(runtime_dir: &str, ctx: Option<&egui::Context>) -> BTreeMap<&'static str, ModInspection> {
    let mut initial = None;
    {
        let guard = MOD_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = guard.as_ref()
            && snap.runtime_dir == runtime_dir
        {
            if !snap.invalidated && snap.updated_at.elapsed() < Duration::from_secs(5) {
                return snap.map.clone();
            }
            initial = Some(snap.map.clone());
        }
    }
    if !MOD_INSPECT_REFRESHING.swap(true, Ordering::AcqRel) {
        let rt = runtime_dir.to_owned();
        let ctx_c = ctx.cloned();
        std::thread::spawn(move || {
            let fresh = inspect_all(&rt);
            *MOD_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(ModInspectSnapshot {
                runtime_dir: rt,
                updated_at: Instant::now(),
                invalidated: false,
                map: fresh,
            });
            MOD_INSPECT_REFRESHING.store(false, Ordering::Release);
            if let Some(c) = ctx_c {
                c.request_repaint();
            } else {
                crate::download::request_repaint();
            }
        });
    }
    initial.unwrap_or_else(|| {
        let manifest = load_manifest(runtime_dir);
        CATALOG
            .iter()
            .map(|m| {
                let st = state(runtime_dir, m);
                let rec = manifest.get(m.id);
                let insp = ModInspection {
                    state: st,
                    integrity: if st == State::Missing { ModIntegrity::NotInstalled } else { ModIntegrity::Verified },
                    installed_version: if st == State::Missing { None } else { rec.map(|r| r.version.clone()).or_else(|| detect_on_disk_version(runtime_dir, m)) },
                    installed_tag: if st == State::Missing { None } else { rec.map(|r| r.release_tag.clone()) },
                    present_owned: 0,
                    total_owned: m.owns.iter().filter(|f| !is_optional_owned(f)).count(),
                    missing_owned: Vec::new(),
                    modified_files: Vec::new(),
                    installed_bytes: 0,
                };
                (m.id, insp)
            })
            .collect()
    })
}

fn parse_digest(asset: &serde_json::Value) -> Option<String> {
    asset
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
}

/// Resolves the newest matching Windows release zip for a catalog mod from GitHub Releases JSON.
pub fn resolve_mod_release(m: &CatalogMod, releases_json: &serde_json::Value) -> Option<ResolvedModDownload> {
    let arr = releases_json.as_array()?;
    let mut best: Option<ResolvedModDownload> = None;
    for rel in arr {
        if rel.get("draft").and_then(|b| b.as_bool()).unwrap_or(false) {
            continue;
        }
        if !m.allow_prerelease && rel.get("prerelease").and_then(|b| b.as_bool()).unwrap_or(false) {
            continue;
        }
        let Some(tag) = rel.get("tag_name").and_then(|t| t.as_str()).map(str::trim) else {
            continue;
        };
        let Some(assets) = rel.get("assets").and_then(|a| a.as_array()) else {
            continue;
        };
        let matched = assets.iter().find(|a| {
            let Some(name) = a.get("name").and_then(|n| n.as_str()) else {
                return false;
            };
            let low = name.to_ascii_lowercase();
            if !low.ends_with(".zip") {
                return false;
            }
            match m.id {
                "vicehook" => low.contains("windows-x64"),
                "kerosene" => low.contains("larp") || low.contains("kerosene"),
                "vise" => low.contains("vise-runner-bundle") && low.contains("windows-x64"),
                "vi_emotes" => low.contains("vi-emotes"),
                "modmee" => low.contains("modmee"),
                "spotify_radio" => low.contains("vi_radio") || low.contains("spotify"),
                _ => true,
            }
        });
        let Some(asset) = matched else {
            continue;
        };
        let Some(url) = asset.get("browser_download_url").and_then(|u| u.as_str()) else {
            continue;
        };
        let version = tag.trim_start_matches(['v', 'V']).to_owned();
        let html_url = rel
            .get("html_url")
            .and_then(|u| u.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://github.com/{}/releases/tag/{tag}", m.repo));
        let candidate = ResolvedModDownload {
            version,
            release_tag: tag.to_owned(),
            url: url.to_owned(),
            sha256: parse_digest(asset),
            html_url,
        };
        let replace = best
            .as_ref()
            .is_none_or(|cur| crate::file_track::is_newer_tag(&candidate.version, &cur.version));
        if replace {
            best = Some(candidate);
        }
    }
    best
}

fn pinned_resolved(m: &CatalogMod) -> Option<ResolvedModDownload> {
    let url = m.url?;
    Some(ResolvedModDownload {
        version: m.version.to_owned(),
        release_tag: format!("v{}", m.version),
        url: url.to_owned(),
        sha256: (!m.sha256.is_empty()).then(|| m.sha256.to_owned()),
        html_url: m.page.to_owned(),
    })
}

fn local_mod_notices(inspections: &BTreeMap<&'static str, ModInspection>) -> Vec<ModUpdateNotice> {
    let mut out = Vec::new();
    for m in CATALOG {
        let Some(insp) = inspections.get(m.id) else {
            continue;
        };
        if insp.state == State::Missing {
            continue;
        }
        let Some(ref cur) = insp.installed_version else {
            continue;
        };
        if crate::file_track::is_newer_tag(m.version, cur)
            && let Some(resolved) = pinned_resolved(m)
        {
            out.push(ModUpdateNotice {
                id: m.id.to_owned(),
                name: m.name.to_owned(),
                installed_ver: cur.clone(),
                latest_ver: m.version.to_owned(),
                release_url: m.page.to_owned(),
                resolved,
            });
        }
    }
    out
}

fn fetch_mod_releases(repo: &str) -> Option<serde_json::Value> {
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=8");
    let out = quiet(
        Command::new("curl.exe")
            .args([
                "-sSL",
                "--retry",
                "1",
                "--retry-delay",
                "1",
                "--max-time",
                "8",
                "-H",
                concat!("User-Agent: MiamiViceLauncher/", env!("CARGO_PKG_VERSION")),
                "-H",
                "Accept: application/vnd.github+json",
            ])
            .arg(url),
    )
    .output()
    .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

/// Checks installed catalog mods against pinned catalog versions without network access.
pub fn spawn_mod_local_check(runtime_dir: String, state: Arc<Mutex<ModUpdateState>>) {
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if st.checking {
            return;
        }
        st.checking = true;
    }
    std::thread::spawn(move || {
        let inspections = inspect_all(&runtime_dir);
        let local = local_mod_notices(&inspections);
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        let mut merged: Vec<ModUpdateNotice> = st
            .notices
            .iter()
            .filter(|n| !local.iter().any(|l| l.id == n.id))
            .filter(|n| inspections.get(n.id.as_str()).is_some_and(|i| i.state != State::Missing))
            .cloned()
            .collect();
        merged.extend(local);
        st.notices = merged;
        st.checked_once = true;
        st.checking = false;
        drop(st);
        crate::download::request_repaint();
    });
}

/// Checks installed catalog mods against GitHub Releases for newer Windows zip builds.
pub fn spawn_mod_online_check(runtime_dir: String, state: Arc<Mutex<ModUpdateState>>) {
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if st.checking {
            return;
        }
        st.checking = true;
        st.error = None;
    }
    crate::download::request_repaint();
    std::thread::spawn(move || {
        let inspections = inspect_all(&runtime_dir);
        let mut out = Vec::new();
        let mut queried = 0usize;
        let mut succeeded = 0usize;
        for m in CATALOG {
            let Some(insp) = inspections.get(m.id) else {
                continue;
            };
            if insp.state == State::Missing {
                continue;
            }
            queried += 1;
            let cur_ver = insp.installed_version.as_deref().unwrap_or(m.version);
            if let Some(json) = fetch_mod_releases(m.repo) {
                succeeded += 1;
                if let Some(resolved) = resolve_mod_release(m, &json)
                    && crate::file_track::is_newer_tag(&resolved.version, cur_ver)
                {
                    out.push(ModUpdateNotice {
                        id: m.id.to_owned(),
                        name: m.name.to_owned(),
                        installed_ver: cur_ver.to_owned(),
                        latest_ver: resolved.version.clone(),
                        release_url: resolved.html_url.clone(),
                        resolved,
                    });
                    continue;
                }
            }
            if crate::file_track::is_newer_tag(m.version, cur_ver)
                && let Some(resolved) = pinned_resolved(m)
            {
                out.push(ModUpdateNotice {
                    id: m.id.to_owned(),
                    name: m.name.to_owned(),
                    installed_ver: cur_ver.to_owned(),
                    latest_ver: m.version.to_owned(),
                    release_url: m.page.to_owned(),
                    resolved,
                });
            }
        }
        let err = if queried > 0 && succeeded == 0 {
            Some("Could not reach GitHub API to check mod updates.".to_owned())
        } else {
            None
        };
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.notices = out;
        st.error = err;
        if st.error.is_none() || st.last_checked_at.is_none() {
            st.last_checked_at = Some(Instant::now());
        }
        st.checked_once = true;
        st.checking = false;
        drop(st);
        crate::download::request_repaint();
    });
}

fn disabled(p: &Path) -> PathBuf {
    PathBuf::from(format!("{}.disabled", p.display()))
}

pub fn find(id: &str) -> Option<&'static CatalogMod> {
    CATALOG.iter().find(|m| m.id == id)
}

pub fn state(runtime_dir: &str, m: &CatalogMod) -> State {
    let root = Path::new(runtime_dir);
    if m.switch.is_empty() {
        return State::Missing;
    }
    let files: Vec<PathBuf> = m.switch.iter().map(|f| root.join(f)).collect();
    if files.iter().all(|f| f.is_file()) {
        State::On
    } else if files.iter().all(|f| f.is_file() || disabled(f).is_file()) {
        State::Off
    } else {
        State::Missing
    }
}

pub fn scripthook_installed(runtime_dir: &str) -> bool {
    Path::new(runtime_dir).join("scripthook").join("shvi").join("ScriptHookVI.dll").is_file()
}

pub fn is_on(runtime_dir: &str, id: &str) -> bool {
    if id == "scripthook" {
        return scripthook_installed(runtime_dir);
    }
    find(id).is_some_and(|m| state(runtime_dir, m) == State::On)
}

/// The hook `m` needs while that hook is not installed and on.
pub fn blocked_by(runtime_dir: &str, m: &CatalogMod) -> Option<&'static CatalogMod> {
    let req = find(m.requires?)?;
    (state(runtime_dir, req) != State::On).then_some(req)
}

/// Kerosene's hotkeys as the launcher sets them: the menu on F2, the rest on keys
/// the runtime (F1, F3, F7 to F10) and VISE's menu (F4) do not use. Kerosene does
/// not know the runtime by its program name, so its automatic keys would clash.
pub const KEROSENE_KEYS: [(&str, &str); 5] = [
    ("menu_key", "F2"),
    ("clean_key", "End"),
    ("ghost_key", "Home"),
    ("noclip_key", "F11"),
    ("first_person_key", "F12"),
];

/// `text` (Kerosene's `settings.ini`) with `key=value`; a line for `key` is
/// replaced, else the line is added at the end. Everything else is kept.
pub fn ini_key(text: &str, key: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len() + 24);
    let mut done = false;
    for line in text.lines() {
        let t = line.trim_start();
        let is_key = !t.starts_with('#')
            && !t.starts_with(';')
            && t.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(key))
            && t.contains('=');
        if is_key {
            if !done {
                out.push_str(&format!("{key}={value}\r\n"));
                done = true;
            }
            continue;
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    if !done {
        out.push_str(&format!("{key}={value}\r\n"));
    }
    out
}

/// Writes [`KEROSENE_KEYS`] into `mods\Kerosene\settings.ini` when Kerosene is installed.
pub fn apply_kerosene_keys(runtime_dir: &str) -> std::io::Result<bool> {
    let dir = Path::new(runtime_dir).join("mods").join("Kerosene");
    let Some(k) = find("kerosene") else { return Ok(false) };
    if state(runtime_dir, k) == State::Missing || !dir.is_dir() {
        return Ok(false);
    }
    let path = dir.join("settings.ini");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new = KEROSENE_KEYS.iter().fold(text.clone(), |t, (key, value)| ini_key(&t, key, value));
    if new != text {
        std::fs::write(&path, new)?;
    }
    Ok(true)
}

/// Sets VISE Menu hotkey to F10 (VK 121) and disables its controller chord while Kerosene is also enabled.
pub fn apply_vise_menu_settings(runtime_dir: &str) -> std::io::Result<bool> {
    let plugins = Path::new(runtime_dir).join("plugins");
    if !plugins.join("vise-menu.asi").is_file() {
        return Ok(false);
    }
    let path = plugins.join("vise-menu-settings.json");
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut root: serde_json::Value = serde_json::from_str(&old).unwrap_or_else(|_| serde_json::json!({}));
    if !root.is_object() {
        root = serde_json::json!({});
    }
    let ui = root
        .as_object_mut()
        .unwrap()
        .entry("ui")
        .or_insert_with(|| serde_json::json!({}));
    if !ui.is_object() {
        *ui = serde_json::json!({});
    }
    let both_on = is_on(runtime_dir, "kerosene") && is_on(runtime_dir, "vise");
    let ui_obj = ui.as_object_mut().unwrap();
    ui_obj.insert("toggle_vk".to_owned(), serde_json::json!(121));
    ui_obj.insert("gamepad_enabled".to_owned(), serde_json::json!(!both_on));
    let new = serde_json::to_string_pretty(&root).unwrap_or_default() + "\n";
    if new != old {
        std::fs::write(&path, new)?;
        return Ok(true);
    }
    Ok(false)
}

/// A file in `mods\` the catalog installs, kept out of the library list.
pub fn owned_mod_file(name: &str) -> bool {
    owned_in("mods", name)
}

/// Returns true if `folder/name` is owned and managed by a catalog package.
pub fn owned_in(folder: &str, name: &str) -> bool {
    let prefix = format!("{}/", folder.trim_end_matches('/'));
    CATALOG
        .iter()
        .flat_map(|m| m.switch.iter().chain(m.owns.iter()))
        .filter_map(|f| f.strip_prefix(&prefix))
        .any(|f| !f.contains('/') && f.eq_ignore_ascii_case(name))
}

pub fn set_enabled(runtime_dir: &str, m: &CatalogMod, on: bool) -> Result<String, String> {
    let root = Path::new(runtime_dir);
    for f in m.switch {
        let plain = root.join(f);
        let off = disabled(&plain);
        let (from, to) = if on { (off, plain) } else { (plain, off) };
        if from.is_file() {
            std::fs::rename(&from, &to).map_err(|e| format!("Renaming {} (close the game first): {e}", from.display()))?;
        }
    }
    if matches!(m.id, "kerosene" | "vise") {
        let _ = apply_vise_menu_settings(runtime_dir);
    }
    invalidate_inspection_cache();
    crate::download::request_repaint();
    Ok(format!("{} {} from the next launch.", m.name, if on { "is on" } else { "is off" }))
}

pub fn uninstall(runtime_dir: &str, m: &CatalogMod) -> Result<String, String> {
    let root = Path::new(runtime_dir);
    for f in m.owns {
        let p = root.join(f);
        let r = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            let _ = std::fs::remove_file(disabled(&p));
            if p.exists() { std::fs::remove_file(&p) } else { Ok(()) }
        };
        r.map_err(|e| format!("Removing {} (close the game first): {e}", p.display()))?;
    }
    if m.id == "kerosene" {
        let _ = apply_vise_menu_settings(runtime_dir);
    }
    remove_manifest_record(runtime_dir, m.id);
    invalidate_inspection_cache();
    crate::download::request_repaint();
    Ok(format!("{} uninstalled.", m.name))
}

fn quoted(s: &str) -> String {
    s.replace('\'', "''")
}

const UNPACK: &str = r#"Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::OpenRead('@ZIP@')
$n = 0
try {
  $nonEmpty = @($z.Entries | Where-Object { $_.Length -gt 0 })
  $top = ''
  if ($nonEmpty.Count -gt 0 -and $nonEmpty[0].FullName.Contains('/')) {
    $cand = $nonEmpty[0].FullName.Split('/')[0] + '/'
    if (@($nonEmpty | Where-Object { -not $_.FullName.StartsWith($cand) }).Count -eq 0) { $top = $cand }
  }
  foreach ($e in $nonEmpty) {
    $f = $e.FullName
    if ($f -match '(^|/)\.\.(/|$)' -or $f -match '^[\\/]' -or $f -match ':') { exit 3 }
    $fs = if ($top -ne '' -and $f.StartsWith($top)) { $f.Substring($top.Length) } else { $f }
    foreach ($t in @(@TAKES@)) {
      $p, $d = $t -split '\|', 2
      $rest = $null
      if ($f.StartsWith($p)) {
        $rest = $f.Substring($p.Length)
      } elseif ($top -ne '' -and $p.StartsWith($top)) {
        $p2 = $p.Substring($top.Length)
        if ($fs.StartsWith($p2)) { $rest = $fs.Substring($p2.Length) }
      }
      if ($null -eq $rest) { continue }
      if ($rest -match '(?i)\.(pdb|bat)$' -or $rest -match '(^|/)\.disabled/') { break }
      $rel = $d + $rest
      $out = Join-Path '@ROOT@' ($rel -replace '/', '\')
      if ((Test-Path -LiteralPath $out) -and (@(@KEEP@) -contains $rel)) { break }
      New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null
      [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $out, $true)
      $n++
      break
    }
  }
} finally { $z.Dispose() }
if ($n -eq 0) { exit 5 }
exit 0"#;

fn unpack_script_for(zip: &Path, root: &Path, m: &CatalogMod, target_ver: &str) -> String {
    let list = |items: Vec<String>| items.iter().map(|s| format!("'{}'", quoted(s))).collect::<Vec<_>>().join(",");
    let takes = m
        .takes
        .iter()
        .map(|(p, d)| {
            let pat = if target_ver != m.version && p.contains(m.version) {
                p.replace(m.version, target_ver)
            } else {
                (*p).to_owned()
            };
            format!("{pat}|{d}")
        })
        .collect();
    UNPACK
        .replace("@ZIP@", &quoted(&zip.display().to_string()))
        .replace("@ROOT@", &quoted(&root.display().to_string()))
        .replace("@TAKES@", &list(takes))
        .replace("@KEEP@", &list(m.keep.iter().map(|k| (*k).to_owned()).collect()))
}

#[cfg(test)]
fn unpack_script(zip: &Path, root: &Path, m: &CatalogMod) -> String {
    unpack_script_for(zip, root, m, m.version)
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Downloads the pinned release, checks its SHA-256, scans it and unpacks it beside the runtime.
pub fn install(runtime_dir: &str, m: &CatalogMod) -> Result<String, String> {
    install_resolved(runtime_dir, m, None)
}

/// Downloads a pinned or dynamically resolved release, verifies SHA-256 when present, scans, and unpacks it.
pub fn install_resolved(
    runtime_dir: &str,
    m: &CatalogMod,
    resolved: Option<&ResolvedModDownload>,
) -> Result<String, String> {
    let (url, sha_opt, target_ver, target_tag) = if let Some(res) = resolved {
        (res.url.as_str(), res.sha256.as_deref(), res.version.as_str(), res.release_tag.as_str())
    } else {
        let u = m.url.ok_or_else(|| format!("{} has no direct download: get it from its page.", m.name))?;
        (u, (!m.sha256.is_empty()).then_some(m.sha256), m.version, m.version)
    };
    let tmp = std::env::temp_dir().join("MiamiViceMods").join(m.id);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let zip = tmp.join("package.zip");
    let mut job = crate::download::Job::start(format!("{} {target_ver}", m.name));
    let result = (|| {
        job.fetch(url, &zip, 0)?;
        let sha_note = if let Some(expected_sha) = sha_opt {
            job.verify(&zip, expected_sha)?;
            format!("SHA-256 {}...", &expected_sha[..12.min(expected_sha.len())])
        } else {
            let got = crate::modmanifest::sha256_file(&zip).map_err(|e| format!("Reading archive: {e}"))?;
            format!("SHA-256 {}...", &got[..12.min(got.len())])
        };
        job.stage(crate::download::Stage::Verify, "Defender");
        let scan = crate::modmanifest::defender_scan(&zip)?;
        job.stage(crate::download::Stage::Extract, m.name);
        let root = Path::new(runtime_dir);
        for f in m.switch {
            let _ = std::fs::remove_file(disabled(&root.join(f)));
        }
        let status = quiet(Command::new("powershell").args([
            "-NoProfile",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &unpack_script_for(&zip, root, m, target_ver),
        ]))
        .status()
        .map_err(|e| format!("Unpacking {}: {e}", m.name))?;
        match status.code() {
            Some(0) => {}
            Some(3) => return Err(format!("{}'s package has a file outside its folder; nothing was installed.", m.name)),
            Some(5) => return Err(format!("{}'s package does not hold the files expected; nothing was installed.", m.name)),
            _ => return Err(format!("Unpacking {} failed (close the game first).", m.name)),
        }
        if state(runtime_dir, m) != State::On {
            return Err(format!("Some of {}'s files are missing after unpacking.", m.name));
        }
        if m.id == "kerosene" {
            let _ = apply_kerosene_keys(runtime_dir);
        }
        if matches!(m.id, "kerosene" | "vise" | "vi_emotes") {
            let _ = apply_vise_menu_settings(runtime_dir);
        }
        let mut files = BTreeMap::new();
        for rel in m.switch {
            let p = root.join(rel);
            if p.is_file()
                && let Ok(h) = crate::modmanifest::sha256_file(&p)
            {
                files.insert((*rel).to_owned(), h);
            }
        }
        save_manifest_record(
            runtime_dir,
            m.id,
            InstalledModRecord {
                version: target_ver.to_owned(),
                release_tag: target_tag.to_owned(),
                installed_at_secs: now_secs(),
                files,
            },
        );
        invalidate_inspection_cache();
        crate::download::request_repaint();
        Ok(format!("{} {target_ver} installed. {sha_note} {scan}.", m.name))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    job.finish(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mivc-catalog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(root: &Path, f: &str) {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn every_download_is_pinned_and_stays_in_its_folder() {
        for m in CATALOG {
            let paths = m.takes.iter().flat_map(|(p, d)| [*p, *d]).chain(m.owns.iter().copied()).chain(m.switch.iter().copied());
            for p in paths {
                assert!(!p.contains("..") && !p.contains(':') && !p.starts_with('/'), "{} {p}", m.id);
            }
            match m.url {
                Some(u) => {
                    assert!(u.starts_with("https://github.com/") && u.contains("/releases/download/"), "{u}");
                    assert!(u.contains(m.version), "{u}");
                    assert!(m.sha256.len() == 64 && m.sha256.chars().all(|c| c.is_ascii_hexdigit()), "{}", m.id);
                    assert!(!m.takes.is_empty() && !m.switch.is_empty() && !m.owns.is_empty(), "{}", m.id);
                    assert!(m.switch.iter().all(|s| m.owns.iter().any(|o| s.starts_with(o))), "{}", m.id);
                }
                None => panic!("manual-only mod not allowed in catalog: {}", m.id),
            }
            if let Some(r) = m.requires {
                assert!(find(r).is_some_and(|h| h.requires.is_none()), "{}", m.id);
            }
        }
        assert!(!CATALOG.iter().any(|m| m.takes.iter().any(|(_, d)| d.contains("bin/"))));
    }

    #[test]
    fn on_off_uninstall_and_the_hook_a_mod_needs() {
        let root = tmp("state");
        let rt = root.display().to_string();
        let vise = find("vise").unwrap();
        let modmee = find("modmee").unwrap();
        assert_eq!(state(&rt, vise), State::Missing);
        assert_eq!(blocked_by(&rt, modmee).map(|m| m.id), Some("vise"));
        put(&root, "xinput1_4.dll");
        put(&root, "vise_core.dll");
        put(&root, "plugins/modmee.asi");
        put(&root, "plugins/modmee_core/modmee_core.dll");
        assert_eq!(state(&rt, vise), State::On);
        assert!(blocked_by(&rt, modmee).is_none());
        set_enabled(&rt, vise, false).unwrap();
        assert_eq!(state(&rt, vise), State::Off);
        assert!(root.join("xinput1_4.dll.disabled").is_file() && !root.join("xinput1_4.dll").exists());
        assert!(blocked_by(&rt, modmee).is_some());
        set_enabled(&rt, vise, true).unwrap();
        assert!(is_on(&rt, "vise"));
        uninstall(&rt, modmee).unwrap();
        assert_eq!(state(&rt, modmee), State::Missing);
        assert!(!root.join("plugins/modmee_core").exists() && root.join("vise_core.dll").is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kerosene_needs_both_files_and_hides_from_the_library() {
        let root = tmp("ker");
        let rt = root.display().to_string();
        let k = find("kerosene").unwrap();
        put(&root, "mods/Kerosene.asi");
        assert_eq!(state(&rt, k), State::Missing);
        put(&root, "mods/ViceHook.dll");
        assert_eq!(state(&rt, k), State::On);
        assert!(owned_mod_file("kerosene.ASI") && owned_mod_file("ViceHook.dll") && !owned_mod_file("trainer.asi"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kerosene_gets_the_menu_on_f2_and_keys_clear_of_the_runtime() {
        let text = "# Kerosene settings\r\nlanguage=en-US\r\nmenu_key = F4\r\n# menu_key=F9\r\nghost_key=auto\r\n";
        let out = KEROSENE_KEYS.iter().fold(text.to_owned(), |t, (k, v)| ini_key(&t, k, v));
        assert!(out.contains("menu_key=F2\r\n") && !out.contains("menu_key = F4"), "{out}");
        assert!(out.contains("# menu_key=F9\r\n") && out.contains("language=en-US\r\n"), "{out}");
        assert!(out.contains("ghost_key=Home\r\n") && out.contains("noclip_key=F11\r\n"), "{out}");
        assert_eq!(out.matches("menu_key=").count(), 2, "{out}");
        let used = ["F1", "F3", "F4", "F7", "F8", "F9", "F10"];
        assert!(KEROSENE_KEYS.iter().all(|(_, v)| !used.contains(v)));
        let mut keys: Vec<_> = KEROSENE_KEYS.iter().map(|(_, v)| *v).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), KEROSENE_KEYS.len());

        let root = tmp("kkeys");
        let rt = root.display().to_string();
        assert!(!apply_kerosene_keys(&rt).unwrap());
        put(&root, "mods/Kerosene.asi");
        put(&root, "mods/ViceHook.dll");
        put(&root, "mods/Kerosene/peds.txt");
        assert!(apply_kerosene_keys(&rt).unwrap());
        let ini = std::fs::read_to_string(root.join("mods/Kerosene/settings.ini")).unwrap();
        assert!(ini.starts_with("menu_key=F2\r\n"), "{ini}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn vise_menu_uses_f10_and_disables_gamepad_only_when_kerosene_is_on() {
        let root = tmp("vise_pad");
        let rt = root.display().to_string();
        put(&root, "xinput1_4.dll");
        put(&root, "plugins/vise-menu.asi");
        apply_vise_menu_settings(&rt).unwrap();
        let cfg_path = root.join("plugins/vise-menu-settings.json");
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(v["ui"]["toggle_vk"], 121);
        assert_eq!(v["ui"]["gamepad_enabled"], true);

        put(&root, "mods/Kerosene.asi");
        put(&root, "mods/ViceHook.dll");
        apply_vise_menu_settings(&rt).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(v2["ui"]["toggle_vk"], 121);
        assert_eq!(v2["ui"]["gamepad_enabled"], false);

        set_enabled(&rt, find("kerosene").unwrap(), false).unwrap();
        let v3: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&cfg_path).unwrap()).unwrap();
        assert_eq!(v3["ui"]["toggle_vk"], 121);
        assert_eq!(v3["ui"]["gamepad_enabled"], true);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_unpack_script_names_the_files_taken() {
        let s = unpack_script(Path::new(r"C:\t\p.zip"), Path::new(r"F:\Miami'Vice"), find("vise").unwrap());
        assert!(s.contains("'VISE-Runner-Bundle-0.9.5-windows-x64/plugins/vise-|plugins/vise-'"), "{s}");
        assert!(s.contains("F:\\Miami''Vice") && s.contains("@('vise.ini')"), "{s}");
        assert!(!s.contains("@ZIP@") && !s.contains("@TAKES@"));
        let s2 = unpack_script_for(Path::new(r"C:\t\p.zip"), Path::new(r"F:\MV"), find("vise").unwrap(), "0.9.6");
        assert!(s2.contains("VISE-Runner-Bundle-0.9.6-windows-x64/plugins/vise-"), "{s2}");
    }

    #[test]
    fn resolves_mod_releases_and_tracks_on_disk_version_and_manifest() {
        let vise_json: serde_json::Value = serde_json::from_str(
            r#"[
              {"tag_name":"v0.9.6","draft":false,"prerelease":false,"html_url":"https://github.com/letilav0/VISE/releases/tag/v0.9.6",
               "assets":[{"name":"VISE-Runner-Bundle-0.9.6-windows-x64.zip","digest":"sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","browser_download_url":"https://example.invalid/vise.zip"}]},
              {"tag_name":"v0.9.5","draft":false,"prerelease":false,"assets":[{"name":"VISE-Runner-Bundle-0.9.5-windows-x64.zip","browser_download_url":"https://example.invalid/old.zip"}]}
            ]"#,
        ).unwrap();
        let res = resolve_mod_release(find("vise").unwrap(), &vise_json).unwrap();
        assert_eq!(res.version, "0.9.6");
        assert_eq!(res.url, "https://example.invalid/vise.zip");

        let root = tmp("track");
        let rt = root.display().to_string();
        put(&root, "xinput1_4.dll");
        put(&root, "vise_core.dll");
        std::fs::write(root.join("vise-bundle.json"), r#"{"version":"0.9.4"}"#).unwrap();
        let insp = inspect_one(&rt, find("vise").unwrap());
        assert_eq!(insp.installed_version.as_deref(), Some("0.9.4"));
        assert_eq!(insp.integrity, ModIntegrity::Partial);
        let mut map = BTreeMap::new();
        map.insert("vise", insp);
        let local = local_mod_notices(&map);
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].latest_ver, "0.9.5");
        let mut files = BTreeMap::new();
        files.insert("xinput1_4.dll".into(), crate::modmanifest::sha256_file(&root.join("xinput1_4.dll")).unwrap());
        save_manifest_record(&rt, "vise", InstalledModRecord { version: "0.9.5".into(), release_tag: "v0.9.5".into(), installed_at_secs: 1, files });
        let insp2 = inspect_one(&rt, find("vise").unwrap());
        assert_eq!(insp2.installed_version.as_deref(), Some("0.9.5"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
