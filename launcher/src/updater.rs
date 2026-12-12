// --- GitHub Release Updater ---
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const GITHUB_REPO_URL: &str = "https://github.com/arshiatxd/miamiVice";
pub const GITHUB_RELEASES_API: &str =
    "https://api.github.com/repos/arshiatxd/miamiVice/releases/latest";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Metadata for the latest published GitHub release asset.
#[derive(Debug, Clone)]
pub struct UpdateRelease {
    pub version: String,
    pub html_url: String,
    pub download_url: Option<String>,
    pub asset_name: Option<String>,
    pub asset_size: u64,
    /// The asset's SHA-256 as the release publishes it (GitHub's asset
    /// digest, else a line of the notes naming the file); `None`: none.
    pub sha256: Option<String>,
    pub notes: String,
}

/// Lifecycle states for background release checks, downloads, and staging.
#[derive(Debug, Clone, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(UpdateRelease),
    Downloading {
        version: String,
        progress: f32,
        status: String,
    },
    ReadyToApply {
        version: String,
        apply_target: PathBuf,
        is_exe_script: bool,
    },
    Failed(String),
}

/// Shared updater state guarded across background and UI threads (rendered inline on Home & Others).
#[derive(Debug, Default)]
pub struct UpdateState {
    pub status: UpdateStatus,
    pub dismissed: bool,
}

/// Deserialized GitHub latest release API payload.
#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// Deserialized GitHub release downloadable asset entry.
#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    /// `sha256:<hex>`, which GitHub publishes for release assets.
    #[serde(default)]
    digest: Option<String>,
}

/// The largest update archive the launcher unpacks (all entries together).
const MAX_UNPACKED_BYTES: u64 = 4 << 30;

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// The asset's published SHA-256: GitHub's digest, else a notes line that
/// names the file and carries a 64-digit hex hash.
fn published_sha256(asset: &GhAsset, notes: &str) -> Option<String> {
    if let Some(d) = asset.digest.as_deref().and_then(|d| d.trim().strip_prefix("sha256:"))
        && is_hex64(d)
    {
        return Some(d.to_ascii_uppercase());
    }
    notes
        .lines()
        .filter(|l| l.contains(asset.name.as_str()))
        .find_map(|l| l.split(|c: char| !c.is_ascii_hexdigit()).find(|w| is_hex64(w)).map(str::to_ascii_uppercase))
}

/// Only files of this project's GitHub releases, over HTTPS.
pub fn allowed_download_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix(GITHUB_REPO_URL).and_then(|r| r.strip_prefix("/releases/download/")) else {
        return false;
    };
    !rest.is_empty() && !rest.contains("..") && !rest.contains(['?', '#', '\\'])
}

/// GitHub's error message in an API answer (no release in it), in plain words.
fn api_error(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    if v.get("tag_name").is_some() {
        return None;
    }
    let msg = v.get("message")?.as_str()?.to_owned();
    Some(if msg.to_ascii_lowercase().contains("rate limit") {
        "GitHub's limit for update checks was reached. The launcher checks again later; nothing else is affected.".into()
    } else {
        format!("GitHub: {msg}")
    })
}

/// The downloaded file's SHA-256 against the release's; nothing runs without a match.
fn verify_download(path: &Path, want: Option<&str>) -> Result<(), String> {
    let Some(want) = want else {
        return Err("The release publishes no SHA-256 for this file, so it was not run. Its release page was opened instead.".into());
    };
    let got = crate::modmanifest::sha256_file(path).map_err(|e| format!("Reading the download: {e}"))?;
    if got.eq_ignore_ascii_case(want) {
        Ok(())
    } else {
        Err(format!("The download's SHA-256 ({got}) is not the release's ({want}); it was deleted and not run."))
    }
}

