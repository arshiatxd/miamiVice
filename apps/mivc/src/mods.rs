//! Native mod DLL/ASI loader and MFG Unlocker loader for `MiamiVice`.
//!
//! - `MIVC_MFG_UNLOCKER=1` (or `true`/`on`) or `MIVC_MFG_UNLOCKER_DLL=<path>`: enables the
//!   built-in native MFG unlocker (`2x`–`6x` on RTX 40 Ada / RTX 50 Blackwell) and also loads
//!   an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) before the D3D12 device or
//!   Streamline initializes when present (picking Streamline automatically if external proxy +
//!   Streamline files exist on RTX 30/20-series GPUs via `fg_choice`).
//! - Built-in `mods\` loader: loads every `.dll` / `.asi` in `<install-root>\mods`, `<exe-dir>\mods`,
//!   and `%LOCALAPPDATA%\miamivice\mods` (deduplicated by filename). Set `MIVC_NO_MODS=1` to disable.
//! - A `winmm.dll` proxy beside `MiamiViceRuntime.exe`: `winmm.dll` is delay-loaded (`build.rs`), so it is
//!   loaded here, first, by its full path, instead of while Windows starts the process (the
//!   log and the run summary say which `winmm.dll` was loaded and from where).
//! - `MIVC_HOST_NAME=<file name>` (`host_name`): the main module goes by that name while all of
//!   the above load, for mods that only start in a host program they know.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Non-system `winmm.dll` proxy loaded beside `MiamiViceRuntime.exe` by [`load_winmm`].
static WINMM_PROXY: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
fn load_library(path: &Path) -> Result<(), u32> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated UTF-16 path.
    let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
    if handle.is_null() {
        Err(unsafe { GetLastError() })
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn load_library(_path: &Path) -> Result<(), u32> {
    Err(0)
}

/// Whether an external MFG Unlocker DLL was loaded.
#[allow(dead_code)]
pub fn mfg_loaded() -> bool {
    mivc_hle::mfg::external_loaded()
}

/// Whether MFG Unlocker is asked for (`MIVC_MFG_UNLOCKER=1`/`true`/`on` or `MIVC_MFG_UNLOCKER_DLL`).
fn mfg_asked() -> bool {
    mivc_core::env_os("MIVC_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) || mivc_hle::mfg::enabled()
}

/// Where an external MFG Unlocker DLL (`winmm.dll` or `MFGUnlocker.dll`) is looked for.
fn mfg_candidates() -> Vec<PathBuf> {
    if let Some(explicit) = mivc_core::env_os("MIVC_MFG_UNLOCKER_DLL")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return vec![explicit];
    }
    let mut dirs = Vec::new();
    let mut bin_winmm = None;
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            dirs.push(bin_dir.join("mfg"));
            if let Some(root) = bin_dir.parent() {
                dirs.push(root.join("mfg"));
            }
            bin_winmm = Some(bin_dir.join("winmm.dll"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("miamivice").join("mfg"));
        dirs.push(local.join("miamivice").join("mfg-unlocker"));
        dirs.push(local.join("miamivice").join("mfg"));
        dirs.push(local.join("miamivice").join("mfg-unlocker"));
        dirs.push(local.join("darner").join("mfg"));
        dirs.push(local.join("darner").join("mfg-unlocker"));
    }
    let mut candidates: Vec<PathBuf> = dirs
        .into_iter()
        .flat_map(|dir| [dir.join("winmm.dll"), dir.join("MFGUnlocker.dll")])
        .collect();
    if let Some(beside) = bin_winmm {
        candidates.push(beside);
    }
    candidates
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Missing {
    Streamline,
    Proxy,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FgChoice {
    streamline: bool,
    warn: Option<Missing>,
}

/// Picks the Streamline FG backend when MFG Unlocker and Streamline files are present.
fn fg_choice(unlocker: bool, backend_named: bool, streamline: bool, proxy: bool) -> FgChoice {
    let leave = |warn| FgChoice { streamline: false, warn };
    if !unlocker {
        return leave(None);
    }
    if backend_named {
        return leave((!proxy).then_some(Missing::Proxy));
    }
    match (streamline, proxy) {
        (true, true) => FgChoice { streamline: true, warn: None },
        (false, true) => leave(Some(Missing::Streamline)),
        (true, false) => leave(Some(Missing::Proxy)),
        (false, false) => leave(Some(Missing::Both)),
    }
}

fn folders(paths: &[PathBuf]) -> String {
    let shown: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    if shown.is_empty() { "no folder".to_owned() } else { shown.join(", ") }
}

fn fg_warning(missing: Missing, streamline: Option<&mivc_hle::slfg::MissingFile>, proxy: &[PathBuf]) -> String {
    let mut lines = Vec::new();
    if matches!(missing, Missing::Proxy | Missing::Both) {
        lines.push(format!(
            "MFG Unlocker: its winmm.dll was not found (looked for: {}), so it is not loaded",
            folders(proxy)
        ));
        lines.push("put it in the mfg folder beside MiamiViceRuntime.exe, or set MIVC_MFG_UNLOCKER_DLL to the file".to_owned());
    }
    if matches!(missing, Missing::Streamline | Missing::Both) {
        let nowhere: &[PathBuf] = &[];
        let (file, searched) = streamline.map_or(("sl.interposer.dll", nowhere), |m| (m.file, m.searched.as_slice()));
        lines.push(format!(
            "MFG Unlocker: Streamline's {file} was not found (looked in: {}), so frame generation stays on the ngx \
             backend, where the unlocker refuses DLSS frame generation",
            folders(searched)
        ));
        lines.push(
            "put sl.interposer.dll, sl.common.dll, sl.dlss_g.dll, sl.reflex.dll and sl.pcl.dll in the streamline \
             folder beside MiamiViceRuntime.exe, or set MIVC_STREAMLINE_DIR to their folder"
                .to_owned(),
        );
    }
    lines.join("\n  ")
}

fn should_use_builtin_unlocker(has_dll: bool, explicit_dll: bool, arch: mivc_hle::mfg::Arch) -> bool {
    !has_dll && !explicit_dll && arch != mivc_hle::mfg::Arch::AmpereTuring
}

/// Loads MFG Unlocker before D3D12 / Streamline initialization and picks Streamline when available.
pub fn load_mfg() {
    if mivc_hle::mfg::sm86_loaded() {
        tracing::info!("mivc: MFG Unlocker not loaded: dlssg_sm86 runs DLSS frame generation on this RTX 20/30");
        return;
    }
    if !mfg_asked() {
        return;
    }
    let explicit_dll = mivc_core::env_os("MIVC_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty());
    let searched = mfg_candidates();
    let dll = searched.iter().find(|p| p.is_file()).cloned();
    let beside_proxy = (!explicit_dll).then(|| WINMM_PROXY.get().cloned()).flatten();
    let arch = mivc_hle::mfg::arch();
    if should_use_builtin_unlocker(dll.is_some() || beside_proxy.is_some(), explicit_dll, arch) {
        tracing::info!(
            ?arch,
            "MIVC_MFG_UNLOCKER=1: built-in native MFG unlocker active (no external mfg\\winmm.dll needed on RTX 40/50)"
        );
        return;
    }
    let backend_named = mivc_core::env_os("MIVC_FG_BACKEND").is_some_and(|v| !v.to_string_lossy().trim().is_empty());
    let streamline = mivc_hle::slfg::find_runtime();
    let has_proxy = dll.is_some() || beside_proxy.is_some();
    let choice = fg_choice(true, backend_named, streamline.is_ok(), has_proxy);
    if let Some(missing) = choice.warn {
        tracing::warn!("{}", fg_warning(missing, streamline.as_ref().err(), &searched));
    }
    let already_loaded_beside = beside_proxy.as_ref().is_some_and(|proxy| {
        dll.as_ref().is_none_or(|d| {
            d.to_string_lossy()
                .eq_ignore_ascii_case(&proxy.to_string_lossy())
        })
    });
    if already_loaded_beside
        && let Some(proxy) = beside_proxy
    {
        mivc_hle::mfg::set_external_loaded(true);
        if choice.streamline
            && let Ok(dir) = &streamline
        {
            mivc_hle::slfg::prefer();
            tracing::info!(
                streamline = %dir.display(),
                "frame generation: Streamline backend picked for MFG Unlocker (MIVC_FG_BACKEND is not set)"
            );
        }
        tracing::info!(
            path = %proxy.display(),
            "MFG Unlocker active via winmm.dll proxy already loaded beside MiamiViceRuntime.exe (Backspace opens its menu)"
        );
        eprintln!("MFG Unlocker active ({}). Backspace opens its menu.", proxy.display());
        warn_ampere_external_unlocker_dlss();
        return;
    }
    let Some(dll) = dll else { return };
    if streamline.is_err() && !backend_named {
        tracing::warn!(
            path = %dll.display(),
            "MFG Unlocker DLL not loaded because Streamline runtime is missing (avoids 0xBAD00001 on NGX)"
        );
        return;
    }
    match load_library(&dll) {
        Ok(()) => {
            mivc_hle::mfg::set_external_loaded(true);
            if choice.streamline
                && let Ok(dir) = &streamline
            {
                mivc_hle::slfg::prefer();
                tracing::info!(
                    streamline = %dir.display(),
                    "frame generation: Streamline backend picked for MFG Unlocker (MIVC_FG_BACKEND is not set)"
                );
            }
            tracing::info!(path = %dll.display(), "MFG Unlocker loaded (Backspace opens its menu)");
            eprintln!("MFG Unlocker loaded ({}). Backspace opens its menu.", dll.display());
            warn_ampere_external_unlocker_dlss();
        }
        Err(code) => {
            tracing::warn!(path = %dll.display(), error = code, "MFG Unlocker failed to load");
            eprintln!("MFG Unlocker did not load (Windows error {code}): running without it.");
        }
    }
}

/// A Smooth Motion mod (ItsAdeline's NVSmooth30, as dlss-unlocked ships it):
/// it makes the driver generate frames, which stacks badly with our own.
fn is_smooth_motion(stem: &str) -> bool {
    let s = stem.to_ascii_lowercase();
    s.contains("nvsmooth") || s.contains("smooth-motion") || s.contains("smooth_motion")
}

/// `MIVC_FRAME_GENERATION` asks for generated frames (unset, `off` or `0`: none).
fn frame_generation_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "off" | "0" | "none" | "1x"))
}

/// Where sdli1995's dlssg_sm86 is, from `MIVC_DLSSG_SM86` (the `MIVC_` and
/// other prefixes are accepted too): a folder, or `1`/`on` for
/// `mfg\dlssg_sm86` beside the runtime; unset, `0` or `off`: not loaded.
fn sm86_dir(value: Option<&str>, exe_dir: Option<&Path>) -> Option<PathBuf> {
    let v = value?.trim();
    match v.to_ascii_lowercase().as_str() {
        "" | "0" | "off" | "false" => None,
        "1" | "on" | "true" => exe_dir.map(|d| d.join("mfg").join("dlssg_sm86")),
        _ => Some(PathBuf::from(v)),
    }
}

/// The files the proxy needs beside it (it finds them from its own folder).
const SM86_FILES: [&str; 5] = [
    "version.dll",
    "dlssg_sm86.ini",
    r"dlssg_sm86\backend\sm86_backend.dll",
    r"dlssg_sm86\kernels\fg_kernels.dll",
    r"dlssg_sm86\runtime\nvngx_dlssg.dll",
];

/// The first of [`SM86_FILES`] missing in `dir`.
fn sm86_missing(dir: &Path) -> Option<&'static str> {
    SM86_FILES.into_iter().find(|f| !dir.join(f).is_file())
}

