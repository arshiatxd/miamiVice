//! Intel XeSS frame generation: Intel's XeSS SDK (Intel Simplified Software
//! License: may be used and redistributed unmodified, with its notice) is

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

use crate::download::{Job, Stage};
use crate::runner::WorkerState;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const RELEASE: &str = "3.0.2";
pub const URL: &str = "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip";
pub const SHA256: &str = "88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990";
/// `(entry in the package, file kept)`.
/// The first two are frame generation's ([`installed`]); the third the upscaler's ([`upscaler_installed`]).
pub const FILES: [(&str, &str); 4] = [
    ("bin/libxess_fg.dll", "libxess_fg.dll"),
    ("bin/libxell.dll", "libxell.dll"),
    ("bin/libxess.dll", "libxess.dll"),
    ("LICENSE.txt", "LICENSE.txt"),
];

pub fn dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("xess")
}

pub fn installed(runtime_dir: &str) -> bool {
    let d = dir(runtime_dir);
    FILES[..2].iter().all(|(_, f)| d.join(f).is_file())
}

/// The XeSS upscaler's library; a folder fetched before 1.1.2 has frame generation's files only.
pub fn upscaler_installed(runtime_dir: &str) -> bool {
    dir(runtime_dir).join("libxess.dll").is_file()
}

pub fn remove(runtime_dir: &str) -> Result<(), String> {
    let d = dir(runtime_dir);
    if d.exists() {
        std::fs::remove_dir_all(&d).map_err(|e| format!("Removing {}: {e}", d.display()))?;
    }
    Ok(())
}

fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// Fetches, verifies and unpacks the SDK through `job`; the staging folder never outlives it.
pub fn install(runtime_dir: &str, job: &mut Job) -> Result<String, String> {
    install_from(runtime_dir, URL, Some(SHA256), RELEASE, job)
}

/// Fetches an arbitrary verified or dynamically resolved XeSS SDK package through `job`.
pub fn install_from(runtime_dir: &str, url: &str, sha256: Option<&str>, version: &str, job: &mut Job) -> Result<String, String> {
    let tmp = std::env::temp_dir().join("MiamiViceXess");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let result = unpack(runtime_dir, &tmp.join("xess.zip"), url, sha256, version, job);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn unpack(runtime_dir: &str, zip: &Path, url: &str, sha256: Option<&str>, version: &str, job: &mut Job) -> Result<String, String> {
    job.fetch(url, zip, 0)?;
    if let Some(expected) = sha256 {
        job.verify(zip, expected)?;
    }
    let dest = dir(runtime_dir);
    std::fs::create_dir_all(&dest).map_err(|e| format!("Creating {}: {e}", dest.display()))?;
    job.check()?;
    job.stage(Stage::Extract, format!("{} files", FILES.len()));
    let q = |p: &Path| p.display().to_string().replace('\'', "''");
    let pairs = FILES.iter().map(|(e, f)| format!("'{e}|{f}'")).collect::<Vec<_>>().join(",");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; $z = [IO.Compression.ZipFile]::OpenRead('{}'); try {{ foreach ($p in @({pairs})) {{ $n, $f = $p -split '\\|', 2; $e = $z.GetEntry($n); if (-not $e) {{ exit 5 }}; [IO.Compression.ZipFileExtensions]::ExtractToFile($e, (Join-Path '{}' $f), $true) }} }} finally {{ $z.Dispose() }}; exit 0",
        q(zip),
        q(&dest)
    );
    let status = quiet(Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]))
        .status()
        .map_err(|e| format!("Unpacking the XeSS SDK: {e}"))?;
    job.stage(Stage::Install, "checking files");
    match status.code() {
        Some(0) if installed(runtime_dir) => Ok(format!("Intel XeSS SDK {version} installed in {}: XeSS upscaler and frame generation.", dest.display())),
        Some(5) => Err("The XeSS SDK does not hold the files expected; nothing was installed.".to_owned()),
        _ => Err("Unpacking the XeSS SDK failed (close the game first).".to_owned()),
    }
}

/// Downloads, checks and unpacks the SDK on a thread of its own.
pub fn spawn_fetch(runtime_dir: String, worker: Arc<Mutex<WorkerState>>) {
    let label = format!("Intel XeSS SDK {RELEASE}");
    if !crate::download::claim_worker(&worker, &label) {
        return;
    }
    std::thread::spawn(move || {
        let mut job = crate::download::worker_job(&label, &worker);
        let r = install(&runtime_dir, &mut job);
        let msg = match job.finish(r) {
            Ok(m) | Err(m) => m,
        };
        crate::download::release_worker(&worker, "xess", &msg);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sdk_is_pinned_and_its_upscaler_and_frame_generation_are_kept() {
        assert!(URL.starts_with("https://github.com/intel/xess/releases/download/") && URL.contains(RELEASE));
        assert!(SHA256.len() == 64 && SHA256.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(FILES.iter().all(|(e, f)| !e.contains("..") && !f.contains(['/', '\\'])));
        assert!(FILES.iter().any(|(e, f)| *e == "bin/libxess.dll" && *f == "libxess.dll"));
        let rt = std::env::temp_dir().join(format!("mivc-xess-{}", std::process::id()));
        let rt_s = rt.display().to_string();
        let _ = std::fs::remove_dir_all(&rt);
        assert!(!installed(&rt_s));
        std::fs::create_dir_all(dir(&rt_s)).unwrap();
        for (_, f) in &FILES[..2] {
            std::fs::write(dir(&rt_s).join(f), b"x").unwrap();
        }
        assert!(installed(&rt_s));
        assert!(!upscaler_installed(&rt_s));
        std::fs::write(dir(&rt_s).join("libxess.dll"), b"x").unwrap();
        assert!(upscaler_installed(&rt_s));
        remove(&rt_s).unwrap();
        assert!(!installed(&rt_s));
        let _ = std::fs::remove_dir_all(&rt);
    }
}
