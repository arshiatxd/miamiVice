//! Xbox cloud saves through LotteWS's Xbox-Save-Transfer (GPL-3.0,
//! <https://github.com/LotteWS/Xbox-Save-Transfer>), as Save Garage uses it.
//! The tool signs in through the Xbox app on this PC and reads or writes
//! only GTA VI's cloud storage; no password or token reaches the launcher.
//!
//! The launcher downloads the pinned release (SHA-256 checked, Defender
//! scan) into `tools\Xbox-Save-Transfer`, starts it with its data in
//! `tools\xst-data`, and moves saves between the tool's newest download and
//! the runtime's save folder. Both keep a slot as a container (`SARC0000`,
//! `Player`, ...) of named blobs ("Save Game Data", "Save Game Header") in
//! the Xbox format, so they are copied as they are.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const RELEASE: &str = "mark1";
pub const URL: &str =
    "https://github.com/LotteWS/Xbox-Save-Transfer/releases/download/mark1/Xbox-Save-Transfer_Mark_1-Windows-x64.zip";
pub const SHA256: &str = "0a36c56badf593a3e7bb4d34ab4cc9b834bc01a0a4b673a389b822f805a04b12";
pub const PAGE: &str = "https://github.com/LotteWS/Xbox-Save-Transfer";

pub fn tool_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("tools").join("Xbox-Save-Transfer")
}

pub fn exe(runtime_dir: &str) -> PathBuf {
    tool_dir(runtime_dir).join("Xbox-Save-Transfer.exe")
}

/// The tool's data folder (`XST_DATA_DIR`): its downloads and backups.
pub fn data_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("tools").join("xst-data")
}

