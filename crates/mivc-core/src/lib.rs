//! Shared plumbing for every MiamiVice crate and tool.
//!
//! * [`config`]: where the user's files live (never inside the repository).
//! * [`policy`]: the runtime half of rule #1, refusing to write
//!   game-derived data into the source tree.
//! * [`logging`]: one tracing setup for all binaries.

pub mod config;
pub mod i18n;
pub mod logging;
pub mod pad;
pub mod policy;

pub use config::Config;
pub use policy::{PolicyError, ensure_outside_repo};

/// Native ultrawide output selected and verified by the runner before GPU startup.
pub static NATIVE_OUTPUT: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();

// --- Environment Fallback Helpers ---
/// Strips any known runtime prefix (`MIVC_`, `MIAMIVICE_`, `LARP_`, `VICTORY_`).
fn env_suffix(name: &str) -> &str {
    for prefix in ["MIVC_", "MIAMIVICE_", "LARP_", "VICTORY_"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return rest;
        }
    }
    name
}

/// Reads a runtime environment variable checking `MIVC_`, `MIAMIVICE_`, `LARP_`, and `VICTORY_` prefixes.
pub fn env(name: &str) -> Result<String, std::env::VarError> {
    let suffix = env_suffix(name);
    for prefix in ["MIVC_", "MIAMIVICE_", "LARP_", "VICTORY_"] {
        if let Ok(val) = std::env::var(format!("{prefix}{suffix}")) {
            return Ok(val);
        }
    }
    std::env::var(name)
}

/// Reads an OS environment string checking `MIVC_`, `MIAMIVICE_`, `LARP_`, and `VICTORY_` prefixes.
pub fn env_os(name: &str) -> Option<std::ffi::OsString> {
    let suffix = env_suffix(name);
    for prefix in ["MIVC_", "MIAMIVICE_", "LARP_", "VICTORY_"] {
        if let Some(val) = std::env::var_os(format!("{prefix}{suffix}")) {
            return Some(val);
        }
    }
    std::env::var_os(name)
}

/// Writes a line to stdout without panicking if the pipe is closed (e.g. `os error 232`).
#[macro_export]
macro_rules! safe_println {
    () => {{
        let mut out = std::io::stdout().lock();
        let _ = std::io::Write::write_all(&mut out, b"\n");
    }};
    ($($arg:tt)*) => {{
        let mut out = std::io::stdout().lock();
        let _ = std::io::Write::write_fmt(&mut out, format_args!("{}\n", format_args!($($arg)*)));
    }};
}

/// Writes a line to stderr without panicking if the pipe is closed (e.g. `os error 232`).
#[macro_export]
macro_rules! safe_eprintln {
    () => {{
        let mut err = std::io::stderr().lock();
        let _ = std::io::Write::write_all(&mut err, b"\n");
    }};
    ($($arg:tt)*) => {{
        let mut err = std::io::stderr().lock();
        let _ = std::io::Write::write_fmt(&mut err, format_args!("{}\n", format_args!($($arg)*)));
    }};
}

#[cfg(test)]
mod safe_print_tests {
    #[test]
    fn safe_print_macros_handle_empty_and_formatted_args() {
        crate::safe_println!();
        crate::safe_println!("test safe_println {}", 42);
        crate::safe_eprintln!();
        crate::safe_eprintln!("test safe_eprintln {}", "ok");
    }
}
