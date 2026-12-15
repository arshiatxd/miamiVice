// SPDX-License-Identifier: GPL-3.0-or-later
//! ScriptHook VI (modpapi/scripthook-vi, GPL-3.0-or-later) started by the

use std::path::{Path, PathBuf};

/// The title build ScriptHook VI's native table is for (1.0.2.1).
pub const SUPPORTED_TIMESTAMP: u32 = 1_794_606_036;
/// The core's names: the hosted core, or the release's ScriptHookVI.dll.
const CORES: [&str; 2] = ["shvi_core.dll", "ScriptHookVI.dll"];

/// `MIVC_SCRIPTHOOK_DIR`, else `scripthook` beside the runtime.
fn root(exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = mivc_core::env_os("MIVC_SCRIPTHOOK_DIR").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    Some(exe?.parent()?.join("scripthook"))
}

/// The core in `shvi`, the first of [`CORES`] there.
fn core_in(shvi: &Path) -> Option<PathBuf> {
    CORES.iter().map(|n| shvi.join(n)).find(|p| p.is_file())
}

/// The folder and the core, both canonical, with the folder outside the game folder.
fn paths(game: &Path, root: &Path) -> Result<(PathBuf, PathBuf), String> {
    let game = game.canonicalize().map_err(|e| format!("the game folder: {e}"))?;
    let root = root.canonicalize().map_err(|e| format!("{}: {e}", root.display()))?;
    if root.starts_with(&game) {
        return Err("its folder must be outside the game folder".into());
    }
    let shvi = root.join("shvi").canonicalize().map_err(|e| format!("{}\\shvi: {e}", root.display()))?;
    let dll = core_in(&shvi).ok_or_else(|| format!("no ScriptHookVI.dll in {}", shvi.display()))?;
    let dll = dll.canonicalize().map_err(|e| e.to_string())?;
    if !shvi.starts_with(&root) || !dll.starts_with(&shvi) {
        return Err("its files must be inside its folder".into());
    }
    Ok((root, dll))
}

fn enabled() -> bool {
    if let Ok(v) = mivc_core::env("MIVC_SCRIPTHOOK") {
        let t = v.trim();
        if matches!(t, "0" | "off" | "false") {
            return false;
        }
        if matches!(t, "1" | "on" | "true") {
            return true;
        }
    }
    let coop_wanted = mivc_core::env("MIVC_COOP_MODE")
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "host" | "join" | "client"));
    let exe = std::env::current_exe().ok();
    let coop_asi_present = root(exe.as_deref())
        .is_some_and(|r| r.join("shvi").join("plugins").join("mivc_coop.asi").is_file());
    coop_wanted || coop_asi_present
}

#[cfg(windows)]
mod host {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const DLL_LOAD_DIR_AND_DEFAULT_DIRS: u32 = 0x1100;

    #[repr(C)]
    pub struct TitleInfo {
        pub struct_size: u32,
        pub version: u32,
        pub image_base: *mut c_void,
        pub image_size: u64,
        pub exe_path: *const u16,
    }

    const _: () = assert!(std::mem::size_of::<TitleInfo>() == 32);
    type HostedStart = unsafe extern "C" fn(*const TitleInfo) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(path: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    /// Loads the core and calls its hosted start; the result code, or why not.
    pub fn start(root: &Path, dll: &Path, base: usize, size: u64) -> Result<i32, String> {
        // SAFETY: an absolute NUL-terminated path; valid loader arguments.
        let module = unsafe { LoadLibraryExW(wide(dll).as_ptr(), std::ptr::null_mut(), DLL_LOAD_DIR_AND_DEFAULT_DIRS) };
        if module.is_null() {
            return Err(format!("the core did not load: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: a live module and a C string.
        let entry = unsafe { GetProcAddress(module, c"victory_on_title_mapped".as_ptr().cast()) };
        if entry.is_null() {
            // SAFETY: nothing of it was called; our reference.
            unsafe { FreeLibrary(module) };
            return Err("the core has no hosted start".into());
        }
        // The title path the core reads its shvi folder from; kept for the process.
        let path = Box::leak(wide(&root.join("game_scarlett_master.exe")).into_boxed_slice());
        let info = TitleInfo {
            struct_size: std::mem::size_of::<TitleInfo>() as u32,
            version: 1,
            image_base: base as *mut c_void,
            image_size: size,
            exe_path: path.as_ptr(),
        };
        // SAFETY: the export has the published hosted ABI; the image stays mapped and
        // the DLL stays loaded (it may have started a thread or set callbacks).
        Ok(unsafe { std::mem::transmute::<*mut c_void, HostedStart>(entry)(&info) })
    }
}

/// Starts ScriptHook VI when asked; nothing is read from disk otherwise.
#[cfg(windows)]
pub fn start(title_dir: &Path, base: usize, size: u64, timestamp: u32) {
    if !enabled() {
        return;
    }
    let say = |msg: String| {
        tracing::warn!("mivc: ScriptHook VI not started: {msg}");
        eprintln!("ScriptHook VI not started: {msg}.");
    };
    if timestamp != SUPPORTED_TIMESTAMP {
        return say(format!("the title build ({timestamp}) is not 1.0.2.1"));
    }
    let exe = std::env::current_exe().ok();
    let Some(root) = root(exe.as_deref()) else {
        return say("no folder for it".into());
    };
    let (root, dll) = match paths(title_dir, &root) {
        Ok(p) => p,
        Err(e) => return say(e),
    };
    match host::start(&root, &dll, base, size) {
        Ok(0) => {
            mivc_hle::settings::record_loaded_mod("ScriptHookVI");
            tracing::info!(path = %dll.display(), "mivc: ScriptHook VI started (its log: scripthook\\shvi\\shvi.log)");
            eprintln!("ScriptHook VI started ({}).", dll.display());
        }
        Ok(code) => say(format!("its core answered {code}")),
        Err(e) => say(e),
    }
}

#[cfg(not(windows))]
pub fn start(_title_dir: &Path, _base: usize, _size: u64, _timestamp: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mivc-shvi-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_core_is_found_in_its_folder_outside_the_game() {
        let base = tmp("ok");
        let game = base.join("game");
        let root = base.join("MiamiVice").join("scripthook");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(root.join("shvi")).unwrap();
        assert!(paths(&game, &root).unwrap_err().contains("no ScriptHookVI.dll"));
        std::fs::write(root.join("shvi").join("ScriptHookVI.dll"), b"x").unwrap();
        let (r, dll) = paths(&game, &root).unwrap();
        assert!(dll.ends_with("ScriptHookVI.dll") && dll.starts_with(&r));
        std::fs::write(root.join("shvi").join("shvi_core.dll"), b"x").unwrap();
        assert!(paths(&game, &root).unwrap().1.ends_with("shvi_core.dll"));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_inside_the_game_folder_is_refused() {
        let game = tmp("in");
        let root = game.join("scripthook");
        std::fs::create_dir_all(root.join("shvi")).unwrap();
        std::fs::write(root.join("shvi").join("ScriptHookVI.dll"), b"x").unwrap();
        assert!(paths(&game, &root).unwrap_err().contains("outside the game folder"));
        let _ = std::fs::remove_dir_all(&game);
    }

    #[test]
    fn the_default_folder_is_beside_the_runtime() {
        if mivc_core::env_os("MIVC_SCRIPTHOOK_DIR").is_some() {
            return;
        }
        let exe = Path::new(r"F:\MiamiVice\MiamiViceRuntime.exe");
        assert_eq!(root(Some(exe)), Some(PathBuf::from(r"F:\MiamiVice\scripthook")));
        assert_eq!(root(None), None);
    }
}
