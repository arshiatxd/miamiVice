//! The Mod Manager's catalog: script hooks and mods the launcher installs
//! from their GitHub release, pinned to a version and its SHA-256, scanned

use std::path::{Path, PathBuf};
use std::process::Command;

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
    pub page: &'static str,
    pub about: &'static str,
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
        id: "scripthook",
        name: "ScriptHook VI",
        author: "modpapi / jamubc",
        license: "GPL-3.0",
        version: "0.8.1",
        page: "https://github.com/jamubc/ScriptHookVI/releases",
        about: "Script hook and native SDK for .asi script mods (required for mivc_coop.asi). The old v0.8.1 mirror is offline; download manually from the alternative page below, or use ViceHook for one-click script hook + .asi/Lua/Luau/JS support. Existing installs in scripthook\\shvi\\ keep working.",
        url: None,
        sha256: "",
        takes: &[],
        keep: &[],
        switch: &["scripthook/shvi/ScriptHookVI.dll"],
        owns: &["scripthook"],
        requires: None,
    },
    CatalogMod {
        id: "vicehook",
        name: "ViceHook",
        author: "0x000NULL",
        license: "MIT",
        version: "0.28.1",
        page: "https://github.com/0x000NULL/vicehook/releases",
        about: "Active open-source script hook, .asi plugin loader, ViceMenu, and Lua/Luau/JS runtime (installed to mods\\). Note: Kerosene already bundles ViceHook.dll.",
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
        page: "https://github.com/ACDevkit/Kerosene",
        about: "Story-mode mod menu and trainer on the ViceHook script hook (included). Open it with F2, or RB + d-pad left on a controller.",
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
        version: "0.4.0",
        page: "https://github.com/letilav0/VISE",
        about: "VI Script Extender: loader for C++ .asi and Luau script plugins, with the VISE Menu (F4) and a mouse and keyboard plugin. Loaded through an xinput1_4.dll beside the runtime.",
        url: Some("https://github.com/letilav0/VISE/releases/download/v0.4.0/VISE-Runner-Bundle-0.4.0-windows-x64.zip"),
        sha256: "63ff34f61f2b126630fc43480197d867b86408a5a78d6c2753c1d1d8a7e20e6e",
        takes: &[
            ("VISE-Runner-Bundle-0.4.0-windows-x64/xinput1_4.dll", "xinput1_4.dll"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/vise_core.dll", "vise_core.dll"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/vise.ini", "vise.ini"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/vise-bundle.json", "vise-bundle.json"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/plugins/vise-", "plugins/vise-"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/profiles/", "profiles/"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/scripts/lib/", "scripts/lib/"),
            ("VISE-Runner-Bundle-0.4.0-windows-x64/licenses/", "licenses/vise/"),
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
            "plugins/vise-vfs.asi",
            "profiles",
            "scripts/lib",
            "licenses/vise",
        ],
        requires: None,
    },
    CatalogMod {
        id: "modmee",
        name: "Modmee Character Editor",
        author: "Modmee",
        license: "GPL-3.0",
        version: "0.30.1",
        page: "https://github.com/Modmee/modmee-character-editor",
        about: "In-game character editor: body, hair, clothes and whole looks. Press F5, or hold RB and press d-pad right. A VISE plugin.",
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
        id: "no_top_gradient",
        name: "No Top Gradient",
        author: "SCRAT",
        license: "not stated",
        version: "",
        page: "https://gta6-mods.fr/en/no-top-gradient/",
        about: "Removes the dark gradient at the top of the screen. Its page has no direct download link: download it there, then add it with Install Mod.",
        url: None,
        sha256: "",
        takes: &[],
        keep: &[],
        switch: &[],
        owns: &[],
        requires: None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Missing,
    On,
    Off,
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

pub fn is_on(runtime_dir: &str, id: &str) -> bool {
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
    Ok(format!("{} uninstalled.", m.name))
}

fn quoted(s: &str) -> String {
    s.replace('\'', "''")
}

const UNPACK: &str = r#"Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::OpenRead('@ZIP@')
$n = 0
try {
  foreach ($e in $z.Entries) {
    if ($e.Length -eq 0) { continue }
    $f = $e.FullName
    if ($f -match '(^|/)\.\.(/|$)' -or $f -match '^[\\/]' -or $f -match ':') { exit 3 }
    foreach ($t in @(@TAKES@)) {
      $p, $d = $t -split '\|', 2
      if (-not $f.StartsWith($p)) { continue }
      $rest = $f.Substring($p.Length)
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

fn unpack_script(zip: &Path, root: &Path, m: &CatalogMod) -> String {
    let list = |items: Vec<String>| items.iter().map(|s| format!("'{}'", quoted(s))).collect::<Vec<_>>().join(",");
    UNPACK
        .replace("@ZIP@", &quoted(&zip.display().to_string()))
        .replace("@ROOT@", &quoted(&root.display().to_string()))
        .replace("@TAKES@", &list(m.takes.iter().map(|(p, d)| format!("{p}|{d}")).collect()))
        .replace("@KEEP@", &list(m.keep.iter().map(|k| (*k).to_owned()).collect()))
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

// --- ScriptHook VI Full Native Table Post-Install ---

const SHVI_FULL_NATIVES_URL: &str =
    "https://github.com/arshiatxd/miamiVice/releases/download/deps-scripthook-0.8.1/native_table_full.json";

/// Downloads the full 6,827-native table when the v0.8.1 runner zip only unpacked the minimal 43-native stub.
fn upgrade_scripthook_natives(runtime_dir: &str) {
    let dest = Path::new(runtime_dir).join("scripthook").join("shvi").join("natives").join("1794606036.json");
    if dest.metadata().is_ok_and(|m| m.len() >= 100_000) {
        return;
    }
    if let Some(dir) = dest.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = dest.with_extension("json.tmp");
    let ok = quiet(Command::new("curl.exe").args([
        "-sSL", "--proto", "=https", "--proto-redir", "=https", "--fail", "--max-time", "120", "-o",
    ]).arg(&tmp).arg(SHVI_FULL_NATIVES_URL))
        .status()
        .is_ok_and(|s| s.success());
    if ok && tmp.metadata().is_ok_and(|m| m.len() >= 100_000) {
        let _ = std::fs::rename(&tmp, &dest);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Downloads the pinned release, checks its SHA-256, scans it and unpacks it beside the runtime.
pub fn install(runtime_dir: &str, m: &CatalogMod) -> Result<String, String> {
    let url = m.url.ok_or_else(|| format!("{} has no direct download: get it from its page.", m.name))?;
    let tmp = std::env::temp_dir().join("MiamiViceMods").join(m.id);
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let zip = tmp.join("package.zip");
    let mut job = crate::download::Job::start(format!("{} {}", m.name, m.version));
    let result = (|| {
        job.fetch(url, &zip, 0)?;
        job.verify(&zip, m.sha256)?;
        job.stage(crate::download::Stage::Verify, "Defender");
        let scan = crate::modmanifest::defender_scan(&zip)?;
        job.stage(crate::download::Stage::Extract, m.name);
        let root = Path::new(runtime_dir);
        for f in m.switch {
            let _ = std::fs::remove_file(disabled(&root.join(f)));
        }
        let status = quiet(Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &unpack_script(&zip, root, m)]))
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
        } else if m.id == "scripthook" {
            upgrade_scripthook_natives(runtime_dir);
        }
        Ok(format!("{} {} installed. SHA-256 {}... {scan}.", m.name, m.version, &m.sha256[..12]))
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
                None => assert!(m.takes.is_empty() && m.page.starts_with("https://"), "{}", m.id),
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
    fn the_unpack_script_names_the_files_taken() {
        let s = unpack_script(Path::new(r"C:\t\p.zip"), Path::new(r"F:\Miami'Vice"), find("vise").unwrap());
        assert!(s.contains("'VISE-Runner-Bundle-0.4.0-windows-x64/plugins/vise-|plugins/vise-'"), "{s}");
        assert!(s.contains("F:\\Miami''Vice") && s.contains("@('vise.ini')"), "{s}");
        assert!(!s.contains("@ZIP@") && !s.contains("@TAKES@"));
    }
}
