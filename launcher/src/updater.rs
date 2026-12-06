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
}

/// Lifecycle states for background release checks, downloads, and staging.
#[derive(Debug, Clone, Default)]
pub enum UpdateStatus {
    #[default]
    Idle,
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
}

/// Deserialized GitHub latest release API payload.
#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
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
pub fn spawn_update_check(state: Arc<Mutex<UpdateState>>) {
    std::thread::spawn(move || {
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
            return;
        };
        if !out.status.success() {
            return;
        }
        let Ok(rel) = serde_json::from_slice::<GhRelease>(&out.stdout) else {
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
            st.status = UpdateStatus::Available(UpdateRelease {
                version: rel.tag_name.trim_start_matches(['v', 'V']).to_string(),
                html_url,
                download_url: best_asset.map(|a| a.browser_download_url.clone()),
                asset_name: best_asset.map(|a| a.name.clone()),
                asset_size: best_asset.map_or(0, |a| a.size),
            });
        } else {
            st.status = UpdateStatus::UpToDate;
        }
    });
}

/// Downloads the release asset in the background and prepares the self-update script.
pub fn spawn_update_download(
    state: Arc<Mutex<UpdateState>>,
    release: UpdateRelease,
    runtime_dir: String,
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
        st.status = UpdateStatus::Downloading {
            version: release.version.clone(),
            progress: 0.02,
            status: format!("Downloading update v{}...", release.version),
        };
    }

    std::thread::spawn(move || {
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
                    std::thread::sleep(Duration::from_millis(120));
                }
                Err(e) => {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.status = UpdateStatus::Failed(format!("Download monitor error: {e}"));
                    return;
                }
            }
        }

        let lower = asset_name.to_ascii_lowercase();
        let current_exe = std::env::current_exe().unwrap_or_else(|_| {
            Path::new(&runtime_dir).join("MiamiVice.exe")
        });
        let install_dir = current_exe
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(&runtime_dir));

        if lower.ends_with(".exe") {
            let script = std::env::temp_dir().join("miamivice_apply_update.cmd");
            let cmd_body = if lower.contains("setup") {
                format!(
                    "@echo off\r\n\
                     ping 127.0.0.1 -n 2 >nul\r\n\
                     \"{}\" --silent --dir \"{}\"\r\n\
                     del /F /Q \"{}\" >nul 2>&1\r\n\
                     rmdir /S /Q \"{}\" >nul 2>&1\r\n\
                     start \"\" \"{}\"\r\n\
                     del \"%~f0\" >nul 2>&1\r\n",
                    dest.display(),
                    install_dir.display(),
                    dest.display(),
                    cache_dir.display(),
                    install_dir.join("MiamiVice.exe").display(),
                )
            } else {
                format!(
                    "@echo off\r\n\
                     ping 127.0.0.1 -n 2 >nul\r\n\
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
            };
            if std::fs::write(&script, cmd_body).is_ok() {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::ReadyToApply {
                    version: release.version,
                    apply_target: script,
                    is_exe_script: true,
                };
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
            let cmd_body = format!(
                "@echo off\r\n\
                 ping 127.0.0.1 -n 2 >nul\r\n\
                 xcopy /E /Y /I /Q \"{}\\*\" \"{}\" >nul\r\n\
                 rmdir /S /Q \"{}\" >nul 2>&1\r\n\
                 start \"\" \"{}\"\r\n\
                 del \"%~f0\" >nul 2>&1\r\n",
                extract_dir.display(),
                install_dir.display(),
                cache_dir.display(),
                install_dir.join("MiamiVice.exe").display(),
            );
            if std::fs::write(&script, cmd_body).is_ok() {
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                st.status = UpdateStatus::ReadyToApply {
                    version: release.version,
                    apply_target: script,
                    is_exe_script: true,
                };
                return;
            }
        }

        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.status = UpdateStatus::ReadyToApply {
            version: release.version,
            apply_target: dest,
            is_exe_script: false,
        };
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
