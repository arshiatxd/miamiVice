//! The Mod Manager's library of game mods in `<runtime>\mods` (the `.dll` and
//! `.asi` files the runtime's mod loader reads), with what the launcher knows

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::modmanifest::{defender_scan, sha256_file};

pub const CATEGORIES: [&str; 10] = [
    "All", "Vehicles", "Tools", "Player", "Scripts", "Paint jobs", "Maps", "Weapons", "Graphics", "Miscellaneous",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryEntry {
    pub file: String,
    pub target: String,
    pub category: String,
    pub version: String,
    pub source_url: String,
    /// `owner/repo` (or its github.com address) whose releases carry the mod.
    pub update_repo: String,
    pub sha256: String,
    pub scan: String,
    pub installed: bool,
    #[serde(default)]
    pub extra_files: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ZipModPreview {
    pub zip_path: PathBuf,
    pub primary_file: String,
    pub detected_target: String,
    pub rel_files: Vec<String>,
    pub blocked_scripts: Vec<String>,
    pub warnings: Vec<String>,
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

#[derive(Debug, Clone, Default)]
pub struct ModLibStatus {
    pub hash_verified: Option<bool>,
    pub present_extras: usize,
    pub total_extras: usize,
}

/// Checks a library mod's hash and tracked companion files without blocking UI on unchanged files.
pub fn inspect_entry(runtime_dir: &str, entry_path: &Path, info: Option<&LibraryEntry>) -> ModLibStatus {
    let Some(info) = info else {
        return ModLibStatus::default();
    };
    let hash_verified = if info.sha256.len() == 64 && entry_path.is_file() {
        crate::file_track::cached_sha256(entry_path)
            .ok()
            .map(|got| got.eq_ignore_ascii_case(&info.sha256))
    } else {
        None
    };
    let rt = Path::new(runtime_dir);
    let total_extras = info.extra_files.len();
    let present_extras = info
        .extra_files
        .iter()
        .filter(|rel| {
            let clean = rel.replace('/', "\\");
            !clean.contains("..") && rt.join(clean).is_file()
        })
        .count();
    ModLibStatus { hash_verified, present_extras, total_extras }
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
    if entry.version.is_empty()
        && let Some(pe) = crate::file_track::cached_pe_version(&dir.join(&name))
    {
        entry.version = pe.preferred().to_owned();
    }
    entry.scan = scanned.clone();
    entry.installed = true;
    let cat = entry.category.clone();
    save(runtime_dir, &lib)?;
    Ok(format!("{name} installed in {cat}. SHA-256 {}... {scanned}.", &sha[..12]))
}

fn target_dir(runtime_dir: &str, target: &str) -> PathBuf {
    let rt = Path::new(runtime_dir);
    match target {
        "plugins" => rt.join("plugins"),
        "scripthook/shvi/plugins" => rt.join("scripthook").join("shvi").join("plugins"),
        "root" => rt.to_path_buf(),
        _ => mods_dir(runtime_dir),
    }
}

fn remove_empty_parents(path: &Path, stop: &Path) {
    let mut cur = path.parent();
    while let Some(dir) = cur {
        if dir == stop || !dir.starts_with(stop) {
            break;
        }
        if std::fs::read_dir(dir).is_ok_and(|mut it| it.next().is_none()) {
            let _ = std::fs::remove_dir(dir);
            cur = dir.parent();
        } else {
            break;
        }
    }
}

pub fn uninstall(runtime_dir: &str, file: &str) -> Result<String, String> {
    if !is_mod_file(file) {
        return Err(format!("{file} is not a mod file name."));
    }
    let rt = Path::new(runtime_dir);
    let mut lib = load(runtime_dir);
    let entry_target = lib
        .mods
        .iter()
        .find(|e| e.file.eq_ignore_ascii_case(file))
        .map(|e| e.target.clone())
        .unwrap_or_default();

    let search_dirs: Vec<PathBuf> = if entry_target.is_empty() || entry_target == "root" {
        vec![
            mods_dir(runtime_dir),
            rt.join("plugins"),
            rt.join("scripthook").join("shvi").join("plugins"),
        ]
    } else {
        vec![target_dir(runtime_dir, &entry_target)]
    };
    for dir in search_dirs {
        for p in [dir.join(file), dir.join(format!("{file}.disabled"))] {
            if p.exists() {
                std::fs::remove_file(&p)
                    .map_err(|e| format!("Removing {} (close the game first): {e}", p.display()))?;
            }
        }
    }
    if let Some(e) = lib.mods.iter_mut().find(|e| e.file.eq_ignore_ascii_case(file)) {
        for rel in e.extra_files.drain(..) {
            let clean = rel.replace('/', "\\");
            if !clean.contains("..") && !Path::new(&clean).is_absolute() {
                let p = rt.join(clean);
                if p.is_file() {
                    let _ = std::fs::remove_file(&p);
                    remove_empty_parents(&p, rt);
                }
            }
        }
        e.installed = false;
    }
    save(runtime_dir, &lib)?;
    Ok(format!("{file} uninstalled."))
}

fn is_unsafe_zip_entry(entry: &str) -> bool {
    let norm = entry.replace('\\', "/");
    if norm.starts_with('/') || norm.contains(':') || norm.split('/').any(|p| p == "..") {
        return true;
    }
    let lower = norm.to_ascii_lowercase();
    lower.ends_with(".bat")
        || lower.ends_with(".ps1")
        || lower.ends_with(".vbs")
        || lower.ends_with(".cmd")
        || lower.ends_with(".exe")
}

/// Normalizes a list of zip archive file paths, unwrapping a single common top-level wrapper folder.
pub fn normalize_zip_entries(raw: &[String]) -> Result<(Vec<(String, String)>, String, String, Vec<String>), String> {
    let mut non_empty: Vec<String> = raw
        .iter()
        .map(|s| s.replace('\\', "/").trim_start_matches('/').to_owned())
        .filter(|s| !s.is_empty() && !s.ends_with('/'))
        .collect();
    non_empty.sort();
    non_empty.dedup();
    if non_empty.is_empty() {
        return Err("Archive contains no files.".to_owned());
    }
    let mut blocked = Vec::new();
    for e in &non_empty {
        if is_unsafe_zip_entry(e) {
            blocked.push(e.clone());
        }
    }
    if !blocked.is_empty() {
        return Err(format!("Blocked potentially unsafe entries: {}", blocked.join(", ")));
    }

    // Unwrap a single shared top-level folder unless it IS a known target folder name.
    let first_seg = non_empty[0].split('/').next().unwrap_or("");
    let all_same_top = !first_seg.is_empty()
        && non_empty.iter().all(|s| s.contains('/') && s.split('/').next() == Some(first_seg));
    let keep_top = matches!(
        first_seg.to_ascii_lowercase().as_str(),
        "mods" | "plugins" | "scripthook" | "scripts" | "shvi"
    );
    let pairs: Vec<(String, String)> = non_empty
        .iter()
        .map(|orig| {
            let stripped = if all_same_top && !keep_top {
                orig.split_once('/').map_or(orig.as_str(), |(_, rest)| rest).to_owned()
            } else {
                orig.clone()
            };
            (orig.clone(), stripped)
        })
        .collect();

    let has_asi = pairs.iter().any(|(_, rel)| rel.to_ascii_lowercase().ends_with(".asi"));
    let has_dll = pairs.iter().any(|(_, rel)| rel.to_ascii_lowercase().ends_with(".dll"));
    if !has_asi && !has_dll {
        return Err("No .dll or .asi mod binary found inside this .zip archive.".to_owned());
    }
    let primary = pairs
        .iter()
        .find(|(_, rel)| rel.to_ascii_lowercase().ends_with(".asi"))
        .or_else(|| pairs.iter().find(|(_, rel)| rel.to_ascii_lowercase().ends_with(".dll")))
        .and_then(|(_, rel)| Path::new(rel).file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_default();
    let lower_all: Vec<String> = pairs.iter().map(|(_, r)| r.to_ascii_lowercase()).collect();
    let has_runtime_roots = lower_all.iter().any(|r| r.starts_with("plugins/"))
        && lower_all.iter().any(|r| r.starts_with("scripts/"));
    let has_mods_root = lower_all.iter().any(|r| r.starts_with("mods/"));
    let has_shvi = lower_all.iter().any(|r| r.contains("scripthook") || r.contains("shvi"));
    let target = if has_runtime_roots || (has_mods_root && lower_all.iter().any(|r| r.starts_with("scripts/") || r.starts_with("plugins/"))) {
        "root"
    } else if has_shvi {
        "scripthook/shvi/plugins"
    } else if has_asi && !has_mods_root {
        "plugins"
    } else {
        "mods"
    };

    Ok((pairs, primary, target.to_owned(), blocked))
}

fn destination_for(rt: &Path, target: &str, rel_stripped: &str, primary: &str) -> PathBuf {
    if target == "root" {
        return rt.join(rel_stripped.replace('/', "\\"));
    }
    let dest_base = match target {
        "plugins" => rt.join("plugins"),
        "scripthook/shvi/plugins" => rt.join("scripthook").join("shvi").join("plugins"),
        _ => rt.join("mods"),
    };
    let file_name = Path::new(rel_stripped).file_name().and_then(|n| n.to_str()).unwrap_or("");
    if rel_stripped.eq_ignore_ascii_case(primary) || (is_mod_file(file_name) && !rel_stripped.contains('/')) {
        dest_base.join(file_name)
    } else if target == "plugins" && rel_stripped.to_ascii_lowercase().starts_with("scripts/") {
        rt.join(rel_stripped.replace('/', "\\"))
    } else {
        let trimmed = rel_stripped
            .strip_prefix("mods/")
            .or_else(|| rel_stripped.strip_prefix("plugins/"))
            .unwrap_or(rel_stripped);
        dest_base.join(trimmed.replace('/', "\\"))
    }
}

fn list_zip_entries_blocking(zip_path: &Path) -> Result<Vec<String>, String> {
    let q = zip_path.display().to_string().replace('\'', "''");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $z = [IO.Compression.ZipFile]::OpenRead('{q}'); \
         try {{ foreach ($e in $z.Entries) {{ if ($e.Name -ne '') {{ $e.FullName }} }} }} finally {{ $z.Dispose() }}"
    );
    let mut cmd = Command::new("powershell");
    cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().map_err(|e| format!("Inspecting zip: {e}"))?;
    if !out.status.success() {
        return Err("Failed to open .zip archive.".to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect())
}

/// Scans a `.zip` archive without extracting it, returning normalized contents and target folder.
pub fn inspect_zip(zip_path: &Path) -> Result<ZipModPreview, String> {
    let raw = list_zip_entries_blocking(zip_path)?;
    let (pairs, primary, target, blocked) = normalize_zip_entries(&raw)?;
    let rel_files: Vec<String> = pairs.into_iter().map(|(_, r)| r).collect();
    let mut warnings = Vec::new();
    let has_luau = rel_files.iter().any(|f| f.to_ascii_lowercase().ends_with(".luau"));
    if target == "root" && has_luau {
        warnings.push("Multi-folder VISE mod detected (plugins/ + scripts/): files will extract directly into the runtime root. Install VISE above if not installed.".to_owned());
    }
    if rel_files.len() > 24 {
        warnings.push(format!("{} files in archive; companion files are tracked in library.json for clean uninstall.", rel_files.len()));
    }
    Ok(ZipModPreview {
        zip_path: zip_path.to_path_buf(),
        primary_file: primary,
        detected_target: target,
        rel_files,
        blocked_scripts: blocked,
        warnings,
    })
}

/// Extracts, scans with Windows Defender, installs `.zip` mod + companions, and records `extra_files` for clean uninstall.
pub fn install_zip(
    runtime_dir: &str,
    zip_path: &Path,
    category: &str,
    target_override: Option<&str>,
) -> Result<String, String> {
    let mod_name = zip_path.file_name().and_then(|n| n.to_str()).unwrap_or("mod.zip").to_owned();
    let mut job = crate::download::Job::start(mod_name.clone());
    let result = (|| {
        job.stage(crate::download::Stage::Extract, "Inspecting archive");
        let raw = list_zip_entries_blocking(zip_path)?;
        let (pairs, primary, auto_target, _) = normalize_zip_entries(&raw)?;
        let target = target_override.unwrap_or(&auto_target);
        let tmp = std::env::temp_dir().join(format!("MiamiViceZipMod_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| format!("Staging zip: {e}"))?;

        let inner = (|| {
            job.stage(crate::download::Stage::Extract, format!("Extracting {} files", pairs.len()));
            let cmd_str = crate::unzip::powershell_command(zip_path, &tmp);
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &cmd_str]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let status = cmd.status().map_err(|e| format!("Extracting zip: {e}"))?;
            if !status.success() {
                return Err("Failed to extract .zip archive.".to_owned());
            }

            job.stage(crate::download::Stage::Verify, "Windows Defender");
            let mut last_scan = "Windows Defender: skipped".to_owned();
            for (orig_rel, _) in &pairs {
                let staged = tmp.join(orig_rel.replace('/', "\\"));
                let low = orig_rel.to_ascii_lowercase();
                if (low.ends_with(".dll") || low.ends_with(".asi")) && staged.is_file() {
                    last_scan = defender_scan(&staged)?;
                }
            }

            job.stage(crate::download::Stage::Extract, format!("Installing {} files", pairs.len()));
            let rt = Path::new(runtime_dir);
            let mut recorded_extras = Vec::new();
            let mut primary_sha = String::new();
            let mut primary_folder = target.to_owned();
            for (orig_rel, rel_stripped) in &pairs {
                let src_file = tmp.join(orig_rel.replace('/', "\\"));
                if !src_file.is_file() {
                    continue;
                }
                let dest_file = destination_for(rt, target, rel_stripped, &primary);
                if let Some(p) = dest_file.parent() {
                    std::fs::create_dir_all(p).map_err(|e| format!("Creating {}: {e}", p.display()))?;
                }
                std::fs::copy(&src_file, &dest_file).map_err(|e| format!("Installing {}: {e}", dest_file.display()))?;
                let is_primary = dest_file
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&primary));
                if is_primary {
                    primary_sha = sha256_file(&dest_file).unwrap_or_default();
                    if let Ok(rel_dir) = dest_file.parent().unwrap_or(rt).strip_prefix(rt) {
                        let norm = rel_dir.to_string_lossy().replace('\\', "/");
                        if !norm.is_empty() {
                            primary_folder = norm;
                        }
                    }
                } else if let Ok(rel_rt) = dest_file.strip_prefix(rt) {
                    recorded_extras.push(rel_rt.to_string_lossy().replace('\\', "/"));
                }
            }

            if is_mod_file(&primary) {
                let category = if CATEGORIES[1..].contains(&category) { category } else { "Miscellaneous" };
                let mut lib = load(runtime_dir);
                let pos = lib.mods.iter().position(|e| e.file.eq_ignore_ascii_case(&primary));
                let entry = match pos {
                    Some(i) => &mut lib.mods[i],
                    None => {
                        lib.mods.push(LibraryEntry { file: primary.clone(), category: category.into(), ..Default::default() });
                        lib.mods.last_mut().expect("just pushed")
                    }
                };
                entry.target = primary_folder.clone();
                entry.sha256 = primary_sha;
                if entry.version.is_empty()
                    && let Some(pe) = crate::file_track::cached_pe_version(&target_dir(runtime_dir, &primary_folder).join(&primary))
                {
                    entry.version = pe.preferred().to_owned();
                }
                entry.scan = last_scan.clone();
                entry.installed = true;
                entry.extra_files = recorded_extras;
                save(runtime_dir, &lib)?;
            }

            Ok(format!(
                "{} installed from .zip into {primary_folder}\\ ({} file{}, {last_scan}).",
                primary,
                pairs.len(),
                if pairs.len() == 1 { "" } else { "s" }
            ))
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        inner
    })();
    job.finish(result)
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

/// Asks GitHub for the repository's newest release and compares its tag with the mod's version.
pub fn check_update(entry: &LibraryEntry) -> Result<String, String> {
    let repo = parse_repo(&entry.update_repo)
        .ok_or_else(|| format!("{}: no GitHub repository is set to check.", entry.file))?;
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=8");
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
    let Some(arr) = v.as_array() else {
        return Err(format!("{repo} has no release list."));
    };
    let best = arr
        .iter()
        .filter(|r| !r.get("draft").and_then(|b| b.as_bool()).unwrap_or(false))
        .filter_map(|r| {
            let tag = r.get("tag_name").and_then(|t| t.as_str())?;
            let page = r.get("html_url").and_then(|t| t.as_str()).unwrap_or_default();
            Some((tag, page))
        })
        .max_by(|(a, _), (b, _)| crate::file_track::compare_versions(a, b));
    let Some((tag, page)) = best else {
        return Err(format!("{repo} has no release."));
    };
    if entry.version.trim().is_empty() || crate::file_track::is_newer_tag(tag, &entry.version) {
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

    #[test]
    fn zip_normalization_handles_multi_root_vi_emotes_layout() {
        let entries = vec![
            "plugins/vi-emotes-pose.asi".to_owned(),
            "plugins/vi-emotes-pose.ini".to_owned(),
            "scripts/lib/vi_emotes_list.luau".to_owned(),
            "scripts/vi_emotes.luau".to_owned(),
            "scripts/vi_emotes/poses/6foot7foot.vian".to_owned(),
        ];
        let (pairs, primary, target, _) = normalize_zip_entries(&entries).unwrap();
        assert_eq!(primary, "vi-emotes-pose.asi");
        assert_eq!(target, "root");
        let rt = Path::new(r"F:\MiamiVice");
        assert_eq!(
            destination_for(rt, &target, &pairs[0].1, &primary),
            rt.join(r"plugins\vi-emotes-pose.asi")
        );
        assert_eq!(
            destination_for(rt, &target, &pairs[2].1, &primary),
            rt.join(r"scripts\lib\vi_emotes_list.luau")
        );
        assert_eq!(
            destination_for(rt, &target, &pairs[3].1, &primary),
            rt.join(r"scripts\vi_emotes.luau")
        );
        assert_eq!(
            destination_for(rt, &target, &pairs[4].1, &primary),
            rt.join(r"scripts\vi_emotes\poses\6foot7foot.vian")
        );
    }

    #[test]
    fn zip_normalization_unwraps_wrapper_and_blocks_scripts() {
        let wrapped = vec![
            "CoolMod-v1.0/CoolMod.asi".to_owned(),
            "CoolMod-v1.0/CoolMod.ini".to_owned(),
        ];
        let (pairs, primary, target, _) = normalize_zip_entries(&wrapped).unwrap();
        assert_eq!(primary, "CoolMod.asi");
        assert_eq!(target, "plugins");
        assert_eq!(pairs[0].1, "CoolMod.asi");
        assert_eq!(pairs[1].1, "CoolMod.ini");

        let evil = vec!["../evil.dll".to_owned(), "helper.bat".to_owned()];
        assert!(normalize_zip_entries(&evil).is_err());
    }
}
