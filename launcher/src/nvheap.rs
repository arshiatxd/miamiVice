//! NVIDIA shader heap check for the launcher.
//!
//! Reads the driver profile through `MiamiViceRuntime.exe nv-profile` (hidden,
//! in the background) and, when asked, raises the heap to 2048 MiB by running
//! `MiamiViceRuntime.exe nv-profile --mb 2048` as Administrator. The driver's
//! default 512 MiB heap can end long sessions in a `0x887A0005` device lost
//! crash.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    #[cfg(not(windows))]
    let _ = cmd;
}

/// The heap size the fix sets, in MiB.
pub const FIX_MB: u32 = 2048;
/// The runtime's driver profile under its old name. The NVIDIA app names
/// recordings after the profile, so the fix renames it to MiamiVice.
pub const OLD_PROFILES: [&str; 1] = ["Larp (shader heap)"];

/// The smallest heap the launcher does not warn about, in MiB (`NVIDIA_SHADER_HEAP_MIN_MB`).
pub const HEAP_MIN_MB: u32 = 2048;
/// Contract alias matching the runtime preflight threshold.
pub const NVIDIA_SHADER_HEAP_MIN_MB: u32 = HEAP_MIN_MB;

/// What the launcher knows about the NVIDIA shader heap.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum HeapStatus {
    /// Not read yet.
    #[default]
    Unchecked,
    /// Being read.
    Checking,
    /// No NVIDIA driver profiles to read (no NVIDIA driver, or no runtime).
    Unavailable,
    /// The driver's default 512 MiB.
    Default,
    /// Set by a driver profile, in MiB.
    Set(u32),
    /// Set, in MiB, by our profile under an old name ([`OLD_PROFILES`]).
    OldName(u32),
    /// The Administrator fix is running.
    Fixing,
    /// The fix did not take; the reason.
    Failed(String),
}

impl HeapStatus {
    /// Whether the launcher should offer the fix.
    pub fn needs_fix(&self) -> bool {
        match self {
            Self::Default => true,
            Self::Set(mb) => *mb < HEAP_MIN_MB,
            Self::OldName(_) => true,
            _ => false,
        }
    }
}

pub type SharedHeap = Arc<Mutex<HeapStatus>>;

fn store(state: &SharedHeap, status: HeapStatus) {
    *state.lock().unwrap_or_else(|e| e.into_inner()) = status;
}

/// Reads the heap for `exe` from the output of `nv-profile` (status mode):
/// `<exe>: profile "<name>", shader heap 2048 MiB (0x80000000)` or
/// `<exe>: in no profile, shader heap not set (the driver's 512 MiB)`.
pub fn parse_status(stdout: &str, exe: &str) -> Option<HeapStatus> {
    stdout.lines().find_map(|line| {
        let (name, rest) = line.trim().split_once(": ")?;
        if !name.trim().eq_ignore_ascii_case(exe) {
            return None;
        }
        if rest.contains("not set") {
            return Some(HeapStatus::Default);
        }
        let (_, after) = rest.rsplit_once("shader heap ")?;
        let mb: u32 = after.split_whitespace().next()?.parse().ok()?;
        let profile = rest.strip_prefix("profile \"").and_then(|r| r.split_once('"')).map(|(n, _)| n);
        if profile.is_some_and(|n| OLD_PROFILES.iter().any(|o| o.eq_ignore_ascii_case(n))) {
            return Some(HeapStatus::OldName(mb));
        }
        Some(HeapStatus::Set(mb))
    })
}

/// Reads the heap the driver gives `runtime` (blocking; a second or two).
pub fn check(runtime: &Path) -> HeapStatus {
    let Some(exe) = runtime.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return HeapStatus::Unavailable;
    };
    if !runtime.is_file() {
        return HeapStatus::Unavailable;
    }
    let mut cmd = Command::new(runtime);
    cmd.arg("nv-profile");
    if let Some(dir) = runtime.parent() {
        cmd.current_dir(dir);
    }
    hide_window(&mut cmd);
    match cmd.output() {
        Ok(out) if out.status.success() => {
            parse_status(&String::from_utf8_lossy(&out.stdout), &exe).unwrap_or(HeapStatus::Unavailable)
        }
        _ => HeapStatus::Unavailable,
    }
}

/// The PowerShell that runs `nv-profile --mb <mb>` as Administrator, waits for
/// it and exits with its code.
pub fn elevate_script(runtime: &Path, mb: u32) -> String {
    let quote = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let dir = runtime.parent().map(quote).unwrap_or_default();
    format!(
        "$p = Start-Process -FilePath '{}' -ArgumentList 'nv-profile','--mb','{mb}' -WorkingDirectory '{dir}' \
         -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; \
         if ($null -ne $p.ExitCode) {{ exit $p.ExitCode }}; exit 0",
        quote(runtime)
    )
}

