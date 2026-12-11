//! RTX 20/30 frame generation through sdli1995's dlssg_sm86
//! (<https://github.com/sdli1995/dlssg_for_sm86>, MIT; its NVIDIA files keep
//! NVIDIA's terms, see `THIRD_PARTY_NOTICES.txt` in the folder), the way
//! ShyVortex's dlss-unlocked bundles it.
//!
//! Nothing of it is in this repository. On request the launcher downloads
//! the release from GitHub, checks it against the SHA-256 GitHub publishes
//! for it, and unpacks only what frame generation needs into
//! `mfg\dlssg_sm86` beside the runtime: the proxy `version.dll`, its ini,
//! the backend, the kernel pack, the DLSS-G runtime, the license and the
//! notices (about 31 MB of the 247 MB package; the super resolution, ray
//! reconstruction and XeSS-FG parts are left out). The runtime loads the
//! proxy before NGX on RTX 20/30 cards when `MIVC_DLSSG_SM86` names the
//! folder.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::runner::{ActiveTask, WorkerState};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// The release fetched.
pub const RELEASE: &str = "0.4.3-bugfix2";
/// Its package on GitHub.
pub const URL: &str =
    "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip";
/// The package's SHA-256, as GitHub publishes it for the release asset.
pub const SHA256: &str = "032735C063D372D52961CA4583D449FA2F800BE74D5D6373DA3EE9B574BC0860";
/// The package's size, for the progress bar.
const ZIP_BYTES: u64 = 145_644_848;
/// The files frame generation needs, as named in the package.
pub const NEEDED: [&str; 5] = [
    "version.dll",
    "dlssg_sm86.ini",
    "dlssg_sm86/backend/sm86_backend.dll",
    "dlssg_sm86/kernels/fg_kernels.dll",
    "dlssg_sm86/runtime/nvngx_dlssg.dll",
];
/// The license and the notices, kept beside the files.
const NOTICES: [&str; 2] = ["LICENSE.md", "THIRD_PARTY_NOTICES.txt"];

/// `mfg\dlssg_sm86` beside the runtime.
pub fn dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("mfg").join("dlssg_sm86")
}

/// Every file frame generation needs is there.
pub fn installed(runtime_dir: &str) -> bool {
    let d = dir(runtime_dir);
    NEEDED.iter().all(|f| d.join(f).is_file())
}

/// Deletes the folder.
pub fn remove(runtime_dir: &str) -> Result<(), String> {
    let d = dir(runtime_dir);
    if d.exists() {
        std::fs::remove_dir_all(&d).map_err(|e| format!("Removing {}: {e}", d.display()))?;
    }
    Ok(())
}

/// `text` (a `dlssg_sm86.ini`) with `[FrameGeneration] MaxGeneratedFrames`
/// set to `generated` (1 = 2x to 5 = 6x); everything else is kept.
pub fn ini_with_max_generated(text: &str, generated: u32) -> String {
    let line = format!("MaxGeneratedFrames={}\r\n", generated.clamp(1, 5));
    let in_fg = |s: &str| s.eq_ignore_ascii_case("FrameGeneration");
    let mut out = String::with_capacity(text.len() + line.len());
    let mut section = String::new();
    let mut done = false;
    for raw in text.lines() {
        let t = raw.trim();
        if t.starts_with('[') {
            if in_fg(&section) && !done {
                out.push_str(&line);
                done = true;
            }
            section = t.trim_matches(|c| c == '[' || c == ']').trim().to_owned();
        } else if in_fg(&section)
            && t.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case("MaxGeneratedFrames"))
        {
            if !done {
                out.push_str(&line);
                done = true;
            }
            continue;
        }
        out.push_str(raw);
        out.push_str("\r\n");
    }
    if !done {
        if !in_fg(&section) {
            out.push_str("[FrameGeneration]\r\n");
        }
        out.push_str(&line);
    }
    out
}

/// Sets the ini's frame count to the one asked for in the launcher.
pub fn set_max_generated(dir: &Path, generated: u32) -> std::io::Result<()> {
    let path = dir.join("dlssg_sm86.ini");
    let text = std::fs::read_to_string(&path)?;
    let new = ini_with_max_generated(&text, generated);
    if new != text {
        std::fs::write(&path, new)?;
    }
    Ok(())
}

fn quoted(p: &Path) -> String {
    p.display().to_string().replace('\'', "''")
}

fn set_status(worker: &Arc<Mutex<WorkerState>>, progress: f32, status: String) {
    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
    st.progress = progress;
    st.status = status;
}

/// Downloads, checks and unpacks the release on a thread of its own.
pub fn spawn_fetch(runtime_dir: String, worker: Arc<Mutex<WorkerState>>) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.active_task = ActiveTask::InstallingSdk;
        st.progress = 0.02;
        st.status = format!("Downloading dlssg_sm86 {RELEASE}...");
    }
    std::thread::spawn(move || {
        let result = fetch(&runtime_dir, &worker);
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        let msg = match result {
            Ok(m) | Err(m) => m,
        };
        st.push_log(format!("[dlssg_sm86] {msg}"));
        st.toast_pending = Some(msg.clone());
        st.status = msg;
        st.busy = false;
        st.paused = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 1.0;
    });
}