/// Every entry of the update zip stays inside the folder it is unpacked to,
/// and all of them together are at most [`MAX_UNPACKED_BYTES`].
fn check_zip(path: &Path) -> Result<(), String> {
    let p = path.display().to_string().replace('\'', "''");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; $z = [IO.Compression.ZipFile]::OpenRead('{p}'); try {{ $bad = @($z.Entries | Where-Object {{ $_.FullName -match '(^|[\\\\/])\\.\\.([\\\\/]|$)' -or $_.FullName -match '^[\\\\/]' -or $_.FullName -match ':' }}).Count; $sum = ($z.Entries | Measure-Object Length -Sum).Sum; if ($bad -gt 0) {{ exit 3 }}; if ($sum -gt {MAX_UNPACKED_BYTES}) {{ exit 4 }}; exit 0 }} finally {{ $z.Dispose() }}"
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Checking the update archive: {e}"))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(3) => Err("The update archive has paths that leave its folder; it was not unpacked.".into()),
        Some(4) => Err("The update archive unpacks to more than 4 GB; it was not unpacked.".into()),
        _ => Err("The update archive could not be read; it was not unpacked.".into()),
    }
}

// --- UI Text Sanitizer ---
/// Replaces glyphs missing from the embedded UI font (such as `→`, `–`, `—`) with ASCII equivalents so egui never renders tofu boxes.
pub fn sanitize_ui_text(s: &str) -> String {
    s.replace('\u{2192}', "->")
        .replace(['\u{2013}', '\u{2014}'], "-")
}

// --- Version & Browser Helpers ---
/// Parses a semantic version tag into `(major, minor, patch)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    Some((major, minor, patch))
}

/// Returns true when the remote tag is strictly newer than the running version.
pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// Opens a release URL in the system default web browser.
pub fn open_url(url: &str) {
    let _ = Command::new("cmd")
        .args(["/C", "start", "", url])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

// --- Background Release Fetch & Apply ---
/// Queries the GitHub Releases API asynchronously for newer MiamiVice builds.
pub fn spawn_update_check(
    state: Arc<Mutex<UpdateState>>,
    ctx: Option<egui::Context>,
    manual: bool,
) {
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(st.status, UpdateStatus::Checking | UpdateStatus::Downloading { .. }) {
            return;
        }
        if manual {
            st.dismissed = false;
        }
        st.status = UpdateStatus::Checking;
    }
    if let Some(ref c) = ctx {
        c.request_repaint();
    }

    std::thread::spawn(move || {
        let wake = |ctx: &Option<egui::Context>| {
            if let Some(c) = ctx {
                c.request_repaint();
            }
        };
        let output = Command::new("curl.exe")
            .args([
                "-sSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                "8",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                &format!("User-Agent: MiamiVice-Launcher/{CURRENT_VERSION}"),
                GITHUB_RELEASES_API,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output();

        let Ok(out) = output else {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = if manual {
                UpdateStatus::Failed("Could not check GitHub for updates - check your connection.".into())
            } else {
                UpdateStatus::Idle
            };
            drop(st);
            wake(&ctx);
            return;
        };
        if !out.status.success() {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = if manual {
                UpdateStatus::Failed("Could not check GitHub for updates - check your connection.".into())
            } else {
                UpdateStatus::Idle
            };
            drop(st);
            wake(&ctx);
            return;
        }
        if let Some(msg) = api_error(&out.stdout) {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = if manual { UpdateStatus::Failed(msg) } else { UpdateStatus::Idle };
            drop(st);
            wake(&ctx);
            return;
        }
        let Ok(rel) = serde_json::from_slice::<GhRelease>(&out.stdout) else {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = if manual {
                UpdateStatus::Failed("Could not parse GitHub release metadata.".into())
            } else {
                UpdateStatus::Idle
            };
            drop(st);
            wake(&ctx);
            return;
        };

        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if is_newer_version(&rel.tag_name, CURRENT_VERSION) {
            let best_asset = rel
                .assets
                .iter()
                .find(|a| {
                    let n = a.name.to_ascii_lowercase();
                    n.contains("setup") && n.ends_with(".exe")
                })
                .or_else(|| {
                    rel.assets
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case("MiamiVice.exe"))
                })
                .or_else(|| {
                    rel.assets
                        .iter()
                        .find(|a| a.name.to_ascii_lowercase().ends_with(".exe"))
                })
                .or_else(|| {
                    rel.assets
                        .iter()
                        .find(|a| a.name.to_ascii_lowercase().ends_with(".zip"))
                });
            let sha256 = best_asset.and_then(|a| published_sha256(a, &rel.body));
            let html_url = if rel.html_url.is_empty() {
                format!("{GITHUB_REPO_URL}/releases/latest")
            } else {
                rel.html_url
            };
            st.status = UpdateStatus::Available(UpdateRelease {
                version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
                html_url,
                download_url: best_asset.map(|a| a.browser_download_url.clone()),
                asset_name: best_asset.map(|a| a.name.clone()),
                asset_size: best_asset.map_or(0, |a| a.size),
                sha256,
                notes: sanitize_ui_text(&rel.body),
            });
        } else {
            st.status = UpdateStatus::UpToDate;
        }
        drop(st);
        wake(&ctx);
    });
}

/// Resolves the active MiamiVice installation directory from the running exe or configured runtime folder.
pub fn resolve_install_dir(current_exe: Option<&Path>, runtime_dir: &str) -> PathBuf {
    let exe_dir = current_exe.and_then(|p| p.parent()).map(Path::to_path_buf);
    let has_runtime_files = |dir: &Path| {
        dir.join("MiamiViceRuntime.exe").is_file()
            || dir.join("victory.exe").is_file()
            || dir.join("miamivice_launcher.json").is_file()
    };
    let chosen = match exe_dir {
        Some(ref dir) if has_runtime_files(dir) => dir.clone(),
        Some(dir) => {
            let rt = Path::new(runtime_dir.trim());
            if !runtime_dir.trim().is_empty() && has_runtime_files(rt) {
                rt.to_path_buf()
            } else {
                dir
            }
        }
        None => PathBuf::from(runtime_dir.trim()),
    };
    sanitize_cli_dir(&chosen)
}

/// Strips redundant trailing path separators (preserving drive roots) so cmd quotes never escape.
fn sanitize_cli_dir(dir: &Path) -> PathBuf {
    let raw = dir.to_string_lossy();
    let trimmed = raw.trim().trim_end_matches(['/', '\\']);
    if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        PathBuf::from(format!("{trimmed}\\."))
    } else if trimmed.is_empty() {
        dir.to_path_buf()
    } else {
        PathBuf::from(trimmed)
    }
}

