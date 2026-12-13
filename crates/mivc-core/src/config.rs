//! Where the user's files live: each from its environment variable, else
//! the default.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::policy::ensure_outside_repo;

#[derive(Debug, Default, Clone)]
pub struct Config {
    /// The user's dump of the title (`MIVC_GAME_DIR`).
    pub game_dir: Option<PathBuf>,
    /// Root for all derived data (`MIVC_CACHE_DIR`). Always outside the
    /// repository.
    pub cache_dir: PathBuf,
    /// What titles write and must keep, persistent local storage
    /// (`MIVC_DATA_DIR`). Never inside the cache, which may be deleted at
    /// any time.
    pub data_dir: PathBuf,
}

impl Config {
    /// Loads configuration from the environment.
    pub fn load() -> Result<Self> {
        let env_path = |k: &str| crate::env_os(k).and_then(|v| env_path_value(&v));
        let cache_dir = env_path("MIVC_CACHE_DIR").map_or_else(|| default_dir("cache"), Ok)?;
        let data_dir = env_path("MIVC_DATA_DIR").map_or_else(|| default_dir("data"), Ok)?;
        Ok(Config { game_dir: env_path("MIVC_GAME_DIR"), cache_dir, data_dir })
    }

    /// Returns `<cache>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn cache_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.cache_dir, sub)
    }

    /// Returns `<data>/<sub>`, creating it, after checking that it is outside the source tree.
    pub fn data_subdir(&self, sub: &str) -> Result<PathBuf> {
        subdir(&self.data_dir, sub)
    }
}

fn subdir(root: &Path, sub: &str) -> Result<PathBuf> {
    let dir = root.join(sub);
    ensure_outside_repo(&dir)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// Source that requested a custom pipeline cache folder outside `<cache>/pipelines`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PipelinesFrom {
    Env,
    Settings,
}

// --- Client Preflight Overlay Env ---

/// Returns whether the in-game preflight warning overlay is enabled (`MIVC_PREFLIGHT_OVERLAY`).
/// Enabled by default; `"0"`, `"off"`, `"false"`, or `"hidden"` suppress it.
pub fn preflight_overlay_enabled() -> bool {
    preflight_overlay_from_env(crate::env("MIVC_PREFLIGHT_OVERLAY").ok().as_deref())
}

/// Evaluates `MIVC_PREFLIGHT_OVERLAY` text into an enabled flag.
pub fn preflight_overlay_from_env(raw: Option<&str>) -> bool {
    let Some(val) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return true;
    };
    !matches!(
        val.to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "no" | "hidden"
    )
}

/// Resolves pipeline cache override directory from `MIVC_PIPELINE_CACHE_DIR` or settings file.
pub fn pipelines_override(env: Option<&OsStr>, setting: Option<&str>) -> Option<(PathBuf, PipelinesFrom)> {
    if let Some(dir) = env.filter(|v| !v.is_empty()) {
        return Some((PathBuf::from(dir), PipelinesFrom::Env));
    }
    let dir = setting
        .map(unquoted)
        .filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("default"))?;
    Some((PathBuf::from(dir), PipelinesFrom::Settings))
}

fn unquoted(value: &str) -> &str {
    value.trim().trim_matches('"').trim()
}

/// An environment value as a path: surrounding spaces and quotes go, as cmd
/// keeps them (`set MIVC_CACHE_DIR="D:\my cache"`); a value that is not
/// Unicode is taken as it is. Empty after that, as unset.
fn env_path_value(v: &OsStr) -> Option<PathBuf> {
    let v = v.to_str().map_or(v, |s| OsStr::new(unquoted(s)));
    if v.is_empty() { None } else { Some(PathBuf::from(v)) }
}

/// Creates and validates an absolute cache directory located outside the source tree.
pub fn cache_dir_at(dir: &Path) -> Result<PathBuf> {
    let dir = std::path::absolute(dir).with_context(|| format!("resolving {}", dir.display()))?;
    ensure_outside_repo(&dir)?;
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    Ok(dir)
}