/// Loads sdli1995's dlssg_sm86 proxy (DLSS frame generation on RTX 20/30)
/// by its full path, before the device and NGX are made, so its
/// `LoadLibrary` hook answers NGX's load of `nvngx_dlssg.dll` with its own
/// runtime. Ported from ShyVortex's dlss-unlocked, which bundles it.
pub fn load_dlssg_sm86() {
    let value = mivc_core::env("MIVC_DLSSG_SM86").ok();
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    let Some(dir) = sm86_dir(value.as_deref(), exe_dir.as_deref()) else {
        return;
    };
    let arch = mivc_hle::mfg::arch();
    if arch != mivc_hle::mfg::Arch::AmpereTuring {
        tracing::info!(?arch, "mivc: dlssg_sm86 not loaded: it is for RTX 20/30 cards");
        return;
    }
    if let Some(file) = sm86_missing(&dir) {
        tracing::warn!(
            folder = %dir.display(),
            file,
            "mivc: dlssg_sm86 not loaded: a file is missing (fetch it again in Performance > Upscaler SDKs)"
        );
        return;
    }
    let proxy = dir.join("version.dll");
    match load_library(&proxy) {
        Ok(()) => {
            mivc_hle::mfg::set_sm86_loaded(true);
            tracing::info!(
                path = %proxy.display(),
                "mivc: dlssg_sm86 loaded on RTX 20/30: frame generation and the DLSS upscaler speed-up as its ini says (its log: dlssg_sm86\\logs)"
            );
            eprintln!("dlssg_sm86 loaded ({}).", proxy.display());
        }
        Err(code) => {
            tracing::warn!(path = %proxy.display(), error = code, "mivc: dlssg_sm86 failed to load");
            eprintln!("dlssg_sm86 did not load (Windows error {code}): running without it.");
        }
    }
}