/// Builds the self-update batch script for an extracted release zip archive.
fn build_zip_update_script(extract_dir: &Path, cache_dir: &Path, install_dir: &Path) -> String {
    let clean_dir = sanitize_cli_dir(install_dir);
    let target_exe = clean_dir.join("MiamiVice.exe");
    let legacy_cmd = clean_dir.join("uninstall.cmd");
    let legacy_rt = clean_dir.join("victory.exe");
    format!(
        "@echo off\r\nchcp 65001 >nul\r\n\
         for /L %%i in (1,1,15) do (\r\n\
         tasklist /FI \"IMAGENAME eq MiamiVice.exe\" 2>nul | find /I \"MiamiVice.exe\" >nul || goto mv_zip_ready\r\n\
         ping 127.0.0.1 -n 2 >nul\r\n\
         )\r\n\
         :mv_zip_ready\r\n\
         xcopy /E /Y /I /Q \"{}\\*\" \"{}\" >nul\r\n\
         del /F /Q \"{}\" >nul 2>&1\r\n\
         del /F /Q \"{}\" >nul 2>&1\r\n\
         rmdir /S /Q \"{}\" >nul 2>&1\r\n\
         start \"\" \"{}\"\r\n\
         del \"%~f0\" >nul 2>&1\r\n",
        extract_dir.display(),
        clean_dir.display(),
        legacy_cmd.display(),
        legacy_rt.display(),
        cache_dir.display(),
        target_exe.display(),
    )
}

