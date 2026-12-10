//! Subtitle mods for the Mod Manager.
//!
//! Each mod the launcher offers is listed in [`SUBTITLE_MODS`] with its source,
//! version, license, the SHA-256 of the author's setup file and what the
//! malware check found. A mod is installed from that setup file only when the
//! file's hash matches. It is unpacked with innounp (the setup is never run)
//! into `<runtime>\mods\subtitles\<id>`; the runtime's mod loader reads only
//! the files directly in `mods`, so nothing there is loaded into the game.
//! One subtitle mod is active at a time: the launcher starts it beside the
//! game and stops it when the game ends. Uninstall deletes the folder and the
//! Windows startup entry the mod can set for itself, if it points there.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use sha2::{Digest, Sha256};

use crate::config::LauncherConfig;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[derive(Debug)]
pub struct SubtitleMod {
    pub id: &'static str,
    pub name: &'static str,
    pub language: &'static str,
    pub author: &'static str,
    pub source_url: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub setup_file: &'static str,
    /// None: not offered (no checked release).
    pub setup_sha256: Option<&'static str>,
    pub scan: &'static str,
    /// What the check found that a user should know.
    pub notes: &'static [&'static str],
    /// The folder in the unpacked setup that is installed.
    pub payload: &'static str,
    /// What starts it, relative to the install folder, and its arguments and working folder.
    pub launch: &'static str,
    pub args: &'static [&'static str],
    pub work_dir: &'static str,
    /// The value it can write under the Windows startup Run key.
    pub autostart_value: Option<&'static str>,
}

pub const SUBTITLE_MODS: &[SubtitleMod] = &[
    SubtitleMod {
        id: "fa_poormaz",
        name: "Persian Subtitles (Poormaz)",
        language: "Persian",
        author: "Poormaz; based on GTA6 Altyazi by CH4P4R, CouchSubs by Sinan Yorulmaz and GameTranslator by Sefflex",
        source_url: "https://poormaz.com/grand-theft-auto-vi-persian-subtitle/",
        version: "1.0.0",
        license: "AGPL-3.0 (LICENSE and NOTICE are kept in the install folder)",
        setup_file: "Poormaz_gta6-farsi-subs_1.0.0_Setup.exe",
        setup_sha256: Some("E88AF3A9ABD4ACFB9D35BF07CD8DF0928C057BE17A2A1A0F6951166E1C15CA75"),
        scan: "Windows Defender, 2026-12-10: no threats. Unsigned Inno Setup 6.5.2 setup; unpacked, never run.",
        notes: &[
            "Reads the game's subtitles off the screen (OCR) and shows a Persian overlay. Translation uses an OpenAI or Google API key you enter in its own window.",
            "Contacts GitHub, GitLab and couchsubs-packs.enmera.workers.dev for translation packs and updates.",
            "Serves a page on port 8787 on every network interface, so other devices on your network can open its phone remote while it runs.",
            "Can add itself to Windows startup from its own settings. Uninstall removes that entry.",
        ],
        payload: "{app}/_internal/profile/payloads",
        launch: "runtime/pythonw.exe",
        args: &["-m", "altyazi.runner"],
        work_dir: "app",
        autostart_value: Some("GTA6Altyazi"),
    },
    SubtitleMod {
        id: "tr_sirius",
        name: "Turkish Subtitles (Sirius Ceviri)",
        language: "Turkish",
        author: "Sirius Ceviri",
        source_url: "https://siriusceviri.com/threads/grand-theft-auto-vi-turkce-yama-ps5-pc.20/",
        version: "unknown",
        license: "unknown",
        setup_file: "",
        setup_sha256: None,
        scan: "Not scanned: the download needs a forum account, so no release file was available to check.",
        notes: &["Not offered until a release file has been checked."],
        payload: "",
        launch: "",
        args: &[],
        work_dir: "",
        autostart_value: None,
    },
];

pub fn find(id: &str) -> Option<&'static SubtitleMod> {
    SUBTITLE_MODS.iter().find(|m| m.id == id)
}

/// Whether the launcher can install it: a checked release is listed.
pub fn installable(m: &SubtitleMod) -> bool {
    m.setup_sha256.is_some() && !m.launch.is_empty()
}

pub fn subtitles_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("mods").join("subtitles")
}