/// `%LOCALAPPDATA%/miamivice/<name>` (preserving existing `larp/<name>` if present).
fn default_dir(name: &str) -> Result<PathBuf> {
    let base = default_base(
        std::env::var_os("LOCALAPPDATA").as_deref(),
        std::env::var_os("XDG_CACHE_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
    .context("cannot determine a user directory; set MIVC_CACHE_DIR and MIVC_DATA_DIR")?;
    let legacy = base.join("larp").join(name);
    if legacy.exists() {
        return Ok(legacy);
    }
    Ok(base.join("miamivice").join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(v: &str) -> Option<&OsStr> {
        Some(OsStr::new(v))
    }

    #[test]
    fn neither_asks_for_no_pipelines_folder() {
        assert_eq!(pipelines_override(None, None), None);
    }

    #[test]
    fn the_environment_names_the_pipelines_folder() {
        assert_eq!(
            pipelines_override(env(r"D:\pso"), None),
            Some((PathBuf::from(r"D:\pso"), PipelinesFrom::Env))
        );
    }

    #[test]
    fn the_settings_file_names_the_pipelines_folder() {
        assert_eq!(
            pipelines_override(None, Some(r"E:\miamivice\pipelines")),
            Some((PathBuf::from(r"E:\miamivice\pipelines"), PipelinesFrom::Settings))
        );
    }

    #[test]
    fn the_environment_wins_over_the_settings_file() {
        assert_eq!(
            pipelines_override(env(r"D:\pso"), Some(r"E:\miamivice\pipelines")),
            Some((PathBuf::from(r"D:\pso"), PipelinesFrom::Env))
        );
    }

    #[test]
    fn an_empty_environment_value_is_as_unset() {
        assert_eq!(pipelines_override(env(""), None), None);
        assert_eq!(
            pipelines_override(env(""), Some(r"E:\miamivice\pipelines")),
            Some((PathBuf::from(r"E:\miamivice\pipelines"), PipelinesFrom::Settings))
        );
    }

    #[test]
    fn default_or_nothing_in_the_settings_file_is_as_unset() {
        for nothing in ["", "   ", "default", "Default", " default ", "\"\""] {
            assert_eq!(pipelines_override(None, Some(nothing)), None, "{nothing:?}");
        }
        assert_eq!(
            pipelines_override(env(r"D:\pso"), Some("default")),
            Some((PathBuf::from(r"D:\pso"), PipelinesFrom::Env))
        );
    }

    #[test]
    fn the_settings_file_value_is_trimmed_and_unquoted() {
        assert_eq!(
            pipelines_override(None, Some("  \"E:\\my cache\\pipelines\" ")),
            Some((PathBuf::from(r"E:\my cache\pipelines"), PipelinesFrom::Settings))
        );
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mivc-core-config-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_cache_folder_elsewhere_is_created_and_absolute() {
        let root = scratch("made");
        let made = cache_dir_at(&root.join("a").join("pipelines")).expect("a folder under the temporary folder");
        assert!(made.is_absolute());
        assert!(made.is_dir());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_cache_folder_that_cannot_be_made_is_refused() {
        let root = scratch("refused");
        std::fs::create_dir_all(&root).expect("the scratch folder");
        let file = root.join("a-file");
        std::fs::write(&file, b"").expect("the scratch file");
        assert!(cache_dir_at(&file.join("pipelines")).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_plain_environment_value_is_taken_as_it_is() {
        assert_eq!(env_path_value(OsStr::new(r"D:\pso")), Some(PathBuf::from(r"D:\pso")));
    }

    #[test]
    fn an_environment_path_value_is_trimmed_and_unquoted() {
        assert_eq!(
            env_path_value(OsStr::new("\"D:\\my pso\"")),
            Some(PathBuf::from(r"D:\my pso"))
        );
        assert_eq!(env_path_value(OsStr::new("\"\"")), None);
    }

    #[test]
    fn a_cache_folder_inside_the_source_tree_is_refused() {
        let inside = Path::new(env!("CARGO_MANIFEST_DIR")).join("pipelines-never-made");
        assert!(cache_dir_at(&inside).is_err());
        assert!(!inside.exists());
    }

    #[test]
    fn preflight_overlay_env_defaults_on_and_honors_disable_tokens() {
        assert!(preflight_overlay_from_env(None));
        assert!(preflight_overlay_from_env(Some("")));
        assert!(preflight_overlay_from_env(Some("1")));
        assert!(preflight_overlay_from_env(Some("on")));
        assert!(preflight_overlay_from_env(Some("true")));
        for off in ["0", "off", "OFF", "false", "no", "hidden", "  0  "] {
            assert!(!preflight_overlay_from_env(Some(off)), "{off:?}");
        }
    }
}

/// The folder [`default_dir`] is under: `LOCALAPPDATA`, else
/// `XDG_CACHE_HOME`, else `.cache` in `HOME`. A value that is empty or not
/// absolute is as unset, so the folders are never made relative to the
/// folder the runtime was started in.
fn default_base(
    local: Option<&std::ffi::OsStr>,
    xdg: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let absolute = |v: Option<&std::ffi::OsStr>| v.map(PathBuf::from).filter(|p| p.is_absolute());
    absolute(local)
        .or_else(|| absolute(xdg))
        .or_else(|| absolute(home).map(|h| h.join(".cache")))
}

#[cfg(all(test, windows))]
mod base_tests {
    use super::default_base;
    use std::ffi::OsStr;
    use std::path::PathBuf;

    #[test]
    fn an_empty_or_relative_base_folder_is_as_unset() {
        let s = |v: &'static str| Some(OsStr::new(v));
        let home = s("C:\\Users\\u");
        let cache = Some(PathBuf::from("C:\\Users\\u\\.cache"));
        assert_eq!(default_base(s(""), None, home), cache);
        assert_eq!(default_base(s(""), s(""), home), cache);
        assert_eq!(default_base(s("AppData\\Local"), s("cache"), home), cache);
        assert_eq!(
            default_base(s("C:\\Users\\u\\AppData\\Local"), None, home),
            Some(PathBuf::from("C:\\Users\\u\\AppData\\Local"))
        );
        assert_eq!(default_base(s(""), s("relative"), s("")), None);
    }
}