/// Builds the self-update batch script for a downloaded Setup installer or standalone executable.
fn build_exe_update_script(
    dest: &Path,
    cache_dir: &Path,
    current_exe: &Path,
    install_dir: &Path,
    is_setup: bool,
) -> String {
    let wait_exit = "for /L %%i in (1,1,15) do (\r\n\
                     tasklist /FI \"IMAGENAME eq MiamiVice.exe\" 2>nul | find /I \"MiamiVice.exe\" >nul || goto mv_ready\r\n\
                     ping 127.0.0.1 -n 2 >nul\r\n\
                     )\r\n\
                     :mv_ready\r\n";
    let clean_dir = sanitize_cli_dir(install_dir);
    let target_exe = clean_dir.join("MiamiVice.exe");
    if is_setup {
        format!(
            "@echo off\r\nchcp 65001 >nul\r\n\
             {wait_exit}\
             \"{}\" --silent --dir \"{}\"\r\n\
             del /F /Q \"{}\" >nul 2>&1\r\n\
             rmdir /S /Q \"{}\" >nul 2>&1\r\n\
             start \"\" \"{}\"\r\n\
             del \"%~f0\" >nul 2>&1\r\n",
            dest.display(),
            clean_dir.display(),
            dest.display(),
            cache_dir.display(),
            target_exe.display(),
        )
    } else {
        format!(
            "@echo off\r\nchcp 65001 >nul\r\n\
             {wait_exit}\
             copy /Y \"{}\" \"{}\" >nul\r\n\
             del /F /Q \"{}\" >nul 2>&1\r\n\
             rmdir /S /Q \"{}\" >nul 2>&1\r\n\
             start \"\" \"{}\"\r\n\
             del \"%~f0\" >nul 2>&1\r\n",
            dest.display(),
            current_exe.display(),
            dest.display(),
            cache_dir.display(),
            current_exe.display(),
        )
    }
}

/// Downloads the release asset in the background and prepares the self-update script.
pub fn spawn_update_download(
    state: Arc<Mutex<UpdateState>>,
    release: UpdateRelease,
    runtime_dir: String,
    ctx: Option<egui::Context>,
) {
    let Some(url) = release.download_url.clone() else {
        open_url(&release.html_url);
        return;
    };
    if !allowed_download_url(&url) {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.status = UpdateStatus::Failed("The update's download address is not a file of this project's GitHub releases, so it was not downloaded.".into());
        return;
    }
    let asset_name = release
        .asset_name
        .clone()
        .unwrap_or_else(|| format!("MiamiVice-v{}.exe", release.version));

    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.dismissed = false;
        st.status = UpdateStatus::Downloading {
            version: release.version.clone(),
            progress: 0.02,
            status: format!("Downloading update v{}...", release.version),
        };
    }
    if let Some(ref c) = ctx {
        c.request_repaint();
    }

    std::thread::spawn(move || {
        let wake = |ctx: &Option<egui::Context>| {
            if let Some(c) = ctx {
                c.request_repaint();
            }
        };
        let cache_dir = std::env::temp_dir().join("MiamiViceUpdate");
        let _ = std::fs::remove_dir_all(&cache_dir);
        let _ = std::fs::create_dir_all(&cache_dir);
        let dest = cache_dir.join(&asset_name);

        let mut child = match Command::new("curl.exe")
            .args([
                "-sSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--fail",
                "--max-time",
                "300",
                "-H",
                &format!("User-Agent: MiamiVice-Launcher/{CURRENT_VERSION}"),
                "-o",
                &dest.to_string_lossy(),
                &url,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::Failed(format!("Download failed: {e}"));
                drop(st);
                wake(&ctx);
                return;
            }
        };

        let expected = release.asset_size.max(1);
        let mut fake_p = 0.05_f32;
        loop {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    if !exit.success() || !dest.is_file() {
                        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                        st.status = UpdateStatus::Failed(
                            "Download failed - check connection or GitHub release.".into(),
                        );
                        drop(st);
                        wake(&ctx);
                        return;
                    }
                    break;
                }
                Ok(None) => {
                    let got = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                    let pct = if release.asset_size > 0 {
                        (got as f32 / expected as f32).clamp(0.03, 0.96)
                    } else {
                        fake_p = (fake_p + 0.02).min(0.92);
                        fake_p
                    };
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.status = UpdateStatus::Downloading {
                        version: release.version.clone(),
                        progress: pct,
                        status: format!(
                            "Downloading v{} ({:.1} MB)...",
                            release.version,
                            got as f64 / (1024.0 * 1024.0)
                        ),
                    };
                    drop(st);
                    wake(&ctx);
                    std::thread::sleep(Duration::from_millis(120));
                }
                Err(e) => {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.status = UpdateStatus::Failed(format!("Download monitor error: {e}"));
                    drop(st);
                    wake(&ctx);
                    return;
                }
            }
        }

        if let Err(why) = verify_download(&dest, release.sha256.as_deref()) {
            let _ = std::fs::remove_file(&dest);
            if release.html_url.starts_with("https://github.com/") {
                open_url(&release.html_url);
            }
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = UpdateStatus::Failed(why);
            drop(st);
            wake(&ctx);
            return;
        }
        let lower = asset_name.to_ascii_lowercase();
        let current_exe_opt = std::env::current_exe().ok();
        let install_dir = resolve_install_dir(current_exe_opt.as_deref(), &runtime_dir);
        let current_exe = current_exe_opt.unwrap_or_else(|| install_dir.join("MiamiVice.exe"));

        if lower.ends_with(".exe") {
            let script = std::env::temp_dir().join("miamivice_apply_update.cmd");
            let cmd_body = build_exe_update_script(
                &dest,
                &cache_dir,
                &current_exe,
                &install_dir,
                lower.contains("setup"),
            );
            if std::fs::write(&script, cmd_body).is_ok() {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::ReadyToApply {
                    version: release.version,
                    apply_target: script,
                    is_exe_script: true,
                };
                drop(st);
                wake(&ctx);
                return;
            }
        } else if lower.ends_with(".zip") {
            if let Err(why) = check_zip(&dest) {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::Failed(why);
                drop(st);
                wake(&ctx);
                return;
            }
            let extract_dir = cache_dir.join("extracted");
            // What an earlier update left there would be copied over the install too.
            let _ = std::fs::remove_dir_all(&extract_dir);
            let _ = std::fs::create_dir_all(&extract_dir);
            // .NET's ZipFile, not Expand-Archive, which fails on some Windows languages (jaxe 44413bc).
            let ps = crate::unzip::powershell_command(&dest, &extract_dir);
            let unpacked = Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            // --- Unpack check: a half-unpacked update is not copied over the install ---
            if !unpacked.as_ref().is_ok_and(|s| s.success()) {
                let why = match unpacked {
                    Ok(s) => format!("The update archive could not be unpacked (PowerShell exit {:?}).", s.code()),
                    Err(e) => format!("The update archive could not be unpacked: {e}"),
                };
                let _ = std::fs::remove_dir_all(&extract_dir);
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::Failed(why);
                drop(st);
                wake(&ctx);
                return;
            }
            let script = std::env::temp_dir().join("miamivice_apply_update.cmd");
            let cmd_body = build_zip_update_script(&extract_dir, &cache_dir, &install_dir);
            if std::fs::write(&script, cmd_body).is_ok() {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::ReadyToApply {
                    version: release.version,
                    apply_target: script,
                    is_exe_script: true,
                };
                drop(st);
                wake(&ctx);
                return;
            }
        }

        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.status = UpdateStatus::ReadyToApply {
            version: release.version,
            apply_target: dest,
            is_exe_script: false,
        };
        drop(st);
        wake(&ctx);
    });
}

