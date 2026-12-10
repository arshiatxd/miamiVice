//! The Mod Manager's library of game mods in `<runtime>\mods` (the `.dll` and
//! `.asi` files the runtime's mod loader reads), with what the launcher knows
//! of each in `mods\library.json`: category, version, source, the GitHub
//! repository its releases come from, its SHA-256 and the Defender result.
//!
//! A mod is installed from a file the user picks: hashed, scanned with
//! Windows Defender (a threat stops the install) and copied in. Uninstall
//! deletes the file and keeps the entry, so the mod can be installed again.
//! Update checks ask only api.github.com.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::modmanifest::{defender_scan, sha256_file};

pub const CATEGORIES: [&str; 11] = [
    "All", "Vehicles", "Tools", "Player", "Scripts", "Paint jobs", "Maps", "Weapons", "Graphics", "Miscellaneous",
    "Subtitles",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryEntry {
    pub file: String,
    pub category: String,
    pub version: String,
    pub source_url: String,
    /// `owner/repo` (or its github.com address) whose releases carry the mod.
    pub update_repo: String,
    pub sha256: String,
    pub scan: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub mods: Vec<LibraryEntry>,
}

fn mods_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("mods")
}

pub fn load(runtime_dir: &str) -> Library {
    std::fs::read_to_string(mods_dir(runtime_dir).join("library.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(runtime_dir: &str, lib: &Library) -> Result<(), String> {
    let dir = mods_dir(runtime_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Creating {}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(lib).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("library.json"), text).map_err(|e| format!("Saving the mod library: {e}"))
}

/// A plain `.dll` or `.asi` file name, with no folder in it.
pub fn is_mod_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    !name.is_empty()
        && !name.contains(['/', '\\', ':'])
        && !name.starts_with('.')
        && (lower.ends_with(".dll") || lower.ends_with(".asi"))
}

pub fn category_of(lib: &Library, file: &str) -> String {
    lib.mods
        .iter()
        .find(|e| e.file.eq_ignore_ascii_case(file))
        .map(|e| e.category.clone())
        .filter(|c| CATEGORIES[1..].contains(&c.as_str()))
        .unwrap_or_else(|| "Miscellaneous".into())
}

pub fn install(runtime_dir: &str, src: &Path, category: &str) -> Result<String, String> {
    install_with(runtime_dir, src, category, &defender_scan)
}

fn install_with(
    runtime_dir: &str,
    src: &Path,
    category: &str,
    scan: &dyn Fn(&Path) -> Result<String, String>,
) -> Result<String, String> {
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !is_mod_file(&name) {
        return Err(format!("{name} is not a .dll or .asi mod file."));
    }
    let sha = sha256_file(src).map_err(|e| format!("Reading {}: {e}", src.display()))?;
    let scanned = scan(src)?;
    let dir = mods_dir(runtime_dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Creating {}: {e}", dir.display()))?;
    let _ = std::fs::remove_file(dir.join(format!("{name}.disabled")));
    std::fs::copy(src, dir.join(&name)).map_err(|e| format!("Copying {name} (close the game first): {e}"))?;
    let category = if CATEGORIES[1..].contains(&category) { category } else { "Miscellaneous" };
    let mut lib = load(runtime_dir);
    let pos = lib.mods.iter().position(|e| e.file.eq_ignore_ascii_case(&name));
    let entry = match pos {
        Some(i) => &mut lib.mods[i],
        None => {
            lib.mods.push(LibraryEntry { file: name.clone(), category: category.into(), ..Default::default() });
            lib.mods.last_mut().expect("just pushed")
        }
    };
    entry.sha256 = sha.clone();
    entry.scan = scanned.clone();
    entry.installed = true;
    let cat = entry.category.clone();
    save(runtime_dir, &lib)?;
    Ok(format!("{name} installed in {cat}. SHA-256 {}... {scanned}.", &sha[..12]))
}

pub fn uninstall(runtime_dir: &str, file: &str) -> Result<String, String> {
    if !is_mod_file(file) {
        return Err(format!("{file} is not a mod file name."));
    }
    let dir = mods_dir(runtime_dir);
    for p in [dir.join(file), dir.join(format!("{file}.disabled"))] {
        if p.exists() {
            std::fs::remove_file(&p).map_err(|e| format!("Removing {} (close the game first): {e}", p.display()))?;
        }
    }
    let mut lib = load(runtime_dir);
    if let Some(e) = lib.mods.iter_mut().find(|e| e.file.eq_ignore_ascii_case(file)) {
        e.installed = false;
    }
    save(runtime_dir, &lib)?;
    Ok(format!("{file} uninstalled."))
}

/// `owner/repo` from `owner/repo` or a github.com address; nothing else.
pub fn parse_repo(raw: &str) -> Option<String> {
    let t = raw.trim().trim_end_matches('/');
    let path = match t.strip_prefix("https://github.com/") {
        Some(p) => p,
        None if !t.contains("://") => t,
        None => return None,
    };
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    let ok = |s: &str| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(owner) && ok(repo) && owner != ".." && repo != "..").then(|| format!("{owner}/{repo}"))
}

/// Asks GitHub for the repository's latest release and compares its tag with the mod's version.
pub fn check_update(entry: &LibraryEntry) -> Result<String, String> {
    let repo = parse_repo(&entry.update_repo)
        .ok_or_else(|| format!("{}: no GitHub repository is set to check.", entry.file))?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let mut cmd = Command::new("curl.exe");
    cmd.args(["-s", "-L", "--proto", "=https", "--max-time", "20", "-H", "User-Agent: MiamiVice-Launcher", "-H", "Accept: application/vnd.github+json", &url]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("Checking {repo}: {e}"))?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| format!("Checking {repo}: no answer from GitHub."))?;
    if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
        return Err(if msg.to_ascii_lowercase().contains("rate limit") {
            "GitHub's limit for update checks was reached. Try again in an hour.".into()
        } else {
            format!("{repo}: {msg}")
        });
    }
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or_default();
    let page = v.get("html_url").and_then(|t| t.as_str()).unwrap_or_default();
    if tag.is_empty() {
        return Err(format!("{repo} has no release."));
    }
    if entry.version.trim().is_empty() || crate::updater::is_newer_version(tag, &entry.version) {
        if page.starts_with("https://github.com/") {
            crate::updater::open_url(page);
        }
        Ok(format!("{}: {tag} is available (installed: {}). Its release page was opened.", entry.file, if entry.version.is_empty() { "unknown" } else { &entry.version }))
    } else {
        Ok(format!("{} is up to date ({}).", entry.file, entry.version))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mod_file_names_and_repos_are_validated() {
        assert!(is_mod_file("ScriptHookVI.dll"));
        assert!(is_mod_file("trainer.ASI"));
        assert!(!is_mod_file("..\\evil.dll"));
        assert!(!is_mod_file("notes.txt"));
        assert_eq!(parse_repo("owner/repo").as_deref(), Some("owner/repo"));
        assert_eq!(parse_repo("https://github.com/owner/repo.git/").as_deref(), Some("owner/repo"));
        assert_eq!(parse_repo("https://evil.example/owner/repo"), None);
        assert_eq!(parse_repo("http://github.com/owner/repo"), None);
        assert_eq!(parse_repo("owner/../x"), None);
        assert_eq!(parse_repo("own er/repo"), None);
    }

    #[test]
    fn install_and_uninstall_keep_the_library_entry() {
        let root = std::env::temp_dir().join(format!("mivc-modlib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let src = root.join("Speedo.asi");
        std::fs::write(&src, b"mod bytes").unwrap();
        let rt = root.join("rt").to_string_lossy().into_owned();
        let ok = |_: &Path| Ok::<_, String>("Windows Defender: no threats".to_owned());
        let msg = install_with(&rt, &src, "Vehicles", &ok).unwrap();
        assert!(msg.contains("Vehicles"), "{msg}");
        assert!(Path::new(&rt).join("mods/Speedo.asi").is_file());
        let lib = load(&rt);
        assert_eq!(lib.mods.len(), 1);
        assert!(lib.mods[0].installed && lib.mods[0].sha256.len() == 64);
        assert_eq!(category_of(&lib, "speedo.asi"), "Vehicles");
        uninstall(&rt, "Speedo.asi").unwrap();
        assert!(!Path::new(&rt).join("mods/Speedo.asi").exists());
        assert!(!load(&rt).mods[0].installed);
        let threat = |_: &Path| Err::<String, _>("Windows Defender found a threat".to_owned());
        assert!(install_with(&rt, &src, "Tools", &threat).is_err());
        assert!(!Path::new(&rt).join("mods/Speedo.asi").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