fn run_elevated(runtime: &Path, mb: u32) -> Result<(), String> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"]);
    cmd.arg(elevate_script(runtime, mb));
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| format!("could not start PowerShell: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    if err.contains("canceled by the user") || err.contains("cancelled by the user") {
        return Err("the Administrator prompt was declined".into());
    }
    let first = err.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    Err(if first.is_empty() {
        format!("nv-profile exited with code {}", out.status.code().unwrap_or(-1))
    } else {
        first.to_owned()
    })
}

/// Reads the heap in the background into `state`.
pub fn spawn_check(runtime: PathBuf, state: SharedHeap) {
    store(&state, HeapStatus::Checking);
    std::thread::spawn(move || {
        let status = check(&runtime);
        store(&state, status);
    });
}

/// Runs the Administrator fix in the background, then reads the heap again.
pub fn spawn_fix(runtime: PathBuf, state: SharedHeap) {
    {
        let mut now = state.lock().unwrap_or_else(|e| e.into_inner());
        if *now == HeapStatus::Fixing {
            return;
        }
        *now = HeapStatus::Fixing;
    }
    std::thread::spawn(move || {
        let ran = run_elevated(&runtime, FIX_MB);
        let status = match check(&runtime) {
            HeapStatus::Set(mb) if mb >= HEAP_MIN_MB => HeapStatus::Set(mb),
            HeapStatus::OldName(_) => HeapStatus::Failed("the driver profile is still named \"Larp (shader heap)\"".into()),
            _ => HeapStatus::Failed(
                ran.err().unwrap_or_else(|| "the driver still reports the 512 MiB default".into()),
            ),
        };
        store(&state, status);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = "MiamiViceRuntime.exe";

    #[test]
    fn default_heap_is_read_and_needs_the_fix() {
        let out = "MiamiViceRuntime.exe: in no profile, shader heap not set (the driver's 512 MiB)\r\n\
                   victory.exe: in no profile, shader heap not set (the driver's 512 MiB)\r\n";
        let status = parse_status(out, EXE).unwrap();
        assert_eq!(status, HeapStatus::Default);
        assert!(status.needs_fix());
    }

    #[test]
    fn the_old_profile_name_asks_for_the_rename() {
        let out = "MiamiViceRuntime.exe: profile \"Larp (shader heap)\", shader heap 2048 MiB (0x80000000)\n";
        let status = parse_status(out, EXE).unwrap();
        assert_eq!(status, HeapStatus::OldName(2048));
        assert!(status.needs_fix());
    }

    #[test]
    fn profile_heap_is_read_in_mib() {
        let out = "OtherGame.exe: in no profile, shader heap not set (the driver's 512 MiB)\n\
                   MiamiViceRuntime.exe: profile \"MiamiVice\", shader heap 2048 MiB (0x80000000)\n";
        let status = parse_status(out, EXE).unwrap();
        assert_eq!(status, HeapStatus::Set(2048));
        assert!(!status.needs_fix());
        assert_eq!(parse_status(out, "miamiviceruntime.exe"), Some(HeapStatus::Set(2048)));
    }

    #[test]
    fn profile_without_the_setting_counts_as_default() {
        let out = "MiamiViceRuntime.exe: profile \"Some Game\", shader heap not set (the driver's 512 MiB)";
        assert_eq!(parse_status(out, EXE), Some(HeapStatus::Default));
    }

    #[test]
    fn small_profile_heap_needs_the_fix_and_other_states_do_not() {
        assert!(HeapStatus::Set(512).needs_fix());
        assert!(HeapStatus::Set(1024).needs_fix());
        assert!(!HeapStatus::Set(2048).needs_fix());
        for s in [HeapStatus::Unchecked, HeapStatus::Checking, HeapStatus::Unavailable, HeapStatus::Fixing, HeapStatus::Failed("x".into())] {
            assert!(!s.needs_fix(), "{s:?}");
        }
    }

    #[test]
    fn output_without_the_runtime_line_reads_nothing() {
        assert_eq!(parse_status("OtherGame.exe: in no profile, shader heap not set", EXE), None);
        assert_eq!(parse_status("", EXE), None);
    }

    #[test]
    fn elevate_script_quotes_paths_and_waits() {
        let script = elevate_script(Path::new("D:/Games/Bob's/MiamiViceRuntime.exe"), 2048);
        assert!(script.contains("-FilePath 'D:/Games/Bob''s/MiamiViceRuntime.exe'"), "{script}");
        assert!(script.contains("-WorkingDirectory 'D:/Games/Bob''s'"), "{script}");
        assert!(script.contains("'nv-profile','--mb','2048'"), "{script}");
        assert!(script.contains("-Verb RunAs") && script.contains("-Wait"), "{script}");
    }
}