/// External MFG Unlocker detours NGX; on Ampere/Turing that often breaks direct DLSS SuperSampling init.
fn warn_ampere_external_unlocker_dlss() {
    if !matches!(mivc_hle::mfg::arch(), mivc_hle::mfg::Arch::AmpereTuring) {
        return;
    }
    tracing::warn!(
        "MFG Unlocker (external): on RTX 20/30 the unlocker's NGX detours often make DLSS \
         upscaler fail with 0xBAD00004; Streamline frame generation still works. For DLSS \
         SuperSampling without that error, unset MIVC_MFG_UNLOCKER or remove the unlocker DLL \
         (see #818 / #1080)."
    );
}

/// Loads `.dll` and `.asi` mods from `<install-root>\mods`, `<exe-dir>\mods`, and `%LOCALAPPDATA%\miamivice\mods`.
pub fn load_mods() {
    if mivc_core::env("MIVC_NO_MODS").is_ok_and(|v| v.trim() == "1") {
        return;
    }
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin_dir) = exe.parent()
    {
        if let Some(root) = bin_dir.parent() {
            dirs.push(root.join("mods"));
        }
        dirs.push(bin_dir.join("mods"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(local.join("miamivice").join("mods"));
    }

    let fg_on = frame_generation_on(mivc_core::env("MIVC_FRAME_GENERATION").ok().as_deref());
    let folders: Vec<Vec<PathBuf>> = dirs
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (mod_ext(p, "dll") || mod_ext(p, "asi")))
                .filter(|p| {
                    let skip = fg_on && is_smooth_motion(&mod_stem(p));
                    if skip {
                        tracing::warn!(
                            mod_name = %mod_stem(p),
                            path = %p.display(),
                            "mivc: Smooth Motion mod not loaded: MiamiVice frame generation is on (turn it off to use Smooth Motion)"
                        );
                    }
                    !skip
                })
                .collect()
        })
        .collect();

    load_folders(folders, load_library, |event| match event {
        ModEvent::Loaded(dll) => {
            let name = mod_stem(&dll);
            mivc_hle::settings::record_loaded_mod(&name);
            tracing::info!(mod_name = %name, path = %dll.display(), "mod loaded");
            eprintln!("Mod {name} loaded ({}).", dll.display());
        }
        ModEvent::Failed(dll, code) => {
            let name = mod_stem(&dll);
            tracing::warn!(mod_name = %name, path = %dll.display(), error = code, "mod failed to load");
            eprintln!("Mod {name} did not load (Windows error {code}): running without it.");
        }
        ModEvent::LeftToHost { asi, host } => {
            let name = mod_stem(&asi);
            mivc_hle::settings::record_loaded_mod(&name);
            let host_file = host.file_name().unwrap_or_default().to_string_lossy();
            tracing::info!(
                mod_name = %name,
                path = %asi.display(),
                host = %host.display(),
                "mivc: mod left to its plugin host, which loads the .asi files beside it"
            );
            eprintln!("Mod {name}: left to {host_file}, which loads the .asi files beside it.");
        }
    });
}