/// Executes the prepared update script or opens the downloaded package folder.
pub fn launch_apply_target(target: &Path, is_exe_script: bool) -> bool {
    if is_exe_script {
        Command::new("cmd")
            .args(["/C", &target.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    } else {
        let _ = Command::new("explorer")
            .arg(target)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_update_targets_runtime_install_dir_and_sanitizes_trailing_slash() {
        let setup = Path::new(r"C:\Temp\MiamiVice-Setup-v1.0.8.exe");
        let cache = Path::new(r"C:\Temp\MiamiViceUpdate");
        let exe = Path::new(r"F:\MiamiVice\MiamiVice.exe");
        let dir = Path::new(r"F:\MiamiVice\");
        let script = build_exe_update_script(setup, cache, exe, dir, true);
        assert!(script.contains("--silent --dir \"F:\\MiamiVice\""));
        assert!(script.contains("start \"\" \"F:\\MiamiVice\\MiamiVice.exe\""));
    }

    #[test]
    fn zip_update_targets_runtime_install_dir_and_cleans_legacy_cmd() {
        let extract = Path::new(r"C:\Temp\MiamiViceUpdate\extracted");
        let cache = Path::new(r"C:\Temp\MiamiViceUpdate");
        let dir = Path::new(r"D:\Portable\MiamiVice\");
        let script = build_zip_update_script(extract, cache, dir);
        // The script is written as UTF-8: cmd must read it so, or a non-ASCII user or folder name breaks it.
        assert!(script.starts_with("@echo off\r\nchcp 65001 >nul\r\n"));
        assert!(script.contains("xcopy /E /Y /I /Q \"C:\\Temp\\MiamiViceUpdate\\extracted\\*\" \"D:\\Portable\\MiamiVice\""));
        assert!(script.contains("del /F /Q \"D:\\Portable\\MiamiVice\\uninstall.cmd\""));
        assert!(script.contains("del /F /Q \"D:\\Portable\\MiamiVice\\victory.exe\""));
        assert!(script.contains("start \"\" \"D:\\Portable\\MiamiVice\\MiamiVice.exe\""));
    }

    #[test]
    fn resolve_install_dir_falls_back_to_runtime_dir_when_exe_dir_has_no_runtime_files() {
        let pid = std::process::id();
        let tmp = std::env::temp_dir().join(format!("mivc_upd_test_{pid}"));
        let rt_dir = tmp.join("installed");
        let exe_dir = tmp.join("other");
        let _ = std::fs::create_dir_all(&rt_dir);
        let _ = std::fs::create_dir_all(&exe_dir);
        std::fs::write(rt_dir.join("MiamiViceRuntime.exe"), b"x").unwrap();

        let resolved = resolve_install_dir(
            Some(&exe_dir.join("MiamiVice.exe")),
            &rt_dir.to_string_lossy(),
        );
        assert_eq!(resolved, rt_dir);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn downloads_are_checked_before_they_run() {
        assert!(allowed_download_url("https://github.com/arshiatxd/miamiVice/releases/download/v1.1.1/MiamiVice-Setup-v1.1.1.exe"));
        assert!(!allowed_download_url("http://github.com/arshiatxd/miamiVice/releases/download/v1.1.1/a.exe"));
        assert!(!allowed_download_url("https://github.com/someone/else/releases/download/v1/a.exe"));
        assert!(!allowed_download_url("https://evil.example/arshiatxd/miamiVice/releases/download/v1/a.exe"));
        assert!(!allowed_download_url("https://github.com/arshiatxd/miamiVice/releases/download/../x"));
        let h = "ab".repeat(32);
        let asset = GhAsset { name: "Setup.exe".into(), browser_download_url: String::new(), size: 0, digest: Some(format!("sha256:{h}")) };
        assert_eq!(published_sha256(&asset, ""), Some(h.to_ascii_uppercase()));
        let plain = GhAsset { digest: None, ..asset };
        assert_eq!(published_sha256(&plain, &format!("SHA-256 Setup.exe: {h}")), Some(h.to_ascii_uppercase()));
        assert_eq!(published_sha256(&plain, "no hash here"), None);
        assert!(api_error(br#"{"message":"API rate limit exceeded for 1.2.3.4"}"#).unwrap().contains("limit"));
        assert!(api_error(br#"{"tag_name":"v1"}"#).is_none());
        let f = std::env::temp_dir().join(format!("mivc-upd-{}", std::process::id()));
        std::fs::write(&f, b"abc").unwrap();
        assert!(verify_download(&f, Some("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD")).is_ok());
        assert!(verify_download(&f, Some(&h)).is_err());
        assert!(verify_download(&f, None).is_err());
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn gh_release_deserializes_body_notes_and_state_defaults() {
        let raw = br###"{
            "tag_name": "v1.0.10",
            "html_url": "https://github.com/arshiatxd/miamiVice/releases/tag/v1.0.10",
            "body": "## What's New\n- Faster streaming",
            "assets": [
                {
                    "name": "MiamiVice-Setup-v1.0.10.exe",
                    "browser_download_url": "https://example.invalid/setup.exe",
                    "size": 32672768
                }
            ]
        }"###;
        let rel: GhRelease = serde_json::from_slice(raw).unwrap();
        assert_eq!(rel.tag_name, "v1.0.10");
        assert!(rel.body.contains("Faster streaming"));
        assert_eq!(rel.assets.len(), 1);

        let st = UpdateState::default();
        assert!(!st.dismissed);
        assert_eq!(
            sanitize_ui_text("1.1.2 \u{2192} 1.1.3 \u{2013} notes \u{2014} fix"),
            "1.1.2 -> 1.1.3 - notes - fix"
        );
    }
}
