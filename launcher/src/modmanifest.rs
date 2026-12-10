//! File checks for the Mod Manager's installs and the updater's downloads:
//! a file's SHA-256 and a Windows Defender scan of it.

use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02X}")).collect())
}

fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let _ = cmd;
}

/// Scans `path` with Windows Defender. A threat is an error; a scan that could
/// not run says so and is not one.
pub fn defender_scan(path: &Path) -> Result<String, String> {
    let exe = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join(r"Windows Defender\MpCmdRun.exe");
    if !exe.is_file() {
        return Ok("not scanned: Windows Defender's scanner was not found".into());
    }
    let win = path.to_string_lossy().replace('/', "\\");
    let mut cmd = Command::new(&exe);
    cmd.args(["-Scan", "-ScanType", "3", "-File"]).arg(&win).arg("-DisableRemediation");
    quiet(&mut cmd);
    let out = cmd.output().map_err(|e| format!("Running Windows Defender: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
    if text.contains("found no threats") {
        Ok("Windows Defender: no threats".into())
    } else if text.contains("threat") {
        Err(format!("Windows Defender found a threat in {}. Nothing was installed.", path.display()))
    } else {
        Ok(format!("not scanned: Windows Defender exited with {}", out.status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_of_a_file() {
        let dir = std::env::temp_dir().join(format!("mivc-modsha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("abc.txt"), b"abc").unwrap();
        assert_eq!(
            sha256_file(&dir.join("abc.txt")).unwrap(),
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