/// Plugin hosts that load every `.asi` in their own folder themselves (lowercase
/// names): ViceHook, the script hook Kerosene runs on, loads each `*.asi` beside it.
const ASI_HOSTS: &[&str] = &["vicehook.dll"];

/// What happened to one mod file in [`load_folders`].
#[derive(Debug, PartialEq, Eq)]
enum ModEvent {
    Loaded(PathBuf),
    Failed(PathBuf, u32),
    /// An `.asi` beside a plugin host that loaded: the host loads it. Loaded here
    /// as well, it would run twice, or fail with error 126 before the host.
    LeftToHost { asi: PathBuf, host: PathBuf },
}

fn mod_ext(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn mod_stem(path: &Path) -> String {
    path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Loads each folder's mods in name order, a file name seen in an earlier folder
/// skipped. In a folder with a plugin host, the `.asi` files are left to the host
/// once it has loaded, or loaded here after it when it fails.
fn load_folders(
    folders: Vec<Vec<PathBuf>>,
    mut load: impl FnMut(&Path) -> Result<(), u32>,
    mut event: impl FnMut(ModEvent),
) {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase());
    let mut seen: HashSet<String> = HashSet::new();
    let mut load_one = |path: PathBuf, event: &mut dyn FnMut(ModEvent)| -> bool {
        match load(&path) {
            Ok(()) => {
                event(ModEvent::Loaded(path));
                true
            }
            Err(code) => {
                event(ModEvent::Failed(path, code));
                false
            }
        }
    };
    for mut files in folders {
        files.sort();
        let host = files
            .iter()
            .find(|p| lower(p).is_some_and(|n| ASI_HOSTS.contains(&n.as_str()) && !seen.contains(&n)))
            .cloned();
        let mut waiting: Vec<PathBuf> = Vec::new();
        let mut host_loaded = false;
        for path in files {
            let Some(name) = lower(&path) else { continue };
            if !seen.insert(name) {
                continue;
            }
            if host.is_some() && mod_ext(&path, "asi") {
                waiting.push(path);
            } else if host.as_ref() == Some(&path) {
                host_loaded = load_one(path, &mut event);
            } else {
                load_one(path, &mut event);
            }
        }
        for asi in waiting {
            match &host {
                Some(host) if host_loaded => event(ModEvent::LeftToHost { asi, host: host.clone() }),
                _ => {
                    load_one(asi, &mut event);
                }
            }
        }
    }
}

#[cfg(test)]
mod host_tests {
    use super::{ModEvent, load_folders};
    use std::path::{Path, PathBuf};

    fn folder(dir: &str, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| Path::new(dir).join(n)).collect()
    }

    fn run(folders: Vec<Vec<PathBuf>>, failing: &[&str]) -> (Vec<PathBuf>, Vec<ModEvent>) {
        let mut asked = Vec::new();
        let mut events = Vec::new();
        load_folders(
            folders,
            |p| {
                asked.push(p.to_path_buf());
                let fails = p.file_name().is_some_and(|n| failing.iter().any(|f| n.eq_ignore_ascii_case(f)));
                if fails { Err(126) } else { Ok(()) }
            },
            |e| events.push(e),
        );
        (asked, events)
    }

    #[test]
    fn kerosene_beside_vicehook_is_left_to_it() {
        let d = r"C:\MiamiVice\mods";
        let p = |n: &str| Path::new(d).join(n);
        let (asked, events) = run(vec![folder(d, &["ViceMenu.asi", "ViceHook.dll", "Kerosene.asi"])], &[]);
        assert_eq!(asked, [p("ViceHook.dll")]);
        assert_eq!(
            events,
            [
                ModEvent::Loaded(p("ViceHook.dll")),
                ModEvent::LeftToHost { asi: p("Kerosene.asi"), host: p("ViceHook.dll") },
                ModEvent::LeftToHost { asi: p("ViceMenu.asi"), host: p("ViceHook.dll") },
            ]
        );
    }

    #[test]
    fn when_the_host_fails_its_asi_files_are_loaded_here() {
        let d = r"C:\MiamiVice\mods";
        let p = |n: &str| Path::new(d).join(n);
        let (asked, events) =
            run(vec![folder(d, &["ViceHook.dll", "Kerosene.asi", "ScriptHookVI.dll"])], &["vicehook.dll"]);
        assert_eq!(asked, [p("ScriptHookVI.dll"), p("ViceHook.dll"), p("Kerosene.asi")]);
        assert_eq!(
            events,
            [
                ModEvent::Loaded(p("ScriptHookVI.dll")),
                ModEvent::Failed(p("ViceHook.dll"), 126),
                ModEvent::Loaded(p("Kerosene.asi")),
            ]
        );
    }

    #[test]
    fn without_a_host_every_file_loads_once_across_folders() {
        let a = folder(r"C:\a", &["trainer.asi"]);
        let b = folder(r"C:\b", &["TRAINER.ASI", "x.dll"]);
        let (asked, _) = run(vec![a, b], &[]);
        assert_eq!(asked, [Path::new(r"C:\a").join("trainer.asi"), Path::new(r"C:\b").join("x.dll")]);
    }
}