pub fn installed(runtime_dir: &str) -> bool {
    exe(runtime_dir).is_file()
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

const UNPACK: &str = r#"Add-Type -AssemblyName System.IO.Compression.FileSystem
$z = [IO.Compression.ZipFile]::OpenRead('@ZIP@')
$n = 0
try {
  foreach ($e in $z.Entries) {
    $f = $e.FullName
    if ($f -match '(^|/)\.\.(/|$)' -or $f -match '^[\\/]' -or $f -match ':') { exit 3 }
    if (-not $f.StartsWith('Xbox-Save-Transfer/')) { exit 3 }
    if ($e.Length -eq 0 -and $f.EndsWith('/')) { continue }
    $out = Join-Path '@ROOT@' ($f -replace '/', '\')
    New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null
    [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $out, $true)
    $n++
  }
} finally { $z.Dispose() }
if ($n -eq 0) { exit 5 }
exit 0"#;

/// Downloads, checks and unpacks the pinned release.
pub fn install(runtime_dir: &str) -> Result<String, String> {
    let tmp = std::env::temp_dir().join("MiamiViceXst");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let zip = tmp.join("xst.zip");
    let result = (|| {
        let ok = quiet(Command::new("curl.exe").args(["-sSL", "--proto", "=https", "--proto-redir", "=https", "--fail", "--max-time", "900", "-o"]).arg(&zip).arg(URL))
            .status()
            .map_err(|e| format!("The download of Xbox Save Transfer did not start: {e}"))?
            .success();
        if !ok || !zip.is_file() {
            return Err("The download of Xbox Save Transfer failed: check the connection or GitHub.".to_owned());
        }
        let got = crate::modmanifest::sha256_file(&zip).map_err(|e| format!("Reading the download: {e}"))?;
        if !got.eq_ignore_ascii_case(SHA256) {
            return Err(format!("The download's SHA-256 ({got}) is not the release's ({SHA256}); nothing was installed."));
        }
        let scan = crate::modmanifest::defender_scan(&zip)?;
        let tools = Path::new(runtime_dir).join("tools");
        std::fs::create_dir_all(&tools).map_err(|e| format!("Creating {}: {e}", tools.display()))?;
        let q = |p: &Path| p.display().to_string().replace('\'', "''");
        let ps = UNPACK.replace("@ZIP@", &q(&zip)).replace("@ROOT@", &q(&tools));
        let status = quiet(Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]))
            .status()
            .map_err(|e| format!("Unpacking Xbox Save Transfer: {e}"))?;
        match status.code() {
            Some(0) if installed(runtime_dir) => Ok(format!("Xbox Save Transfer {RELEASE} installed. SHA-256 {}... {scan}.", &SHA256[..12])),
            Some(3) => Err("The package has a file outside its folder; nothing was installed.".to_owned()),
            _ => Err("Unpacking Xbox Save Transfer failed (close it first).".to_owned()),
        }
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Starts the tool with its data in [`data_dir`].
pub fn start(runtime_dir: &str) -> Result<String, String> {
    let data = data_dir(runtime_dir);
    std::fs::create_dir_all(&data).map_err(|e| format!("Creating {}: {e}", data.display()))?;
    Command::new(exe(runtime_dir))
        .current_dir(tool_dir(runtime_dir))
        .env("XST_DATA_DIR", &data)
        .spawn()
        .map_err(|e| format!("Starting Xbox Save Transfer: {e}"))?;
    Ok("Xbox Save Transfer started. Sign in to the Xbox app first, then use Download cloud saves in it.".into())
}

// --- Container files (the runtime's layout, crates/mivc-hle xgamesave) ---

/// `name` as a file name: letters, digits, `-` and `_` stay, other bytes become `%XX`.
fn file_name(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The container's folder name: readable part, `~`, FNV-1a 64 of the exact name.
pub fn container_folder(name: &str) -> String {
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut readable = file_name(name);
    readable.truncate(100);
    format!("{readable}~{hash:016x}")
}

fn manifest_bytes(name: &str, display: &str, blobs: &[&str]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in [name, display].into_iter().chain(blobs.iter().copied()) {
        out.extend_from_slice(&(s.len() as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }
    out
}

fn parse_manifest(bytes: &[u8]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        at += 4;
        out.push(String::from_utf8(bytes.get(at..at + len)?.to_vec()).ok()?);
        at += len;
    }
    (out.len() >= 2).then_some(out)
}

fn version_of(name: &str) -> Option<u64> {
    name.strip_prefix('v').filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))?.parse().ok()
}

/// The newest committed version of a container folder: its path and blob names.
fn newest_version(dir: &Path) -> Option<(u64, PathBuf, Vec<String>)> {
    let mut best: Option<(u64, PathBuf, Vec<String>)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let Some(n) = version_of(&entry.file_name().to_string_lossy()) else { continue };
        let path = entry.path();
        let Some(names) = std::fs::read(path.join("manifest")).ok().and_then(|m| parse_manifest(&m)) else { continue };
        if best.as_ref().is_none_or(|(b, _, _)| n > *b) {
            best = Some((n, path, names[2..].to_vec()));
        }
    }
    best
}

fn highest_number(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| version_of(&e.file_name().to_string_lossy()))
        .max()
        .unwrap_or(0)
}

/// Writes a new version of container `name` under `provider` and commits it with one rename.
pub fn write_container(provider: &Path, name: &str, display: &str, blobs: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    use std::io::Write as _;
    let dir = provider.join(container_folder(name));
    std::fs::create_dir_all(&dir)?;
    let number = highest_number(&dir) + 1;
    let staged = dir.join(format!("v{number}.new"));
    if staged.exists() {
        std::fs::remove_dir_all(&staged)?;
    }
    std::fs::create_dir_all(&staged)?;
    let write = |path: PathBuf, data: &[u8]| -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        f.write_all(data)?;
        f.sync_all()
    };
    for (i, (_, data)) in blobs.iter().enumerate() {
        write(staged.join(i.to_string()), data)?;
    }
    let names: Vec<&str> = blobs.iter().map(|(n, _)| n.as_str()).collect();
    write(staged.join("blobs"), &(names.len() as u32).to_le_bytes())?;
    write(staged.join("manifest"), &manifest_bytes(name, display, &names))?;
    std::fs::rename(&staged, dir.join(format!("v{number}")))
}

/// The folder holding the containers (`<saves>\<user>\<service config>`): the first one with a container in it.
pub fn provider_dir(saves_dir: &Path) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: usize) -> Option<PathBuf> {
        let subs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        if subs.iter().any(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains('~'))) {
            return Some(dir.to_path_buf());
        }
        if depth == 0 {
            return None;
        }
        subs.iter().find_map(|s| walk(s, depth - 1))
    }
    walk(saves_dir, 3)
}

