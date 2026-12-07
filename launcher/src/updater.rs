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

/// Shared updater state guarded across background and UI threads.
#[derive(Debug, Default)]
pub struct UpdateState {
    pub status: UpdateStatus,
    pub dismissed: bool,
    pub popup_open: bool,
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
            st.popup_open = false;
            st.status = if manual {
                UpdateStatus::Failed("Could not check GitHub for updates — check your connection.".into())
            } else {
                UpdateStatus::Idle
            };
            drop(st);
            wake(&ctx);
            return;
        };
        if !out.status.success() {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.popup_open = false;
            st.status = if manual {
                UpdateStatus::Failed("Could not check GitHub for updates — check your connection.".into())
            } else {
                UpdateStatus::Idle
            };
            drop(st);
            wake(&ctx);
            return;
        }
        let Ok(rel) = serde_json::from_slice::<GhRelease>(&out.stdout) else {
            let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
            st.popup_open = false;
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
            let html_url = if rel.html_url.is_empty() {
                format!("{GITHUB_REPO_URL}/releases/latest")
            } else {
                rel.html_url
            };
            st.popup_open = manual || !st.dismissed;
            st.status = UpdateStatus::Available(UpdateRelease {
                version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
                html_url,
                download_url: best_asset.map(|a| a.browser_download_url.clone()),
                asset_name: best_asset.map(|a| a.name.clone()),
                asset_size: best_asset.map_or(0, |a| a.size),
                notes: rel.body,
            });
        } else {
            st.popup_open = false;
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
        "@echo off\r\n\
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
            "@echo off\r\n\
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
            "@echo off\r\n\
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
    let asset_name = release
        .asset_name
        .clone()
        .unwrap_or_else(|| format!("MiamiVice-v{}.exe", release.version));

    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.dismissed = false;
        st.popup_open = true;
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
                            "Download failed — check connection or GitHub release.".into(),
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
                st.popup_open = true;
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
            let extract_dir = cache_dir.join("extracted");
            let _ = std::fs::create_dir_all(&extract_dir);
            let ps = format!(
                "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
                dest.display().to_string().replace('\'', "''"),
                extract_dir.display().to_string().replace('\'', "''"),
            );
            let _ = Command::new("powershell")
                .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
                .creation_flags(CREATE_NO_WINDOW)
                .status();
            let script = std::env::temp_dir().join("miamivice_apply_update.cmd");
            let cmd_body = build_zip_update_script(&extract_dir, &cache_dir, &install_dir);
            if std::fs::write(&script, cmd_body).is_ok() {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.popup_open = true;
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
        st.popup_open = true;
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
        assert!(!st.popup_open);
        assert!(!st.dismissed);
    }
}
