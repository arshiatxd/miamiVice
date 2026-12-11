//! RTX 20/30 DLSS through sdli1995's dlssg_sm86
//! (<https://github.com/sdli1995/dlssg_for_sm86>, MIT; its NVIDIA files keep
//! NVIDIA's terms, see `THIRD_PARTY_NOTICES.txt` in the folder), the way
//! ShyVortex's dlss-unlocked bundles it: DLSS frame generation, and an
//! optional speed-up of the DLSS upscaler (INT8 kernels).
//!
//! Nothing of it is in this repository. On request the launcher downloads
//! the release from GitHub, checks it against the SHA-256 GitHub publishes
//! for it, and unpacks what it uses into `mfg\dlssg_sm86` beside the
//! runtime: the proxy `version.dll`, its ini, the backend, the kernel pack,
//! the DLSS-G runtime, the upscaler speed-up files, the license and the
//! notices (about 129 MB of the 247 MB package; ray reconstruction, which
//! the game does not use, and XeSS-FG are left out). The runtime loads the
//! proxy before NGX on RTX 20/30 cards when `MIVC_DLSSG_SM86` names the
//! folder; the launcher writes the ini first.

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
/// The DLSS upscaler speed-up: the DLSS snippet and its INT8 kernel pack.
pub const SR_FILES: [&str; 2] = ["dlssg_sm86/sr/nvngx_dlss.dll", "dlssg_sm86/sr/sr_kernels.dll"];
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

/// The upscaler speed-up's files are there too.
pub fn sr_installed(runtime_dir: &str) -> bool {
    let d = dir(runtime_dir);
    installed(runtime_dir) && SR_FILES.iter().all(|f| d.join(f).is_file())
}

/// Deletes the folder.
pub fn remove(runtime_dir: &str) -> Result<(), String> {
    let d = dir(runtime_dir);
    if d.exists() {
        std::fs::remove_dir_all(&d).map_err(|e| format!("Removing {}: {e}", d.display()))?;
    }
    Ok(())
}

/// `[SuperResolution] Mode` for the launcher's setting: `perf` (the
/// Performance tier), `precision` (the Precision tier), anything else off.
pub fn sr_ini_mode(value: &str) -> &'static str {
    match value.trim().to_ascii_lowercase().as_str() {
        "perf" | "performance" => "Auto-PERF",
        "precision" => "Auto-INT8",
        _ => "Off",
    }
}

/// `text` (a `dlssg_sm86.ini`) with `key=value` in `[section]`; everything
/// else is kept. A missing key goes at the end of its section, a missing
/// section at the end of the file.
pub fn ini_with(text: &str, section: &str, key: &str, value: &str) -> String {
    let line = format!("{key}={value}\r\n");
    let is_section = |s: &str| s.eq_ignore_ascii_case(section);
    let mut out = String::with_capacity(text.len() + line.len() + section.len() + 4);
    let mut current = String::new();
    let mut done = false;
    for raw in text.lines() {
        let t = raw.trim();
        if t.starts_with('[') {
            if is_section(&current) && !done {
                out.push_str(&line);
                done = true;
            }
            current = t.trim_matches(|c| c == '[' || c == ']').trim().to_owned();
        } else if is_section(&current)
            && !t.starts_with(';')
            && t.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(key))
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
        if !is_section(&current) {
            out.push_str(&format!("[{section}]\r\n"));
        }
        out.push_str(&line);
    }
    out
}

/// `text` with `[FrameGeneration] MaxGeneratedFrames` set to `generated`
/// (1 = 2x to 5 = 6x).
pub fn ini_with_max_generated(text: &str, generated: u32) -> String {
    ini_with(text, "FrameGeneration", "MaxGeneratedFrames", &generated.clamp(1, 5).to_string())
}

/// `text` with what the launcher asks for: frame generation on with
/// `generated` frames to each of the game's (`None`: off) and the upscaler
/// speed-up's `[SuperResolution] Mode` ([`sr_ini_mode`]).
pub fn ini_with_settings(text: &str, generated: Option<u32>, sr_mode: &str) -> String {
    let mut out = ini_with(text, "General", "Enabled", if generated.is_some() { "1" } else { "0" });
    if let Some(g) = generated {
        out = ini_with_max_generated(&out, g);
    }
    ini_with(&out, "SuperResolution", "Mode", sr_mode)
}