fn fetch(runtime_dir: &str, worker: &Arc<Mutex<WorkerState>>) -> Result<String, String> {
    let tmp = std::env::temp_dir().join("MiamiViceSm86");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let zip = tmp.join(format!("dlssg-release-{RELEASE}-x64.zip"));
    let mut child = Command::new("curl.exe")
        .args(["-sSL", "--proto", "=https", "--proto-redir", "=https", "--fail", "--max-time", "1800", "-o"])
        .arg(&zip)
        .arg(URL)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("The download of dlssg_sm86 did not start: {e}"))?;
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                if !exit.success() || !zip.is_file() {
                    let _ = std::fs::remove_dir_all(&tmp);
                    return Err("The download of dlssg_sm86 failed: check the connection or GitHub.".into());
                }
                break;
            }
            Ok(None) => {
                let got = std::fs::metadata(&zip).map(|m| m.len()).unwrap_or(0);
                let part = (got as f32 / ZIP_BYTES as f32).clamp(0.0, 1.0);
                set_status(
                    worker,
                    0.02 + 0.8 * part,
                    format!(
                        "Downloading dlssg_sm86 {RELEASE}: {:.0} / {:.0} MB",
                        got as f64 / 1_048_576.0,
                        ZIP_BYTES as f64 / 1_048_576.0
                    ),
                );
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = std::fs::remove_dir_all(&tmp);
                return Err(format!("The download of dlssg_sm86 stopped: {e}"));
            }
        }
    }
    set_status(worker, 0.84, "Checking the download's SHA-256...".into());
    let got = crate::modmanifest::sha256_file(&zip).map_err(|e| format!("Reading the download: {e}"))?;
    if !got.eq_ignore_ascii_case(SHA256) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(format!("The download's SHA-256 ({got}) is not the release's ({SHA256}); it was deleted and nothing was installed."));
    }
    let dest = dir(runtime_dir);
    std::fs::create_dir_all(&dest).map_err(|e| format!("Creating {}: {e}", dest.display()))?;
    set_status(worker, 0.9, "Unpacking dlssg_sm86...".into());
    let names = NEEDED.iter().chain(NOTICES.iter()).map(|n| format!("'{n}'")).collect::<Vec<_>>().join(",");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; $z = [IO.Compression.ZipFile]::OpenRead('{zip}'); try {{ foreach ($n in @({names})) {{ $e = $z.GetEntry($n); if (-not $e) {{ exit 5 }}; $t = Join-Path '{dest}' ($n -replace '/', '\\'); New-Item -ItemType Directory -Force -Path (Split-Path $t) | Out-Null; [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $t, $true) }} }} finally {{ $z.Dispose() }}; exit 0",
        zip = quoted(&zip),
        dest = quoted(&dest),
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| format!("Unpacking dlssg_sm86: {e}"))?;
    let _ = std::fs::remove_dir_all(&tmp);
    match status.code() {
        Some(0) => {}
        Some(5) => return Err("The release does not hold the files expected (its layout changed); nothing was installed.".into()),
        _ => return Err("Unpacking dlssg_sm86 failed.".into()),
    }
    if !installed(runtime_dir) {
        return Err(format!("Some dlssg_sm86 files are missing in {} after unpacking.", dest.display()));
    }
    Ok(format!("dlssg_sm86 {RELEASE} installed in {}: DLSS frame generation on RTX 20/30 cards.", dest.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ini_gets_the_asked_frame_count() {
        let ini = "[General]\r\nEnabled=1\r\n\r\n[FrameGeneration]\r\nEngine=DLSS\r\n; 1=2X\r\nMaxGeneratedFrames=3\r\n\r\n[DLSSG]\r\nOptimized=1\r\n";
        let out = ini_with_max_generated(ini, 1);
        assert!(out.contains("MaxGeneratedFrames=1\r\n"), "{out}");
        assert_eq!(out.matches("MaxGeneratedFrames").count(), 1, "{out}");
        assert!(out.contains("Engine=DLSS\r\n") && out.contains("[DLSSG]\r\nOptimized=1\r\n"), "{out}");
        assert_eq!(ini_with_max_generated(&out, 1), out);

        let none = ini_with_max_generated("[General]\r\nEnabled=1\r\n", 9);
        assert!(none.ends_with("[FrameGeneration]\r\nMaxGeneratedFrames=5\r\n"), "{none}");
        let last = ini_with_max_generated("[FrameGeneration]\r\nEngine=DLSS\r\n", 2);
        assert!(last.ends_with("Engine=DLSS\r\nMaxGeneratedFrames=2\r\n"), "{last}");
        let middle = ini_with_max_generated("[FrameGeneration]\r\nEngine=DLSS\r\n[DLSSG]\r\nPreset=A\r\n", 3);
        assert!(middle.contains("Engine=DLSS\r\nMaxGeneratedFrames=3\r\n[DLSSG]"), "{middle}");
    }

    #[test]
    fn the_release_is_pinned_and_only_frame_generation_files_are_taken() {
        assert!(URL.starts_with("https://github.com/sdli1995/dlssg_for_sm86/releases/download/"));
        assert!(URL.contains(RELEASE));
        assert_eq!(SHA256.len(), 64);
        assert!(SHA256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(NEEDED.iter().chain(NOTICES.iter()).all(|n| !n.contains("..") && !n.starts_with('/') && !n.contains(':')));
        assert!(!NEEDED.iter().any(|n| n.contains("/sr/") || n.contains("/rr/") || n.contains("/xefg/")));
    }

    #[test]
    fn installed_needs_every_file() {
        let rt = std::env::temp_dir().join(format!("mivc-sm86-launcher-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rt);
        let rt_s = rt.display().to_string();
        assert!(!installed(&rt_s));
        for f in NEEDED {
            let p = dir(&rt_s).join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        }
        assert!(installed(&rt_s));
        std::fs::remove_file(dir(&rt_s).join(NEEDED[3])).unwrap();
        assert!(!installed(&rt_s));
        remove(&rt_s).unwrap();
        assert!(!dir(&rt_s).exists());
        let _ = std::fs::remove_dir_all(&rt);
    }
}