// --- The tool's downloads ---

#[derive(Deserialize)]
struct Backup {
    containers: Vec<Record>,
}

#[derive(Deserialize)]
struct Record {
    container: Meta,
    atoms: Vec<Atom>,
}

#[derive(Deserialize)]
struct Meta {
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
}

#[derive(Deserialize)]
struct Atom {
    name: String,
    path: String,
}

#[derive(Deserialize)]
struct Workspace {
    containers: Vec<WorkContainer>,
}

#[derive(Deserialize)]
struct WorkContainer {
    name: String,
    files: Vec<WorkFile>,
}

#[derive(Deserialize)]
struct WorkFile {
    name: String,
    path: String,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Reading {}: {e}", path.display()))?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{} is not a download Xbox Save Transfer made: {e}", path.display()))
}

/// `relative` inside `root`, refusing anything that leaves it.
fn inside(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let bad = relative.is_empty() || relative.contains(':') || relative.starts_with(['/', '\\']) || relative.split(['/', '\\']).any(|p| p == "..");
    if bad {
        return Err(format!("The download names a file outside its folder ({relative}); nothing was copied."));
    }
    Ok(root.join(relative))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b)) && !name.contains("..")
}

/// The newest download (a folder with `backup.json`) in the tool's data folder.
pub fn newest_download(data: &Path) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
        let file = dir.join("backup.json");
        if let Ok(m) = std::fs::metadata(&file) {
            out.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), dir.to_path_buf()));
            return;
        }
        if depth == 0 {
            return;
        }
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), depth - 1, out);
            }
        }
    }
    let mut found = Vec::new();
    walk(data, 5, &mut found);
    found.into_iter().max_by_key(|(t, _)| *t).map(|(_, p)| p)
}

/// Copies every container of `download` into the save folder as a new version.
/// The editable copy (with the tool's replacements) is used when there is one.
pub fn import_download(download: &Path, provider: &Path) -> Result<usize, String> {
    let backup: Backup = read_json(&download.join("backup.json"))?;
    let workspace: Option<Workspace> = download.join("workspace.json").is_file().then(|| read_json(&download.join("workspace.json"))).transpose()?;
    let mut planned = Vec::new();
    for rec in &backup.containers {
        let name = &rec.container.file_name;
        if !valid_name(name) {
            return Err(format!("The download has a container named {name:?}; nothing was copied."));
        }
        let edited = workspace.as_ref().and_then(|w| w.containers.iter().find(|c| &c.name == name));
        let mut blobs = Vec::new();
        for atom in &rec.atoms {
            let rel = edited.and_then(|c| c.files.iter().find(|f| f.name == atom.name)).map_or(&atom.path, |f| &f.path);
            let data = std::fs::read(inside(download, rel)?).map_err(|e| format!("Reading {rel}: {e}"))?;
            blobs.push((atom.name.clone(), data));
        }
        if blobs.is_empty() {
            continue;
        }
        let display = rec.container.display_name.clone().unwrap_or_else(|| name.clone());
        planned.push((name.clone(), display, blobs));
    }
    if planned.is_empty() {
        return Err("The download holds no save.".into());
    }
    for (name, display, blobs) in &planned {
        write_container(provider, name, display, blobs).map_err(|e| format!("Writing {name} (close the game first): {e}"))?;
    }
    Ok(planned.len())
}