/// Writes [`ini_with_settings`] into the folder's ini.
pub fn write_settings(dir: &Path, generated: Option<u32>, sr_mode: &str) -> std::io::Result<()> {
    let path = dir.join("dlssg_sm86.ini");
    let text = std::fs::read_to_string(&path)?;
    let new = ini_with_settings(&text, generated, sr_mode);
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
    let names = NEEDED
        .iter()
        .chain(SR_FILES.iter())
        .chain(NOTICES.iter())
        .map(|n| format!("'{n}'"))
        .collect::<Vec<_>>()
        .join(",");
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
    if !sr_installed(runtime_dir) {
        return Err(format!("Some dlssg_sm86 files are missing in {} after unpacking.", dest.display()));
    }
    Ok(format!(
        "dlssg_sm86 {RELEASE} installed in {}: DLSS frame generation and the DLSS upscaler speed-up on RTX 20/30 cards.",
        dest.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[General]\r\nEnabled=1\r\n\r\n[FrameGeneration]\r\nEngine=DLSS\r\n; 1=2X\r\nMaxGeneratedFrames=3\r\n\r\n[DLSSG]\r\nOptimized=1\r\n\r\n[SuperResolution]\r\n; Off (default) | Auto-PERF\r\nMode=Off\r\n";

    #[test]
    fn the_ini_gets_the_asked_frame_count() {
        let out = ini_with_max_generated(INI, 1);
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
    fn the_ini_gets_frame_generation_and_the_upscaler_mode() {
        let sr_only = ini_with_settings(INI, None, sr_ini_mode("perf"));
        assert!(sr_only.contains("[General]\r\nEnabled=0\r\n"), "{sr_only}");
        assert!(sr_only.contains("; Off (default) | Auto-PERF\r\nMode=Auto-PERF\r\n"), "{sr_only}");
        assert!(sr_only.contains("MaxGeneratedFrames=3\r\n"), "{sr_only}");

        let both = ini_with_settings(INI, Some(2), sr_ini_mode("precision"));
        assert!(both.contains("Enabled=1\r\n") && both.contains("MaxGeneratedFrames=2\r\n"), "{both}");
        assert!(both.contains("Mode=Auto-INT8\r\n"), "{both}");
        assert_eq!(both.matches("Mode=").count(), 1, "{both}");

        let fg_only = ini_with_settings(INI, Some(1), sr_ini_mode("off"));
        assert!(fg_only.contains("[SuperResolution]\r\n; Off (default) | Auto-PERF\r\nMode=Off\r\n"), "{fg_only}");
        assert_eq!(sr_ini_mode("anything"), "Off");
    }

    #[test]
    fn the_release_is_pinned_and_only_the_used_files_are_taken() {
        assert!(URL.starts_with("https://github.com/sdli1995/dlssg_for_sm86/releases/download/"));
        assert!(URL.contains(RELEASE));
        assert_eq!(SHA256.len(), 64);
        assert!(SHA256.chars().all(|c| c.is_ascii_hexdigit()));
        let all = || NEEDED.iter().chain(SR_FILES.iter()).chain(NOTICES.iter());
        assert!(all().all(|n| !n.contains("..") && !n.starts_with('/') && !n.contains(':')));
        assert!(!all().any(|n| n.contains("/rr/") || n.contains("/xefg/")));
        assert!(!NEEDED.iter().any(|n| n.contains("/sr/")));
        assert!(SR_FILES.iter().all(|n| n.starts_with("dlssg_sm86/sr/")));
    }

    #[test]
    fn installed_needs_every_file() {
        let rt = std::env::temp_dir().join(format!("mivc-sm86-launcher-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rt);
        let rt_s = rt.display().to_string();
        assert!(!installed(&rt_s));
        let put = |f: &str| {
            let p = dir(&rt_s).join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        };
        NEEDED.iter().for_each(|f| put(f));
        assert!(installed(&rt_s));
        assert!(!sr_installed(&rt_s));
        SR_FILES.iter().for_each(|f| put(f));
        assert!(sr_installed(&rt_s));
        std::fs::remove_file(dir(&rt_s).join(NEEDED[3])).unwrap();
        assert!(!installed(&rt_s) && !sr_installed(&rt_s));
        remove(&rt_s).unwrap();
        assert!(!dir(&rt_s).exists());
        let _ = std::fs::remove_dir_all(&rt);
    }
}
