//! Shared plumbing for every larp crate and tool.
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