pub fn install_dir(runtime_dir: &str, m: &SubtitleMod) -> PathBuf {
    subtitles_dir(runtime_dir).join(m.id)
}

pub fn is_installed(runtime_dir: &str, m: &SubtitleMod) -> bool {
    !m.launch.is_empty() && install_dir(runtime_dir, m).join(m.launch).is_file()
}

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02X}")).collect())
}

pub fn find_innounp() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local).join(r"Microsoft\WinGet\Links\innounp.exe"));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).map(|d| d.join("innounp.exe")));
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd;
}

/// Whether everything under `root` stays inside it: no link, no path out.
fn contained(root: &Path) -> bool {
    let Ok(base) = root.canonicalize() else { return false };
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { return false };
        for e in entries.flatten() {
            let Ok(meta) = std::fs::symlink_metadata(e.path()) else { return false };
            if meta.file_type().is_symlink() {
                return false;
            }
            let Ok(p) = e.path().canonicalize() else { return false };
            if !p.starts_with(&base) {
                return false;
            }
            if meta.is_dir() {
                stack.push(p);
            }
        }
    }
    true
}

/// Installs `m` from the author's setup file at `setup`, if its SHA-256 is the
/// checked release's: unpacked with innounp, never run.
pub fn install_from_setup(runtime_dir: &str, m: &SubtitleMod, setup: &Path) -> Result<String, String> {
    let Some(want) = m.setup_sha256.filter(|_| installable(m)) else {
        return Err(format!("{} is not offered: {}", m.name, m.scan));
    };
    let got = sha256_file(setup).map_err(|e| format!("Reading {}: {e}", setup.display()))?;
    if !got.eq_ignore_ascii_case(want) {
        return Err(format!(
            "{} is not the checked release (SHA-256 {got}, expected {want}). Nothing was installed.",
            setup.display()
        ));
    }
    let tool = find_innounp().ok_or_else(|| {
        "innounp is needed to unpack the setup without running it. Install it with: winget install JurgenRathlev.innounp".to_owned()
    })?;
    let tmp = subtitles_dir(runtime_dir).join(format!(".unpack-{}", m.id));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let result = (|| {
        let mut cmd = Command::new(&tool);
        cmd.current_dir(&tmp).args(["-x", "-y", "-q"]).arg(setup);
        quiet(&mut cmd);
        let out = cmd.output().map_err(|e| format!("Running innounp: {e}"))?;
        let payload = tmp.join(m.payload);
        if !payload.join(m.launch).is_file() {
            return Err(format!("innounp could not unpack the setup ({}).", out.status));
        }
        if !contained(&tmp) {
            return Err("The unpacked files point outside their folder. Nothing was installed.".to_owned());
        }
        let dest = install_dir(runtime_dir, m);
        if dest.exists() {
            std::fs::remove_dir_all(&dest)
                .map_err(|e| format!("Removing the old install (close the subtitle app first): {e}"))?;
        }
        std::fs::rename(&payload, &dest).map_err(|e| format!("Moving the files into place: {e}"))?;
        Ok(format!("{} {} installed in {}.", m.name, m.version, dest.display()))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn reg(args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("reg");
    cmd.args(args);
    quiet(&mut cmd);
    let out = cmd.output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Removes the mod's startup entry if it points into `dest`.
fn remove_autostart(m: &SubtitleMod, dest: &Path) -> bool {
    let Some(value) = m.autostart_value else { return false };
    let Some(text) = reg(&["query", RUN_KEY, "/v", value]) else { return false };
    let dir = dest.to_string_lossy().to_ascii_lowercase();
    if !text.to_ascii_lowercase().contains(&dir) {
        return false;
    }
    reg(&["delete", RUN_KEY, "/v", value, "/f"]).is_some()
}

pub fn uninstall(runtime_dir: &str, m: &SubtitleMod) -> Result<String, String> {
    let dest = install_dir(runtime_dir, m);
    let startup = remove_autostart(m, &dest);
    if dest.exists() {
        std::fs::remove_dir_all(&dest)
            .map_err(|e| format!("Removing {} (close the subtitle app first): {e}", dest.display()))?;
    }
    Ok(format!(
        "{} uninstalled{}.",
        m.name,
        if startup { "; its Windows startup entry was removed" } else { "" }
    ))
}

/// The selected subtitle mod, started beside the game, and a log line.
pub fn start_selected(cfg: &LauncherConfig) -> (Option<Child>, Option<String>) {
    let id = cfg.subtitle_mod.trim();
    if id.is_empty() {
        return (None, None);
    }
    let Some(m) = find(id) else {
        return (None, Some(format!("Subtitles: unknown mod {id:?}, not started.")));
    };
    if !is_installed(&cfg.runtime_dir, m) {
        return (None, Some(format!("Subtitles: {} is not installed, not started.", m.name)));
    }
    let dir = install_dir(&cfg.runtime_dir, m);
    match Command::new(dir.join(m.launch)).args(m.args).current_dir(dir.join(m.work_dir)).spawn() {
        Ok(child) => {
            let pid = child.id();
            (Some(child), Some(format!("Subtitles: {} started (pid {pid}).", m.name)))
        }
        Err(e) => (None, Some(format!("Subtitles: {} did not start: {e}", m.name))),
    }
}

/// Stops a subtitle mod and the processes it started.
pub fn stop(mut child: Child) {
    let pid = child.id().to_string();
    let mut cmd = Command::new("taskkill");
    cmd.args(["/T", "/F", "/PID", &pid]);
    quiet(&mut cmd);
    if cmd.status().map_or(true, |s| !s.success()) {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// Scans `path` with Windows Defender. A threat is an error; a scan that could
/// not run says so and is not one.
pub fn defender_scan(path: &Path) -> Result<String, String> {
    let exe = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join(r"Windows Defender\MpCmdRun.exe");
    if !exe.is_file() {
        return Ok("not scanned: Windows Defender's scanner was not found".into());
    }
    let win = path.to_string_lossy().replace('/', "\\");
    let mut cmd = Command::new(&exe);
    cmd.args(["-Scan", "-ScanType", "3", "-File"]).arg(&win).arg("-DisableRemediation");
    quiet(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Running Windows Defender: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    if text.contains("found no threats") {
        Ok("Windows Defender: no threats".into())
    } else if text.contains("threat") {
        Err(format!("Windows Defender found a threat in {}. Nothing was installed.", path.display()))
    } else {
        Ok(format!("not scanned: Windows Defender exited with {}", out.status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_entries_are_complete() {
        let mut ids = std::collections::HashSet::new();
        for m in SUBTITLE_MODS {
            assert!(ids.insert(m.id), "{}", m.id);
            assert!(!m.source_url.is_empty() && !m.license.is_empty() && !m.scan.is_empty(), "{}", m.id);
            match m.setup_sha256 {
                Some(h) => {
                    assert_eq!(h.len(), 64, "{}", m.id);
                    assert!(h.chars().all(|c| c.is_ascii_hexdigit()), "{}", m.id);
                    assert!(installable(m));
                    assert!(!m.launch.contains("..") && !m.payload.contains(".."));
                }
                None => assert!(!installable(m)),
            }
        }
    }

    #[test]
    fn sha256_and_containment() {
        let dir = std::env::temp_dir().join(format!("mivc-modsha-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/abc.txt"), b"abc").unwrap();
        assert_eq!(
            sha256_file(&dir.join("sub/abc.txt")).unwrap(),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
        assert!(contained(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn install_refuses_another_file_and_unchecked_mods() {
        let root = std::env::temp_dir().join(format!("mivc-modinst-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let fake = root.join("setup.exe");
        std::fs::write(&fake, b"not the release").unwrap();
        let rt = root.to_string_lossy().into_owned();
        let fa = find("fa_poormaz").unwrap();
        let err = install_from_setup(&rt, fa, &fake).unwrap_err();
        assert!(err.contains("not the checked release"), "{err}");
        assert!(!is_installed(&rt, fa));
        let tr = find("tr_sirius").unwrap();
        assert!(install_from_setup(&rt, tr, &fake).unwrap_err().contains("not offered"));
        let mut cfg = LauncherConfig::default();
        cfg.runtime_dir = rt.clone();
        cfg.subtitle_mod = "fa_poormaz".into();
        let (child, note) = start_selected(&cfg);
        assert!(child.is_none());
        assert!(note.unwrap().contains("not installed"));
        let _ = std::fs::remove_dir_all(root);
    }
}