/// Loads MFG Unlocker, `winmm.dll` (a proxy beside `MiamiViceRuntime.exe`, else Windows'
/// own), and `mods\`, in that order. `host` (from `host_name::apply`,
/// called before anything else that can load a mod) is dropped, and the main
/// module's real name back, when they are loaded.
pub fn load_all(host: crate::host_name::Guard) {
    load_dlssg_sm86();
    load_mfg();
    load_winmm(host.shown_as());
    load_mods();
    drop(host);
}

/// Loads (or finds) `winmm.dll` and says which one it is: the proxy beside
/// `MiamiViceRuntime.exe`, loaded by its full path, or Windows' own. Skips loading if
/// an external MFG Unlocker already loaded.
#[cfg(windows)]
fn load_winmm(host_name: Option<&str>) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, LoadLibraryW};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

    if mivc_hle::mfg::external_loaded() {
        let name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
        // SAFETY: NUL-terminated name.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if !module.is_null() {
            let mut path = [0u16; 520];
            // SAFETY: our own buffer and its length.
            let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
            let path = String::from_utf16_lossy(&path[..n as usize]);
            let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
            tracing::info!(path = %path, host = %host, "winmm.dll already loaded by MFG Unlocker");
            println!("mods           winmm.dll: {path} (MFG Unlocker, already loaded); program {host} while it loaded");
        } else {
            tracing::debug!("mods: skipping load_winmm (external MFG Unlocker already active)");
        }
        return;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|d| d.join("winmm.dll")))
        .filter(|p| p.is_file());
    let name = wide("winmm.dll".as_ref());
    // SAFETY: NUL-terminated name.
    let mut module = unsafe { GetModuleHandleW(name.as_ptr()) };
    let already = !module.is_null();
    if module.is_null() {
        let target = beside.as_ref().map_or(name.clone(), |p| wide(p.as_os_str()));
        // SAFETY: NUL-terminated path or name.
        module = unsafe { LoadLibraryW(target.as_ptr()) };
    }
    if module.is_null() {
        tracing::warn!("winmm.dll did not load");
        eprintln!("mods: winmm.dll did not load.");
        return;
    }
    let mut path = [0u16; 520];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) };
    let path = String::from_utf16_lossy(&path[..n as usize]);
    let mut system = [0u16; 260];
    // SAFETY: our own buffer and its length.
    let n = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    let system = String::from_utf16_lossy(&system[..n as usize]).to_ascii_lowercase();
    let is_system = path.to_ascii_lowercase().starts_with(&system);
    if !is_system {
        let _ = WINMM_PROXY.set(PathBuf::from(&path));
    }
    let kind = if is_system { "Windows' own" } else { "proxy beside MiamiVice" };
    let when = if already { "already loaded at startup" } else { "loaded now" };
    let host = host_name.map_or("real name".to_owned(), |n| format!("shown as {n}"));
    tracing::info!(path = %path, kind, when, host = %host, "winmm.dll");
    println!("mods           winmm.dll: {path} ({kind}, {when}); program {host} while it loaded");
    if !is_system && !mfg_asked() {
        tracing::info!(
            "if this winmm.dll is MFG Unlocker, enable F10 -> Start -> MFG Unlocker (or MIVC_MFG_UNLOCKER=1) and place Streamline DLLs in bin\\streamline\\"
        );
    }
    if is_system && beside.is_some() {
        tracing::warn!("a winmm.dll beside MiamiViceRuntime.exe exists, but Windows' own is the one loaded");
        println!("mods           winmm.dll beside MiamiViceRuntime.exe NOT in use: Windows' own was loaded first");
    }
}