/// Writes the local saves over the download's editable files, for the tool's
/// Refresh local files and upload. Only containers and blobs found on both sides.
pub fn export_to_download(download: &Path, provider: &Path) -> Result<usize, String> {
    if !download.join("workspace.json").is_file() {
        return Err("That download has no editable copy yet: open it in Xbox Save Transfer once.".into());
    }
    let workspace: Workspace = read_json(&download.join("workspace.json"))?;
    let mut writes = Vec::new();
    for c in &workspace.containers {
        let Some((_, vdir, names)) = newest_version(&provider.join(container_folder(&c.name))) else { continue };
        for f in &c.files {
            if let Some(i) = names.iter().position(|n| *n == f.name) {
                let data = std::fs::read(vdir.join(i.to_string())).map_err(|e| format!("Reading {} {}: {e}", c.name, f.name))?;
                writes.push((inside(download, &f.path)?, data));
            }
        }
    }
    if writes.is_empty() {
        return Err("None of the download's saves is in the local save folder.".into());
    }
    for (path, data) in &writes {
        std::fs::write(path, data).map_err(|e| format!("Writing {}: {e}", path.display()))?;
    }
    Ok(writes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mivc-xst-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn folders_and_manifests_match_the_runtime() {
        assert_eq!(container_folder("SARC0000"), "SARC0000~f3a9b4e1a0576c96");
        assert_eq!(container_folder("Player"), "Player~333dc56ddffd8ea0");
        let m = manifest_bytes("Player", "Player", &["Save Game Data", "Save Game Header"]);
        assert_eq!(m.len(), 58);
        assert_eq!(parse_manifest(&m).unwrap(), ["Player", "Player", "Save Game Data", "Save Game Header"]);
    }

    #[test]
    fn the_release_is_pinned() {
        assert!(URL.starts_with("https://github.com/LotteWS/Xbox-Save-Transfer/releases/download/") && URL.contains(RELEASE));
        assert!(SHA256.len() == 64 && SHA256.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn a_download_is_imported_and_local_saves_go_back_to_it() {
        let base = tmp("rt");
        let dl = base.join("dl");
        let provider = base.join("saves").join("0009000000000001").join("svc");
        std::fs::create_dir_all(dl.join("containers/0000/atoms")).unwrap();
        std::fs::create_dir_all(dl.join("editable/0000-SARC0000")).unwrap();
        std::fs::write(dl.join("containers/0000/atoms/0000.bin"), b"DATA").unwrap();
        std::fs::write(dl.join("containers/0000/atoms/0001.bin"), b"HEAD").unwrap();
        std::fs::write(dl.join("editable/0000-SARC0000/0000-Save Game Data"), b"EDITED").unwrap();
        std::fs::write(dl.join("editable/0000-SARC0000/0001-Save Game Header"), b"HEAD").unwrap();
        std::fs::write(dl.join("backup.json"), r#"{"schema":1,"containers":[{"container":{"fileName":"SARC0000","displayName":"SARC0000"},"atoms":[{"name":"Save Game Data","path":"containers/0000/atoms/0000.bin"},{"name":"Save Game Header","path":"containers/0000/atoms/0001.bin"}]}]}"#).unwrap();
        std::fs::write(dl.join("workspace.json"), r#"{"schema":1,"containers":[{"name":"SARC0000","files":[{"name":"Save Game Data","path":"editable/0000-SARC0000/0000-Save Game Data"},{"name":"Save Game Header","path":"editable/0000-SARC0000/0001-Save Game Header"}]}]}"#).unwrap();
        assert_eq!(newest_download(&base), Some(dl.clone()));

        assert_eq!(import_download(&dl, &provider).unwrap(), 1);
        let dir = provider.join("SARC0000~f3a9b4e1a0576c96");
        assert_eq!(std::fs::read(dir.join("v1/0")).unwrap(), b"EDITED");
        assert_eq!(std::fs::read(dir.join("v1/blobs")).unwrap(), 2u32.to_le_bytes());
        assert_eq!(provider_dir(&base.join("saves")), Some(provider.clone()));
        assert_eq!(import_download(&dl, &provider).unwrap(), 1);
        assert!(dir.join("v2/manifest").is_file());

        write_container(&provider, "SARC0000", "SARC0000", &[("Save Game Data".into(), b"LOCAL".to_vec()), ("Save Game Header".into(), b"H2".to_vec())]).unwrap();
        assert_eq!(export_to_download(&dl, &provider).unwrap(), 2);
        assert_eq!(std::fs::read(dl.join("editable/0000-SARC0000/0000-Save Game Data")).unwrap(), b"LOCAL");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn paths_and_names_outside_the_download_are_refused() {
        let root = Path::new(r"C:\dl");
        assert!(inside(root, "../x").is_err() && inside(root, r"C:\x").is_err() && inside(root, "/x").is_err());
        assert!(inside(root, "editable/0000-SARC0000/0000-Save Game Data").is_ok());
        assert!(valid_name("SARC0015") && valid_name("SettingsProfileSettings"));
        assert!(!valid_name("..\\x") && !valid_name("a:b") && !valid_name(""));
    }
}