#[cfg(not(windows))]
fn load_winmm(_host_name: Option<&str>) {}

#[cfg(test)]
mod dlssg_sm86_tests {
    use std::path::{Path, PathBuf};

    #[test]
    fn smooth_motion_is_skipped_only_with_frame_generation() {
        assert!(super::is_smooth_motion("nvsmooth30"));
        assert!(super::is_smooth_motion("Smooth-Motion"));
        assert!(!super::is_smooth_motion("firstperson"));
        assert!(super::frame_generation_on(Some("2x")));
        assert!(super::frame_generation_on(Some("4x")));
        assert!(!super::frame_generation_on(Some("off")));
        assert!(!super::frame_generation_on(Some(" OFF ")));
        assert!(!super::frame_generation_on(None));
    }

    #[test]
    fn dlssg_sm86_folder_and_files() {
        let exe = Path::new(r"C:\mv");
        assert_eq!(super::sm86_dir(None, Some(exe)), None);
        assert_eq!(super::sm86_dir(Some("off"), Some(exe)), None);
        assert_eq!(super::sm86_dir(Some(" 0 "), Some(exe)), None);
        assert_eq!(super::sm86_dir(Some("1"), Some(exe)), Some(exe.join("mfg").join("dlssg_sm86")));
        assert_eq!(super::sm86_dir(Some("1"), None), None);
        assert_eq!(super::sm86_dir(Some(r"D:\sm86"), Some(exe)), Some(PathBuf::from(r"D:\sm86")));
        let dir = std::env::temp_dir().join(format!("mivc-sm86-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(super::sm86_missing(&dir), Some("version.dll"));
        for f in super::SM86_FILES {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, b"x").unwrap();
        }
        assert_eq!(super::sm86_missing(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod fg_choice_tests {
    use super::*;

    const LEFT: FgChoice = FgChoice { streamline: false, warn: None };

    #[test]
    fn without_the_unlocker_nothing_is_picked_or_warned_of() {
        for backend_named in [false, true] {
            for streamline in [false, true] {
                for proxy in [false, true] {
                    assert_eq!(
                        fg_choice(false, backend_named, streamline, proxy),
                        LEFT,
                        "backend named {backend_named}, Streamline {streamline}, proxy {proxy}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_backend_the_user_named_is_never_replaced() {
        for streamline in [false, true] {
            assert_eq!(fg_choice(true, true, streamline, true), LEFT, "Streamline {streamline}");
            assert_eq!(
                fg_choice(true, true, streamline, false),
                FgChoice { streamline: false, warn: Some(Missing::Proxy) },
                "Streamline {streamline}"
            );
        }
    }

    #[test]
    fn streamline_is_picked_with_the_unlocker_when_both_are_found() {
        assert_eq!(fg_choice(true, false, true, true), FgChoice { streamline: true, warn: None });
    }

    #[test]
    fn what_is_missing_is_warned_of_and_the_backend_left() {
        assert_eq!(fg_choice(true, false, false, true), FgChoice { streamline: false, warn: Some(Missing::Streamline) });
        assert_eq!(fg_choice(true, false, true, false), FgChoice { streamline: false, warn: Some(Missing::Proxy) });
        assert_eq!(fg_choice(true, false, false, false), FgChoice { streamline: false, warn: Some(Missing::Both) });
    }

    #[test]
    fn streamline_is_picked_in_one_combination_of_sixteen() {
        let mut picked = 0;
        for bits in 0..16u32 {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let choice = fg_choice(on(0), on(1), on(2), on(3));
            // Never both a pick and a warning.
            assert!(!(choice.streamline && choice.warn.is_some()), "{bits:04b}");
            picked += u32::from(choice.streamline);
        }
        assert_eq!(picked, 1);
    }

    fn missed(file: &'static str, searched: &[&str]) -> mivc_hle::slfg::MissingFile {
        mivc_hle::slfg::MissingFile { file, searched: searched.iter().map(PathBuf::from).collect() }
    }

    #[test]
    fn the_warning_names_the_missing_streamline_file_and_its_folders() {
        let streamline = missed("sl.interposer.dll", &[r"C:\MiamiVice\bin\streamline", r"C:\MiamiVice\bin\dlss"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains("Streamline's sl.interposer.dll was not found"), "{text}");
        assert!(text.contains(r"C:\MiamiVice\bin\streamline, C:\MiamiVice\bin\dlss"), "{text}");
        assert!(text.contains("MIVC_STREAMLINE_DIR"), "{text}");
        assert!(!text.contains("winmm.dll"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_names_a_missing_plugin_in_the_folder_found() {
        let streamline = missed("sl.dlss_g.dll", &[r"D:\sl"]);
        let text = fg_warning(Missing::Streamline, Some(&streamline), &[]);
        assert!(text.contains(r"Streamline's sl.dlss_g.dll was not found (looked in: D:\sl)"), "{text}");
    }

    #[test]
    fn the_warning_names_the_missing_proxy_and_where_it_was_looked_for() {
        let proxy = [PathBuf::from(r"C:\MiamiVice\bin\mfg\winmm.dll"), PathBuf::from(r"C:\MiamiVice\mfg\winmm.dll")];
        let text = fg_warning(Missing::Proxy, None, &proxy);
        assert!(text.contains(r"looked for: C:\MiamiVice\bin\mfg\winmm.dll, C:\MiamiVice\mfg\winmm.dll"), "{text}");
        assert!(text.contains("MIVC_MFG_UNLOCKER_DLL"), "{text}");
        assert!(!text.contains("Streamline"), "{text}");
        assert_eq!(text.lines().count(), 2, "{text}");
    }

    #[test]
    fn the_warning_of_both_says_each_and_what_to_do_on_indented_lines() {
        let streamline = missed("sl.interposer.dll", &[r"C:\MiamiVice\bin\streamline"]);
        let proxy = [PathBuf::from(r"C:\MiamiVice\bin\mfg\winmm.dll")];
        let text = fg_warning(Missing::Both, Some(&streamline), &proxy);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{text}");
        assert!(lines[0].contains("winmm.dll") && lines[2].contains("Streamline's sl.interposer.dll"), "{text}");
        assert!(!lines[0].starts_with(' ') && lines[1..].iter().all(|l| l.starts_with("  ")), "{text}");
    }

    #[test]
    fn builtin_short_circuit_respects_explicit_dll_and_ampere_turing() {
        use mivc_hle::mfg::Arch;
        assert!(should_use_builtin_unlocker(false, false, Arch::Ada));
        assert!(should_use_builtin_unlocker(false, false, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(false, false, Arch::AmpereTuring));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Ada));
        assert!(!should_use_builtin_unlocker(false, true, Arch::Blackwell));
        assert!(!should_use_builtin_unlocker(true, false, Arch::Ada));
    }

    #[test]
    fn mfg_candidates_falls_back_to_winmm_beside_exe() {
        if mivc_core::env_os("MIVC_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty()) {
            return;
        }
        let cands = mfg_candidates();
        if let Ok(exe) = std::env::current_exe()
            && let Some(bin_dir) = exe.parent()
        {
            assert_eq!(cands.last(), Some(&bin_dir.join("winmm.dll")));
        }
    }
}
