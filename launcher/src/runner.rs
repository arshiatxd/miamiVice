// --- Process & Cache Utilities ---

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
}

use crate::config::{
    ControlsMode, DisplayMode, FRAME_LOCK_MAX_CAP, FRAME_LOCK_VSYNC,
    HardwarePreset, LauncherConfig, UpscalerChoice,
};
use crate::gpu::{GpuVendor, HardwareInfo};

#[derive(Debug, Clone, Default)]
pub struct CacheStats {
    pub shader_files: usize,
    pub shader_mb: f64,
    pub failed_shaders: usize,
    pub pipeline_files: usize,
    pub pipeline_mb: f64,
    pub warmed_psos: usize,
    pub early_psos: usize,
    pub slow_psos: usize,
    pub bad_psos: usize,
    pub pso_lib_mb: f64,
    pub driver_hashes: usize,
    pub texture_files: usize,
    pub texture_mb: f64,
    pub dstorage_toc_mb: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTask {
    #[default]
    Idle,
    GameRunning,
    CompilingShaders,
    WarmingPsos,
    InstallingSdk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StopMode {
    #[default]
    None,
    Pause,
    Cancel,
}

// --- Process Suspend / Resume Helpers ---
#[cfg(windows)]
mod win_proc {
    use std::collections::HashSet;
    use std::ffi::c_void;

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const PROCESS_TERMINATE: u32 = 0x0001;
    const PROCESS_SUSPEND_RESUME: u32 = 0x0800;

    #[repr(C)]
    #[allow(non_snake_case)]
    struct PROCESSENTRY32W {
        dwSize: u32,
        cntUsage: u32,
        th32ProcessID: u32,
        th32DefaultHeapID: usize,
        th32ModuleID: u32,
        cntThreads: u32,
        th32ParentProcessID: u32,
        pcPriClassBase: i32,
        dwFlags: u32,
        szExeFile: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
        fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut PROCESSENTRY32W) -> i32;
        fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut PROCESSENTRY32W) -> i32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn CloseHandle(hObject: *mut c_void) -> i32;
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn NtSuspendProcess(process_handle: *mut c_void) -> i32;
        fn NtResumeProcess(process_handle: *mut c_void) -> i32;
    }

    /// Collects `root_pid` and all descendant PIDs in topological parent-first order.
    fn collect_tree_pids(root_pid: u32) -> Vec<u32> {
        let mut pairs = Vec::new();
        // SAFETY: Win32 toolhelp snapshot API with properly initialized PROCESSENTRY32W.
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if !snap.is_null() && snap as isize != -1 {
                let mut pe: PROCESSENTRY32W = std::mem::zeroed();
                pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                if Process32FirstW(snap, &mut pe) != 0 {
                    loop {
                        pairs.push((pe.th32ProcessID, pe.th32ParentProcessID));
                        if Process32NextW(snap, &mut pe) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snap);
            }
        }
        let mut tree = vec![root_pid];
        let mut seen = HashSet::from([root_pid]);
        let mut idx = 0;
        while idx < tree.len() {
            let cur = tree[idx];
            idx += 1;
            for &(pid, ppid) in &pairs {
                if ppid == cur && seen.insert(pid) {
                    tree.push(pid);
                }
            }
        }
        tree
    }

    /// Suspends `root_pid` and any child processes using `NtSuspendProcess`.
    pub fn suspend_tree(root_pid: u32) -> bool {
        let mut ok = false;
        let mut suspended = HashSet::new();
        for _ in 0..2 {
            for pid in collect_tree_pids(root_pid) {
                if !suspended.insert(pid) {
                    continue;
                }
                // SAFETY: OpenProcess / NtSuspendProcess on live PIDs with handle closed immediately.
                unsafe {
                    let h = OpenProcess(PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE, 0, pid);
                    if !h.is_null() {
                        let st = NtSuspendProcess(h);
                        CloseHandle(h);
                        if pid == root_pid && st >= 0 {
                            ok = true;
                        }
                    }
                }
            }
        }
        ok
    }

    /// Resumes `root_pid` and all descendant processes using `NtResumeProcess`.
    pub fn resume_tree(root_pid: u32) -> bool {
        let mut ok = false;
        for pid in collect_tree_pids(root_pid).into_iter().rev() {
            // SAFETY: OpenProcess / NtResumeProcess on live PIDs with handle closed immediately.
            unsafe {
                let h = OpenProcess(PROCESS_SUSPEND_RESUME | PROCESS_TERMINATE, 0, pid);
                if !h.is_null() {
                    let st = NtResumeProcess(h);
                    CloseHandle(h);
                    if pid == root_pid && st >= 0 {
                        ok = true;
                    }
                }
            }
        }
        ok
    }
}

#[cfg(not(windows))]
mod win_proc {
    pub fn suspend_tree(_root_pid: u32) -> bool {
        false
    }
    pub fn resume_tree(_root_pid: u32) -> bool {
        false
    }
}

#[derive(Debug, Default)]
pub struct WorkerState {
    pub busy: bool,
    pub paused: bool,
    pub active_task: ActiveTask,
    pub active_pid: Option<u32>,
    pub stop_mode: StopMode,
    pub pre_pause_status: String,
    pub clear_pending_shader_task: bool,
    pub finished_shader_fingerprint: Option<String>,
    pub launch_after_compile: bool,
    pub launch_ready: bool,
    pub progress: f32,
    pub status: String,
    pub logs: Vec<String>,
    pub stats_dirty: bool,
    pub toast_pending: Option<String>,
    pub shortcut_result: Option<Result<String, String>>,
}

impl WorkerState {
    pub fn push_log(&mut self, line: impl Into<String>) {
        if self.logs.len() >= 1500 {
            self.logs.drain(0..300);
        }
        self.logs.push(line.into());
    }
}

pub fn scan_cache_stats(cache_dir: &Path) -> CacheStats {
    if !cache_dir.exists() {
        return CacheStats::default();
    }
    let dir_stats = |name: &str| -> (usize, f64) {
        let p = cache_dir.join(name);
        if !p.is_dir() {
            return (0, 0.0);
        }
        let mut count = 0usize;
        let mut bytes = 0u64;
        let mut stack = vec![p];
        while let Some(dir) = stack.pop() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    if let Ok(ft) = e.file_type() {
                        if ft.is_dir() {
                            stack.push(e.path());
                        } else if ft.is_file()
                            && let Ok(meta) = e.metadata()
                        {
                            count += 1;
                            bytes += meta.len();
                        }
                    }
                }
            }
        }
        (count, bytes as f64 / (1024.0 * 1024.0))
    };

    let (shader_files, shader_mb) = dir_stats("shaders");
    let (pipeline_files, pipeline_mb) = dir_stats("pipelines");
    let (texture_files, texture_mb) = dir_stats("textures");

    let count_lines = |p: PathBuf| -> usize {
        std::fs::read_to_string(p)
            .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    };
    let file_mb = |p: PathBuf| -> f64 {
        std::fs::metadata(p)
            .map(|m| m.len() as f64 / (1024.0 * 1024.0))
            .unwrap_or(0.0)
    };

    let pipe_dir = cache_dir.join("pipelines");
    let mut warmed_psos = std::fs::read_to_string(pipe_dir.join("warm-done.txt"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    let driver_hashes = std::fs::read_to_string(pipe_dir.join("warm-done.txt"))
        .map(|s| {
            let mut drivers = std::collections::HashSet::new();
            for line in s.lines() {
                if let Some(first) = line.split_whitespace().next() {
                    drivers.insert(first.to_owned());
                }
            }
            drivers.len()
        })
        .unwrap_or(0);
    if warmed_psos == 0 {
        let blobs_dir = pipe_dir.join("blobs");
        if blobs_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&blobs_dir)
        {
            warmed_psos = rd.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).count();
        }
    }

    let failed_shaders = count_lines(cache_dir.join("failed_shaders.txt"));
    let early_psos = count_lines(pipe_dir.join("early-pipelines.txt"));
    let slow_psos = count_lines(pipe_dir.join("slow-pipelines.txt"));
    let bad_psos = count_lines(pipe_dir.join("warm-bad.txt"));
    let pso_lib_mb = file_mb(pipe_dir.join("host-pipelines.bin"))
        .max(file_mb(pipe_dir.join("created-pipelines.bin")));
    let dstorage_toc_mb = file_mb(cache_dir.join("dstorage_toc.bin"));

    CacheStats {
        shader_files,
        shader_mb,
        failed_shaders,
        pipeline_files,
        pipeline_mb,
        warmed_psos,
        early_psos,
        slow_psos,
        bad_psos,
        pso_lib_mb,
        driver_hashes,
        texture_files,
        texture_mb,
        dstorage_toc_mb,
    }
}

pub fn victory_exe_path(cfg: &LauncherConfig) -> PathBuf {
    let profile = if cfg.use_diag_build { "diag" } else { "release" };
    let target_bin = Path::new(&cfg.runtime_dir)
        .join("target")
        .join(profile)
        .join("victory.exe");
    if target_bin.is_file() {
        return target_bin;
    }
    let flat_bin = Path::new(&cfg.runtime_dir).join("victory.exe");
    if flat_bin.is_file() {
        return flat_bin;
    }
    target_bin
}

pub fn logs_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Temp"))
        .join("victory")
        .join("logs")
}

#[derive(Debug, Clone)]
pub struct ExternalMod {
    pub display_name: String,
    pub path: PathBuf,
    pub enabled: bool,
}

pub fn mods_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("mods")
}

pub fn scan_external_mods(runtime_dir: &str) -> Vec<ExternalMod> {
    let dir = mods_dir(runtime_dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".dll") || lower.ends_with(".asi") {
            out.push(ExternalMod {
                display_name: name,
                path: p,
                enabled: true,
            });
        } else if let Some(stem) = lower
            .strip_suffix(".disabled")
            .filter(|s| s.ends_with(".dll") || s.ends_with(".asi"))
        {
            let _ = stem;
            let orig_name = name[..name.len() - ".disabled".len()].to_owned();
            out.push(ExternalMod {
                display_name: orig_name,
                path: p,
                enabled: false,
            });
        }
    }
    out.sort_by(|a, b| a.display_name.to_ascii_lowercase().cmp(&b.display_name.to_ascii_lowercase()));
    out
}

pub fn toggle_external_mod(entry: &ExternalMod) -> Result<(), String> {
    let target = if entry.enabled {
        PathBuf::from(format!("{}.disabled", entry.path.display()))
    } else {
        let s = entry.path.to_string_lossy();
        PathBuf::from(s.strip_suffix(".disabled").unwrap_or(&s))
    };
    std::fs::rename(&entry.path, &target).map_err(|e| format!("Could not rename mod file: {e}"))
}

pub fn effective_compiler_exe(cfg: &LauncherConfig) -> PathBuf {
    let custom = cfg.compiler_exe_override.trim();
    if !custom.is_empty() {
        return PathBuf::from(custom);
    }
    victory_exe_path(cfg)
}

pub fn effective_compiler_target(cfg: &LauncherConfig) -> PathBuf {
    let custom = cfg.compiler_target_dir.trim();
    if !custom.is_empty() {
        return PathBuf::from(custom);
    }
    Path::new(&cfg.game_exe)
        .parent()
        .unwrap_or_else(|| Path::new(&cfg.game_exe))
        .to_path_buf()
}

/// Selects direct shader container files (`shaders.rpf`, game exe, top-level DLLs) to avoid scanning 40+ GB of `.ttpf` packs on HDD.
fn shader_scan_targets(game_dir: &Path) -> Vec<PathBuf> {
    if !game_dir.is_dir() {
        return vec![game_dir.to_path_buf()];
    }
    let shaders_rpf = game_dir.join("shaders.rpf");
    let game_exe = game_dir.join("game_scarlett_master.exe");
    if !shaders_rpf.is_file() && !game_exe.is_file() {
        return vec![game_dir.to_path_buf()];
    }
    let mut targets = Vec::new();
    if shaders_rpf.is_file() {
        targets.push(shaders_rpf);
    }
    if game_exe.is_file() {
        targets.push(game_exe);
    }
    if let Ok(rd) = std::fs::read_dir(game_dir) {
        let mut extras: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
            })
            .collect();
        extras.sort();
        targets.extend(extras);
    }
    targets
}

/// Records an unexpected worker process failure and clears busy worker state.
fn mark_worker_failed(worker: &Arc<Mutex<WorkerState>>, status: &str, toast: &str) {
    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
    st.busy = false;
    st.paused = false;
    st.pre_pause_status.clear();
    st.active_task = ActiveTask::Idle;
    st.launch_after_compile = false;
    st.stats_dirty = true;
    st.progress = 0.0;
    st.status = status.to_owned();
    st.toast_pending = Some(toast.to_owned());
}

/// Finalizes worker state if the user paused or cancelled via `StopMode` and returns `true` when stopped.
fn handle_worker_stop(cfg: &LauncherConfig, worker: &Arc<Mutex<WorkerState>>) -> bool {
    let stop = worker.lock().unwrap_or_else(|e| e.into_inner()).stop_mode;
    if stop == StopMode::None {
        return false;
    }
    if stop == StopMode::Cancel {
        let mut cleared = cfg.clone();
        cleared.pending_shader_task.clear();
        let _ = cleared.save_json_only();
    }
    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
    st.busy = false;
    st.paused = false;
    st.pre_pause_status.clear();
    st.active_task = ActiveTask::Idle;
    st.launch_after_compile = false;
    st.stats_dirty = true;
    if stop == StopMode::Pause {
        st.status = "Paused — progress saved (click Resume to continue).".into();
        st.toast_pending = Some("Paused — progress saved.".into());
    } else {
        st.clear_pending_shader_task = true;
        st.progress = 0.0;
        st.status = "Cancelled.".into();
        st.toast_pending = Some("Task cancelled.".into());
    }
    st.stop_mode = StopMode::None;
    true
}

/// Executes the PowerShell Upscaler SDK installer script (`get-nvidia-sdks.ps1` or `get-amd-fsr.ps1`).
fn run_sdk_script(
    runtime_dir: &str,
    is_nvidia: bool,
    worker: &Arc<Mutex<WorkerState>>,
    range: (f32, f32),
) -> bool {
    let script = if is_nvidia {
        Path::new(runtime_dir).join("scripts").join("get-nvidia-sdks.ps1")
    } else {
        Path::new(runtime_dir).join("scripts").join("get-amd-fsr.ps1")
    };
    if !script.is_file() {
        worker
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push_log(format!("[SDK] Script not found ({}); skipping.", script.display()));
        return false;
    }
    let mut cmd = Command::new("powershell.exe");
    cmd.current_dir(runtime_dir)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    stream_command(cmd, worker, "SDK", range, None).is_some_and(|s| s.success())
}

pub fn build_launch_env(
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
    vendor_override: Option<GpuVendor>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let vendor = vendor_override.unwrap_or_else(|| cfg.effective_vendor(hw));
    let cache_dir = Path::new(&cfg.cache_root).join(vendor.cache_subdir());
    let tex_store = cache_dir.join("textures");
    let game_dir = Path::new(&cfg.game_exe)
        .parent()
        .unwrap_or_else(|| Path::new(&cfg.game_exe));

    let _ = std::fs::create_dir_all(&cache_dir);
    let _ = std::fs::create_dir_all(&tex_store);
    let _ = std::fs::create_dir_all(&cfg.data_root);

    let toml_path = Path::new(&cfg.runtime_dir).join("miamivice.toml");
    if toml_path.is_file() {
        env.insert(
            "VICTORY_CONFIG".into(),
            toml_path.to_string_lossy().into_owned(),
        );
    }
    env.insert(
        "VICTORY_GAME_DIR".into(),
        game_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "LARP_GAME_DIR".into(),
        game_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "MIAMIVICE_GAME_DIR".into(),
        game_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "VICTORY_CACHE_DIR".into(),
        cache_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "LARP_CACHE_DIR".into(),
        cache_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "MIAMIVICE_CACHE_DIR".into(),
        cache_dir.to_string_lossy().into_owned(),
    );
    env.insert("VICTORY_DATA_DIR".into(), cfg.data_root.clone());
    env.insert("LARP_DATA_DIR".into(), cfg.data_root.clone());
    env.insert("MIAMIVICE_DATA_DIR".into(), cfg.data_root.clone());

    env.insert(
        "VICTORY_MENU_FILE".into(),
        cfg.menu_file_path().to_string_lossy().into_owned(),
    );
    if let Ok(self_exe) = std::env::current_exe() {
        env.insert(
            "VICTORY_MENU_PLAY".into(),
            self_exe.to_string_lossy().into_owned(),
        );
        env.insert("VICTORY_MENU_ARGS".into(), "--launch".into());
    }

    let is_borderless = cfg.display_mode == DisplayMode::Borderless;
    env.insert("VICTORY_FULLSCREEN".into(), if is_borderless { "1" } else { "0" }.into());
    env.insert("LARP_DISPLAY_MODE".into(), if is_borderless { "borderless" } else { "windowed" }.into());

    let res_str = cfg.resolution.env_str();
    env.insert("LARP_RESOLUTION".into(), res_str.clone());
    env.insert("VICTORY_DISPLAY_MODE".into(), res_str);
    if cfg.resolution.width >= 2560 {
        env.insert("VICTORY_NATIVE_1440P".into(), "1".into());
    }

    let fps_env = if cfg.frame_lock > FRAME_LOCK_MAX_CAP {
        "unlimited".to_owned()
    } else if cfg.frame_lock == FRAME_LOCK_VSYNC {
        "60".to_owned()
    } else {
        cfg.frame_lock.to_string()
    };
    env.insert("LARP_FRAME_RATE".into(), fps_env);

    const TITLE_MAX_FPS: u32 = 60;
    let title_ms = |fps: u32| format!("{:.3}", 1000.0 / (fps.clamp(1, TITLE_MAX_FPS) as f64));
    if cfg.frame_lock == FRAME_LOCK_VSYNC {
        env.insert("VICTORY_VSYNC".into(), "1".into());
        env.insert("VICTORY_TEARING".into(), "0".into());
        env.insert("VICTORY_FRAME_INTERVAL_MS".into(), title_ms(TITLE_MAX_FPS));
    } else if cfg.frame_lock > FRAME_LOCK_MAX_CAP {
        env.insert("VICTORY_VSYNC".into(), "0".into());
        env.insert(
            "VICTORY_TEARING".into(),
            if cfg.allow_tearing { "1" } else { "0" }.into(),
        );
        env.insert("VICTORY_FRAME_INTERVAL_MS".into(), title_ms(TITLE_MAX_FPS));
    } else {
        env.insert("VICTORY_VSYNC".into(), "0".into());
        env.insert(
            "VICTORY_TEARING".into(),
            if cfg.allow_tearing { "1" } else { "0" }.into(),
        );
        env.insert("VICTORY_FRAME_INTERVAL_MS".into(), title_ms(cfg.frame_lock));
    }

    env.insert("VICTORY_THIN".into(), "1".into());
    env.insert(
        "VICTORY_THIN_THREADS".into(),
        if cfg.thin_threads > 0 {
            cfg.thin_threads.to_string()
        } else if hw.logical_cpus >= 16 {
            "6".into()
        } else if hw.logical_cpus >= 12 {
            "4".into()
        } else {
            "3".into()
        },
    );
    env.insert(
        "VICTORY_LAND_THREADS".into(),
        if hw.logical_cpus >= 16 { "3".into() } else { "2".into() },
    );
    env.insert(
        "VICTORY_UNDER_THREADS".into(),
        if hw.logical_cpus >= 16 { "4".into() } else { "2".into() },
    );
    env.insert(
        "VICTORY_VIEW_THREADS".into(),
        if hw.logical_cpus >= 16 { "3".into() } else { "2".into() },
    );
    env.insert(
        "VICTORY_WIDE_THREADS".into(),
        if hw.logical_cpus >= 16 {
            "4".into()
        } else if hw.logical_cpus >= 12 {
            "3".into()
        } else {
            "2".into()
        },
    );
    env.insert(
        "VICTORY_DSTORAGE_WORKERS".into(),
        if hw.logical_cpus >= 16 { "4".into() } else { "2".into() },
    );
    env.insert("VICTORY_PLACED_ORDER".into(), "1".into());
    env.insert("VICTORY_JOIN_PARTS".into(), "24".into());
    env.insert("VICTORY_JOIN_LISTS".into(), "128".into());
    env.insert("VICTORY_JOIN_ONE_EXEC".into(), "1".into());
    env.insert("VICTORY_LAND_SKIP".into(), "1".into());
    env.insert("VICTORY_RELAY".into(), "2".into());
    env.insert("VICTORY_RELAY_COPY".into(), "1".into());
    env.insert("VICTORY_DYNAMIC_WAIT".into(), "1".into());
    env.insert("VICTORY_WIDE_BACK".into(), "1".into());
    env.insert("VICTORY_CARD_REHASH_RUNS".into(), "1".into());
    env.insert("VICTORY_CARD_BATCH".into(), "1".into());
    env.insert("VICTORY_SUBMIT_SPLIT".into(), "1".into());
    env.insert("VICTORY_ASK_FIRST".into(), "1".into());
    env.insert("VICTORY_OFF_LINE".into(), "1".into());
    env.insert("VICTORY_HOST_FLOAT".into(), "1".into());
    env.insert("VICTORY_JOIN_COPIES".into(), "1".into());
    env.insert("VICTORY_CARD_STEPS".into(), "2".into());
    env.insert("VICTORY_CARD_AWAKE".into(), "1".into());
    env.insert("VICTORY_CARD_BUFFERS_MIN_KB".into(), "64".into());
    env.insert(
        "VICTORY_CARD_BUFFERS_MB".into(),
        if hw.is_8gb_tier() {
            "1024"
        } else if hw.vram_mb <= 13_000 || hw.is_16gb_or_less() {
            "1536"
        } else {
            "2048"
        }
        .into(),
    );
    env.insert("VICTORY_PORT_CONSTANTS".into(), "1".into());
    env.insert("VICTORY_INDIRECT_WINDOW".into(), "1".into());
    env.insert("VICTORY_INDIRECT_BATCH".into(), "2".into());
    env.insert("VICTORY_UPLOAD_AHEAD".into(), "1".into());
    env.insert("VICTORY_SHOW_AFTER".into(), "1".into());
    env.insert("VICTORY_MAP_THREADS".into(), "1".into());
    env.insert("VICTORY_WC_NO_BACK".into(), "1".into());
    env.insert("VICTORY_WC_NO_BACK_MIN_KB".into(), "1024".into());
    env.insert("VICTORY_SOFT_VIEWS".into(), "copies".into());

    let hdd_flag = if cfg.dstorage_hdd_io { "1" } else { "0" };
    env.insert("LARP_DSTORAGE_HDD_MODE".into(), hdd_flag.into());
    env.insert("MIAMIVICE_DSTORAGE_HDD_MODE".into(), hdd_flag.into());
    env.insert("LARP_DSTORAGE_HDD_ELEVATOR".into(), hdd_flag.into());
    env.insert("VICTORY_DSTORAGE_IO".into(), "handles".into());
    env.insert("VICTORY_DSTORAGE_PRIORITY".into(), "high".into());
    env.insert("VICTORY_DSTORAGE_HDD_ELEVATOR".into(), hdd_flag.into());
    env.insert("LARP_DSTORAGE_STAGING_MB".into(), cfg.dstorage_staging_mb.to_string());
    env.insert(
        "VICTORY_DSTORAGE_STAGING_MB".into(),
        cfg.dstorage_staging_mb.to_string(),
    );
    if cfg.shader_replace_enabled {
        let sr_dir = Path::new(&cfg.runtime_dir).join("shader-replace");
        if sr_dir.is_dir() {
            let sr_str = sr_dir.to_string_lossy().into_owned();
            env.insert("LARP_SHADER_REPLACE".into(), sr_str.clone());
            env.insert("MIAMIVICE_SHADER_REPLACE".into(), sr_str);
        }
    } else {
        env.insert("LARP_SHADER_REPLACE".into(), "0".into());
        env.insert("MIAMIVICE_SHADER_REPLACE".into(), "0".into());
    }
    env.insert("VICTORY_TEXTURE_POOL".into(), "1".into());
    env.insert("VICTORY_POOL_SMALL".into(), "0".into());
    env.insert("VICTORY_RIPE_BLOCKS".into(), "0".into());
    env.insert("VICTORY_TEXTURE_NO_WAIT".into(), "1".into());
    env.insert(
        "VICTORY_TEXTURE_CATCHUP".into(),
        if cfg.texture_catchup { "1" } else { "0" }.into(),
    );
    env.insert(
        "VICTORY_TEXTURE_STAGE_MS".into(),
        cfg.texture_stage_ms.to_string(),
    );
    env.insert("VICTORY_LEVELS_ON_DEMAND".into(), "0".into());
    if cfg.texture_max_dim > 0 {
        env.insert("VICTORY_TEXTURE_MAX_DIM".into(), cfg.texture_max_dim.to_string());
    }
    if cfg.mip_lod_bias > 0.01 {
        env.insert("VICTORY_MIP_LOD_BIAS".into(), format!("{:.2}", cfg.mip_lod_bias));
    }
    env.insert("VICTORY_PRELUDE_UPLOADS".into(), "1".into());
    env.insert("VICTORY_SHOW_NEW_LATER".into(), "1".into());
    env.insert("VICTORY_TABLED_REREAD".into(), "1".into());
    env.insert("VICTORY_QUEUE_HOST_TEXTURES".into(), "0".into());
    env.insert("VICTORY_HEAP_SYNC_FIRST".into(), "1".into());
    env.insert("VICTORY_SYNC_IN_PLACE".into(), "1".into());
    env.insert("VICTORY_SPANS_QUICK".into(), "1".into());
    env.insert("VICTORY_SYNC_FINE".into(), "1".into());
    env.insert("VICTORY_HEAP_SYNC_AT_SUBMIT".into(), "1".into());

    if cfg.ambient_light {
        env.insert("VICTORY_AMBIENT".into(), "0.8".into());
        env.insert("VICTORY_AMBIENT_AIR".into(), "1.5".into());
        env.insert("VICTORY_AMBIENT_ONCE".into(), "1".into());
    }
    env.insert(
        "VICTORY_AMBIENT_SPECULAR".into(),
        if cfg.ambient_specular { "1" } else { "0" }.into(),
    );
    env.insert(
        "VICTORY_EARLY_DEPTH".into(),
        if cfg.early_depth { "1" } else { "0" }.into(),
    );
    env.insert(
        "VICTORY_LEAVE_OUT".into(),
        "02384a60fda6f2d0,731a39171b568298".into(),
    );
    env.insert(
        "VICTORY_PIPELINE_BOOK".into(),
        if cfg.pipeline_binary_cache { "1" } else { "0" }.into(),
    );
    env.insert(
        "VICTORY_PIPELINE_WORKERS".into(),
        cfg.pipeline_workers.max(1).to_string(),
    );
    env.insert("VICTORY_PIPELINE_LOWEST".into(), "0".into());
    env.insert("VICTORY_PIPELINE_SLOW".into(), "0".into());

    env.insert(
        "VICTORY_HOST_WAVE".into(),
        if vendor == GpuVendor::Amd { "64" } else { "32" }.into(),
    );
    env.insert("VICTORY_SHADER_OPT".into(), "191".into());
    env.insert("VICTORY_PORT_CBV".into(), "0".into());

    // --- Upscalers & Frame Gen ---
    let rt_path = Path::new(&cfg.runtime_dir);
    let sl_primary = rt_path.join("nvidia-sdk").join("Streamline").join("bin").join("x64");
    let sl_alt = rt_path.join("dlss");
    let sl_dir = if sl_primary.join("sl.interposer.dll").is_file() || sl_primary.join("nvngx_dlss.dll").is_file() {
        sl_primary
    } else {
        sl_alt
    };
    let fx_primary = rt_path.join("amd-sdk").join("FidelityFX").join("bin");
    let fx_alt = rt_path.join("fsr");
    let fx_dir = if fx_primary.join("amd_fidelityfx_upscaler_dx12.dll").is_file()
        || fx_primary.join("amd_fidelityfx_framegeneration_dx12.dll").is_file()
    {
        fx_primary
    } else {
        fx_alt
    };

    let sl_ok = sl_dir.join("sl.interposer.dll").is_file() || sl_dir.join("nvngx_dlss.dll").is_file();
    let fsr_up_ok = fx_dir.join("amd_fidelityfx_upscaler_dx12.dll").is_file();
    let fsr_fg_ok = fx_dir.join("amd_fidelityfx_framegeneration_dx12.dll").is_file();

    if sl_ok {
        let sl_str = sl_dir.to_string_lossy().into_owned();
        env.insert("LARP_DLSS_PATH".into(), sl_str.clone());
        env.insert("LARP_STREAMLINE_DIR".into(), sl_str.clone());
        env.insert("VICTORY_STREAMLINE_DIR".into(), sl_str);
    }
    if fsr_up_ok || fsr_fg_ok {
        let fx_str = fx_dir.to_string_lossy().into_owned();
        env.insert("LARP_FSR_PATH".into(), fx_str.clone());
        env.insert("VICTORY_FIDELITYFX_DIR".into(), fx_str);
    }

    let up_arg = match cfg.upscaler {
        UpscalerChoice::Native => "off",
        UpscalerChoice::NvidiaDlss => {
            if sl_ok { "dlss" } else { "off" }
        }
        UpscalerChoice::AmdFsr => {
            if fsr_up_ok { "fsr" } else { "off" }
        }
        UpscalerChoice::Auto => {
            if vendor == GpuVendor::Nvidia && sl_ok {
                "dlss"
            } else if fsr_up_ok {
                "fsr"
            } else {
                "auto"
            }
        }
    };
    env.insert("LARP_UPSCALER".into(), up_arg.into());
    if cfg.upscaler != UpscalerChoice::Native {
        env.insert(
            "LARP_UPSCALER_SCALE".into(),
            cfg.upscale_quality.scale_arg().into(),
        );
    }
    env.insert("LARP_SHARPENING".into(), format!("{:.2}", cfg.sharpening));
    env.insert("LARP_REFLEX".into(), cfg.reflex_mode.clone());
    env.insert(
        "LARP_TEXTURE_DETAIL".into(),
        match cfg.texture_max_dim {
            0 => "full",
            1024 => "medium",
            _ => "high",
        }
        .into(),
    );

    if up_arg == "dlss" {
        env.insert("VICTORY_DLSS".into(), "1".into());
        env.insert("VICTORY_DLSS_MODE".into(), cfg.upscale_quality.dlss_arg().into());
    } else if up_arg == "fsr" {
        env.insert("VICTORY_PC_FSR".into(), "1".into());
        env.insert("VICTORY_DLSS_MODE".into(), cfg.upscale_quality.dlss_arg().into());
    }

    let resolved_fg = cfg.resolve_frame_gen(hw, sl_ok, fsr_fg_ok || fsr_up_ok);
    if resolved_fg.active {
        let mult_s = format!("{}x", resolved_fg.effective_mult);
        env.insert("LARP_FRAME_GENERATION".into(), mult_s);
        env.insert("LARP_FRAME_GENERATOR".into(), resolved_fg.engine_arg.into());
        env.insert("LARP_FG_BACKEND".into(), resolved_fg.engine_arg.into());
        env.insert(
            "LARP_FG_HUDLESS".into(),
            if cfg.hudless_fg { "1" } else { "0" }.into(),
        );
        if resolved_fg.engine_arg == "dlss" {
            env.insert("VICTORY_FRAMEGEN".into(), "1".into());
        } else if resolved_fg.engine_arg == "fsr" {
            env.insert("VICTORY_FSR_FRAMEGEN".into(), "1".into());
        }
        env.insert("VICTORY_FRAMEGEN_X".into(), resolved_fg.effective_mult.to_string());
    } else {
        env.insert("LARP_FRAME_GENERATION".into(), "off".into());
    }

    let fg_active = resolved_fg.active;
    let room_pct = if cfg.preset == HardwarePreset::XboxSeriesS || hw.is_8gb_tier() {
        82
    } else if fg_active && hw.vram_mb <= 11_000 {
        70
    } else if fg_active {
        80
    } else {
        88
    };
    env.insert("VICTORY_TEXTURE_ROOM_PERCENT".into(), room_pct.to_string());

    let controls_ini = cfg.write_controls_ini();
    let controls_str = controls_ini.to_string_lossy().into_owned();
    env.insert("LARP_CONTROLS_INI".into(), controls_str.clone());
    env.insert("VICTORY_KEYBINDS_FILE".into(), controls_str);
    let (larp_ctrl, legacy_mode) = match cfg.controls_mode {
        ControlsMode::GamepadOnly => ("pad", "gamepad"),
        ControlsMode::KeyboardMouse => {
            if cfg.use_both_inputs { ("auto", "both") } else { ("mnk", "kbm") }
        }
        ControlsMode::Auto => ("auto", "both"),
    };
    env.insert("LARP_CONTROLS".into(), larp_ctrl.into());
    env.insert("VICTORY_INPUT_MODE".into(), legacy_mode.into());
    env.insert(
        "VICTORY_MOUSE_SENS".into(),
        format!("{:.3}", cfg.mouse_sensitivity),
    );
    env.insert(
        "LARP_MOUSE_CAMERA_SENS".into(),
        format!("{:.3}", cfg.mouse_sensitivity),
    );
    env.insert(
        "VICTORY_MOUSE_INVERT_Y".into(),
        if cfg.invert_y { "1" } else { "0" }.into(),
    );
    if cfg.controls_mode == ControlsMode::KeyboardMouse && !cfg.use_both_inputs {
        env.insert("VICTORY_ONE_PAD".into(), "0".into());
    }

    env.insert(
        "LARP_FIRST_PERSON".into(),
        if cfg.mod_first_person { "1" } else { "0" }.into(),
    );
    if cfg.mod_direct_mouse {
        env.insert("LARP_MOUSE_CAMERA".into(), "direct".into());
    }
    env.insert(
        "LARP_MAP_MOUSE".into(),
        if cfg.mod_map_mouse { "1" } else { "0" }.into(),
    );
    env.insert("LARP_PROMPTS".into(), cfg.mod_prompts.clone());

    let mm_flag = if cfg.enable_mod_menu { "1" } else { "0" };
    env.insert("MIAMIVICE_MOD_MENU".into(), mm_flag.into());
    env.insert("MIVC_TRAINER".into(), mm_flag.into());
    env.insert("LARP_TRAINER".into(), mm_flag.into());

    let hold_flag = if cfg.skip_startup_pipeline_hold { "0" } else { "1" };
    let skip_hold = if cfg.skip_startup_pipeline_hold { "1" } else { "0" };
    env.insert("MIVC_HOLD_PIPELINES".into(), hold_flag.into());
    env.insert("LARP_HOLD_PIPELINES".into(), hold_flag.into());
    env.insert("MIVC_SKIP_HOLD".into(), skip_hold.into());
    env.insert("LARP_SKIP_HOLD".into(), skip_hold.into());
    env.insert("MIVC_AUDIO_LOCK".into(), "1".into());
    env.insert("LARP_AUDIO_LOCK".into(), "1".into());

    if cfg.dred {
        env.insert("VICTORY_D3D12_DRED".into(), "1".into());
        env.insert("LARP_D3D12_DRED".into(), "1".into());
    }
    if cfg.gpu_timing {
        env.insert("VICTORY_GPU_TIMING".into(), "1".into());
        env.insert("LARP_GPU_TIMING".into(), "1".into());
    }
    if cfg.timer_log {
        env.insert("VICTORY_TIMER_LOG".into(), "1".into());
    }

    let mivc_mirror: Vec<(String, String)> = env
        .iter()
        .filter_map(|(k, v): (&String, &String)| {
            k.strip_prefix("LARP_").map(|rest| (format!("MIVC_{rest}"), v.clone()))
        })
        .collect();
    for (k, v) in mivc_mirror {
        env.entry(k).or_insert(v);
    }

    env
}

pub fn spawn_preload(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    vendor: GpuVendor,
    worker: Arc<Mutex<WorkerState>>,
) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.paused = false;
        st.pre_pause_status.clear();
        st.active_task = ActiveTask::CompilingShaders;
        st.stop_mode = StopMode::None;
        st.clear_pending_shader_task = false;
        st.progress = 0.04;
        st.status = format!("Scanning & translating {} shaders...", vendor.label());
        st.push_log(format!("=== Compile All + Auto-Preload ({}) ===", vendor.label()));
    }

    std::thread::spawn(move || {
        let exe = effective_compiler_exe(&cfg);
        if !exe.is_file() {
            let msg = format!(
                "Missing compiler/runtime binary: {} (select MiamiVice or build `victory`)",
                exe.display()
            );
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.push_log(msg.clone());
            st.status = msg;
            st.busy = false;
            st.paused = false;
            st.active_task = ActiveTask::Idle;
            st.progress = 0.0;
            return;
        }

        let launch_after_this = worker.lock().unwrap_or_else(|e| e.into_inner()).launch_after_compile;
        let auto_preload = vendor == hw.vendor && !launch_after_this;

        if !launch_after_this {
            let (sl_ok, fsr_ok) = cfg.sdk_presence();
            let need_nv = !sl_ok && cfg.effective_vendor(&hw) == GpuVendor::Nvidia;
            let need_amd = !fsr_ok;
            if need_nv || need_amd {
                {
                    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_task = ActiveTask::InstallingSdk;
                    st.progress = 0.03;
                    st.status = "Fetching missing Upscaler SDKs (DLSS / FSR)...".into();
                    st.push_log("=== Fetching missing Upscaler SDKs ===");
                }
                if need_nv {
                    let ok = run_sdk_script(&cfg.runtime_dir, true, &worker, (0.03, 0.06));
                    if handle_worker_stop(&cfg, &worker) {
                        return;
                    }
                    if !ok {
                        worker.lock().unwrap_or_else(|e| e.into_inner()).push_log("[SDK] NVIDIA DLSS fetch failed or skipped — continuing.");
                    }
                }
                if need_amd {
                    let ok = run_sdk_script(&cfg.runtime_dir, false, &worker, (0.06, 0.09));
                    if handle_worker_stop(&cfg, &worker) {
                        return;
                    }
                    if !ok {
                        worker.lock().unwrap_or_else(|e| e.into_inner()).push_log("[SDK] AMD FSR 3 fetch failed or skipped — continuing.");
                    }
                }
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                st.active_task = ActiveTask::CompilingShaders;
                st.progress = 0.10;
                st.status = format!("Scanning & translating {} shaders...", vendor.label());
            }
        }

        let mut env = build_launch_env(&cfg, &hw, Some(vendor));
        let game_dir = effective_compiler_target(&cfg);
        env.insert(
            "VICTORY_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        env.insert(
            "MIVC_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        let work_dir = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(&cfg.runtime_dir));

        cfg.sync_game_xml();

        let shader_jobs = hw.logical_cpus.clamp(2, 12).to_string();
        let mut cmd = Command::new(&exe);
        cmd.current_dir(&work_dir)
            .arg("shaders")
            .args(shader_scan_targets(&game_dir))
            .arg("--jobs")
            .arg(&shader_jobs)
            .envs(&env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);

        let shader_status = stream_command(
            cmd,
            &worker,
            "Shader translation",
            if auto_preload { (0.10, 0.58) } else { (0.10, 0.98) },
            None,
        );

        if handle_worker_stop(&cfg, &worker) {
            return;
        }
        if !shader_status.is_some_and(|s| s.success()) {
            mark_worker_failed(
                &worker,
                "Shader compilation failed — check Logs in Others tab.",
                "Shader compilation failed.",
            );
            return;
        }

        if auto_preload {
            {
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                st.active_task = ActiveTask::WarmingPsos;
                st.progress = 0.60;
                st.status = format!("Auto-preloading {} PSOs (opens game briefly, auto-closes)...", vendor.label());
                st.push_log(format!("=== Auto-preloading & warming {} PSO pipelines ===", vendor.label()));
            }
            let mut warm_env = env.clone();
            for k in ["MIVC_PRELOAD", "MIAMIVICE_PRELOAD", "LARP_PRELOAD"] {
                warm_env.insert(k.into(), "1".into());
            }
            for k in ["MIVC_HOLD_PIPELINES", "MIAMIVICE_HOLD_PIPELINES", "LARP_HOLD_PIPELINES"] {
                warm_env.insert(k.into(), "1".into());
            }
            for k in ["MIVC_SKIP_HOLD", "MIAMIVICE_SKIP_HOLD", "LARP_SKIP_HOLD"] {
                warm_env.insert(k.into(), "0".into());
            }
            let warm_jobs = cfg.pipeline_workers.clamp(2, 8).to_string();
            let mut warm = Command::new(&exe);
            warm.current_dir(&work_dir)
                .arg("warm")
                .arg("--used")
                .arg("--jobs")
                .arg(&warm_jobs)
                .envs(&warm_env)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            hide_window(&mut warm);
            let warm_status = stream_command(warm, &worker, "Auto-Preload PSOs", (0.60, 0.99), None);

            if handle_worker_stop(&cfg, &worker) {
                return;
            }
            if !warm_status.is_some_and(|s| s.success()) {
                mark_worker_failed(
                    &worker,
                    "PSO preload failed — check Logs in Others tab.",
                    "PSO preload failed.",
                );
                return;
            }
        } else {
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.push_log(format!(
                "Note: {} Wave64 DXIL shaders compiled offline; PSO driver warm-up runs on an {} host GPU.",
                vendor.label(),
                vendor.label()
            ));
        }

        let fp = cfg.shader_source_fingerprint(&hw);
        let mut cleared = cfg.clone();
        cleared.pending_shader_task.clear();
        cleared.last_shader_fingerprint = fp.clone();
        let _ = cleared.save_json_only();

        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.progress = 1.0;
        st.busy = false;
        st.paused = false;
        st.pre_pause_status.clear();
        st.active_task = ActiveTask::Idle;
        st.clear_pending_shader_task = true;
        st.finished_shader_fingerprint = Some(fp);
        if st.launch_after_compile {
            st.launch_after_compile = false;
            st.launch_ready = true;
        }
        st.stats_dirty = true;
        st.toast_pending = Some(if auto_preload {
            format!("{} shaders & PSO preload complete!", vendor.label())
        } else {
            format!("{} shader cache ready!", vendor.label())
        });
        st.status = format!("{} shader & PSO cache ready!", vendor.label());
    });
}

/// Compiles all game shaders to DXIL without warming GPU PSOs.
pub fn spawn_compile_shaders_only(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    vendor: GpuVendor,
    worker: Arc<Mutex<WorkerState>>,
) {
    spawn_compile_shaders_inner(cfg, hw, vendor, worker, false);
}

fn spawn_compile_shaders_inner(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    vendor: GpuVendor,
    worker: Arc<Mutex<WorkerState>>,
    launch_after: bool,
) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.active_task = ActiveTask::CompilingShaders;
        st.stop_mode = StopMode::None;
        st.clear_pending_shader_task = false;
        st.progress = 0.04;
        st.status = format!("Compiling {} DXIL shaders...", vendor.label());
        st.push_log(format!("=== Compiling {} shaders (offline DXIL) ===", vendor.label()));
    }

    std::thread::spawn(move || {
        let exe = effective_compiler_exe(&cfg);
        if !exe.is_file() {
            let msg = format!("Missing compiler/runtime binary: {}", exe.display());
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.push_log(msg.clone());
            st.status = msg;
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            st.progress = 0.0;
            return;
        }
        let mut env = build_launch_env(&cfg, &hw, Some(vendor));
        let game_dir = effective_compiler_target(&cfg);
        env.insert(
            "VICTORY_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        let work_dir = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(&cfg.runtime_dir));
        let jobs = hw.logical_cpus.clamp(2, 12).to_string();

        let mut cmd = Command::new(&exe);
        cmd.current_dir(&work_dir)
            .arg("shaders")
            .args(shader_scan_targets(&game_dir))
            .arg("--jobs")
            .arg(&jobs)
            .envs(&env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);

        let compile_status = stream_command(cmd, &worker, "Shader Compiler", (0.04, 0.99), None);

        let stop = worker.lock().unwrap_or_else(|e| e.into_inner()).stop_mode;
        if stop != StopMode::None {
            if stop == StopMode::Cancel {
                let mut cleared = cfg.clone();
                cleared.pending_shader_task.clear();
                let _ = cleared.save_json_only();
            }
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            st.stats_dirty = true;
            if stop == StopMode::Pause {
                st.status = "Paused — progress saved (click Resume to continue).".into();
                st.toast_pending = Some("Paused — progress saved.".into());
            } else {
                st.clear_pending_shader_task = true;
                st.progress = 0.0;
                st.status = "Cancelled.".into();
                st.toast_pending = Some("Task cancelled.".into());
            }
            st.stop_mode = StopMode::None;
            return;
        }
        if !compile_status.is_some_and(|s| s.success()) {
            mark_worker_failed(
                &worker,
                "Shader compilation failed — check Logs in Others tab.",
                "Shader compilation failed.",
            );
            return;
        }

        let fp = cfg.shader_source_fingerprint(&hw);
        let mut cleared = cfg.clone();
        cleared.pending_shader_task.clear();
        cleared.last_shader_fingerprint = fp.clone();
        let _ = cleared.save_json_only();

        {
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.progress = 1.0;
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            st.clear_pending_shader_task = true;
            st.finished_shader_fingerprint = Some(fp);
            st.stats_dirty = true;
            st.toast_pending = Some(if launch_after {
                format!("{} shaders ready — launching game!", vendor.label())
            } else {
                format!("{} shader compilation finished!", vendor.label())
            });
            st.status = format!("{} shaders compiled!", vendor.label());
        }
        if launch_after {
            spawn_game(cleared, hw, worker);
        }
    });
}

/// Warms D3D12 PSO pipelines via `victory.exe warm` so the GPU driver cache matches `victory.exe`.
pub fn spawn_warm_psos_only(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    vendor: GpuVendor,
    used_only: bool,
    worker: Arc<Mutex<WorkerState>>,
) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.active_task = ActiveTask::WarmingPsos;
        st.stop_mode = StopMode::None;
        st.clear_pending_shader_task = false;
        st.progress = 0.05;
        st.status = format!(
            "Warming {} {} PSOs (opens game briefly, auto-closes)...",
            if used_only { "active" } else { "all" },
            vendor.label()
        );
        st.push_log(format!(
            "=== Warming {} {} PSOs via victory.exe ===",
            if used_only { "active" } else { "all" },
            vendor.label()
        ));
    }

    std::thread::spawn(move || {
        let exe = effective_compiler_exe(&cfg);
        if !exe.is_file() {
            let msg = format!("Missing compiler/runtime binary: {}", exe.display());
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.push_log(msg.clone());
            st.status = msg;
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            st.progress = 0.0;
            return;
        }
        let mut warm_env = build_launch_env(&cfg, &hw, Some(vendor));
        let game_dir = effective_compiler_target(&cfg);
        warm_env.insert(
            "VICTORY_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        warm_env.insert(
            "MIVC_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        for k in ["MIVC_PRELOAD", "MIAMIVICE_PRELOAD", "LARP_PRELOAD"] {
            warm_env.insert(k.into(), "1".into());
        }
        for k in ["MIVC_HOLD_PIPELINES", "MIAMIVICE_HOLD_PIPELINES", "LARP_HOLD_PIPELINES"] {
            warm_env.insert(k.into(), "1".into());
        }
        for k in ["MIVC_SKIP_HOLD", "MIAMIVICE_SKIP_HOLD", "LARP_SKIP_HOLD"] {
            warm_env.insert(k.into(), "0".into());
        }
        let work_dir = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(&cfg.runtime_dir));
        let jobs = cfg.pipeline_workers.clamp(2, 8).to_string();

        let mut cmd = Command::new(&exe);
        cmd.current_dir(&work_dir).arg("warm");
        if used_only {
            cmd.arg("--used");
        }
        cmd.arg("--jobs")
            .arg(&jobs)
            .envs(&warm_env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);

        let warm_status = stream_command(cmd, &worker, "PSO Warmup", (0.05, 0.99), None);

        let stop = worker.lock().unwrap_or_else(|e| e.into_inner()).stop_mode;
        if stop != StopMode::None {
            if stop == StopMode::Cancel {
                let mut cleared = cfg.clone();
                cleared.pending_shader_task.clear();
                let _ = cleared.save_json_only();
            }
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            st.stats_dirty = true;
            if stop == StopMode::Pause {
                st.status = "Paused — progress saved (click Resume to continue).".into();
                st.toast_pending = Some("Paused — progress saved.".into());
            } else {
                st.clear_pending_shader_task = true;
                st.progress = 0.0;
                st.status = "Cancelled.".into();
                st.toast_pending = Some("Task cancelled.".into());
            }
            st.stop_mode = StopMode::None;
            return;
        }
        if !warm_status.is_some_and(|s| s.success()) {
            mark_worker_failed(
                &worker,
                "PSO warm-up failed — check Logs in Others tab.",
                "PSO warm-up failed.",
            );
            return;
        }

        let mut cleared = cfg.clone();
        cleared.pending_shader_task.clear();
        let _ = cleared.save_json_only();

        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.progress = 1.0;
        st.busy = false;
        st.active_task = ActiveTask::Idle;
        st.clear_pending_shader_task = true;
        st.stats_dirty = true;
        st.toast_pending = Some(format!("{} PSO warm-up finished!", vendor.label()));
        st.status = format!("{} pipelines warmed!", vendor.label());
    });
}

/// Bundles latest runtime logs, launcher config, `settings.xml`, `crashes.log`, and hardware preflight summary into a `.zip`.
pub fn spawn_export_diagnostics(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    nv_stats: CacheStats,
    amd_stats: CacheStats,
    worker: Arc<Mutex<WorkerState>>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let diag_dir = Path::new(&cfg.runtime_dir).join("diagnostics");
        let stage_dir = diag_dir.join(format!("stage_{ts}"));
        let zip_path = diag_dir.join(format!("miamivice_diag_{ts}.zip"));

        let res: Result<PathBuf, String> = (|| {
            std::fs::create_dir_all(&stage_dir).map_err(|e| e.to_string())?;

            // 1. Hardware & cache summary
            let sys_txt = format!(
                "MiamiVice Launcher Diagnostics\n\
                 Version: {}\n\
                 GPU: {} ({} MB VRAM, DXR={})\n\
                 CPU: {} logical threads (AVX2={})\n\
                 RAM: {} MB\n\
                 Storage: {}\n\
                 Game Exe: {}\n\
                 Runtime Dir: {}\n\
                 Cache Root: {}\n\
                 Data Root: {}\n\
                 NVIDIA Cache: {} shaders ({:.1} MB, {} failed), {} warmed PSOs ({} early, {} slow, {} bad, {:.1} MB bin), {} textures ({:.1} MB)\n\
                 AMD Cache: {} shaders ({:.1} MB, {} failed), {} warmed PSOs ({} early, {} slow, {} bad, {:.1} MB bin), {} textures ({:.1} MB)\n",
                env!("CARGO_PKG_VERSION"),
                hw.gpu_name,
                hw.vram_mb,
                hw.dxr_supported,
                hw.logical_cpus,
                hw.avx2_supported,
                hw.total_ram_mb,
                hw.game_drive_label,
                cfg.game_exe,
                cfg.runtime_dir,
                cfg.cache_root,
                cfg.data_root,
                nv_stats.shader_files,
                nv_stats.shader_mb,
                nv_stats.failed_shaders,
                nv_stats.warmed_psos,
                nv_stats.early_psos,
                nv_stats.slow_psos,
                nv_stats.bad_psos,
                nv_stats.pso_lib_mb,
                nv_stats.texture_files,
                nv_stats.texture_mb,
                amd_stats.shader_files,
                amd_stats.shader_mb,
                amd_stats.failed_shaders,
                amd_stats.warmed_psos,
                amd_stats.early_psos,
                amd_stats.slow_psos,
                amd_stats.bad_psos,
                amd_stats.pso_lib_mb,
                amd_stats.texture_files,
                amd_stats.texture_mb,
            );
            let _ = std::fs::write(stage_dir.join("system_info.txt"), sys_txt);

            // 2. Launcher JSON config & in-game menu config
            let cfg_json = cfg.config_file_path();
            if cfg_json.is_file() {
                let _ = std::fs::copy(&cfg_json, stage_dir.join("miamivice_launcher.json"));
            }
            let menu_cfg = cfg.menu_file_path();
            if menu_cfg.is_file() {
                let _ = std::fs::copy(&menu_cfg, stage_dir.join("victory-settings.txt"));
            }

            // 3. settings.xml and crashes.log from save data root
            let settings_xml = Path::new(&cfg.data_root)
                .join("7952987A")
                .join("storage")
                .join("settings.xml");
            if settings_xml.is_file() {
                let _ = std::fs::copy(&settings_xml, stage_dir.join("settings.xml"));
            }
            let crashes_log = Path::new(&cfg.data_root)
                .join("7952987A")
                .join("crashes.log");
            if crashes_log.is_file() {
                let _ = std::fs::copy(&crashes_log, stage_dir.join("crashes.log"));
            }

            // 4. Latest 2 runtime session logs from %LOCALAPPDATA%\victory\logs
            if let Some(local) = std::env::var_os("LOCALAPPDATA") {
                let logs_dir = PathBuf::from(local).join("victory").join("logs");
                if let Ok(entries) = std::fs::read_dir(&logs_dir) {
                    let mut files: Vec<(SystemTime, PathBuf)> = entries
                        .flatten()
                        .filter_map(|e| {
                            let p = e.path();
                            if p.is_file() {
                                let m = e.metadata().ok()?.modified().ok()?;
                                Some((m, p))
                            } else {
                                None
                            }
                        })
                        .collect();
                    files.sort_by(|a, b| b.0.cmp(&a.0));
                    for (_, p) in files.into_iter().take(2) {
                        if let Some(name) = p.file_name() {
                            let _ = std::fs::copy(&p, stage_dir.join(name));
                        }
                    }
                }
            }

            // 5. Current in-launcher runtime log
            let ui_logs = worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .logs
                .join("\n");
            let _ = std::fs::write(stage_dir.join("launcher_console.log"), ui_logs);

            // 6. Compress into .zip via PowerShell Compress-Archive
            let ps = format!(
                "$ErrorActionPreference = 'Stop'\n\
                 Compress-Archive -Path '{}' -DestinationPath '{}' -Force",
                stage_dir.join("*").to_string_lossy().replace('\'', "''"),
                zip_path.to_string_lossy().replace('\'', "''"),
            );
            let encoded = encode_utf16_base64(&ps);
            let mut cmd = Command::new("powershell.exe");
            cmd.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &encoded,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
            hide_window(&mut cmd);
            let out = cmd.output().map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&stage_dir);
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    format!("Archive failed ({})", out.status)
                } else {
                    err
                });
            }
            Ok(zip_path)
        })();

        match res {
            Ok(zip) => {
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                let msg = format!("Diagnostics exported: {}", zip.display());
                st.push_log(format!("[Diag] {msg}"));
                st.toast_pending = Some(msg);
                if let Some(parent) = zip.parent() {
                    open_folder(parent);
                }
            }
            Err(err) => {
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                let msg = format!("Diagnostics export failed: {err}");
                st.push_log(format!("[Diag!] {msg}"));
                st.toast_pending = Some(msg);
            }
        }
        ctx.request_repaint();
    });
}

fn open_session_log_file() -> Option<(PathBuf, Arc<Mutex<std::fs::File>>)> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Temp"))
        .join("victory")
        .join("logs");
    std::fs::create_dir_all(&base).ok()?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let path = base.join(format!("miamivice-{ts}.log"));
    let file = std::fs::File::create(&path).ok()?;
    Some((path, Arc::new(Mutex::new(file))))
}

pub fn spawn_game(cfg: LauncherConfig, hw: HardwareInfo, worker: Arc<Mutex<WorkerState>>) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.active_task = ActiveTask::GameRunning;
        st.progress = 0.25;
        st.status = "Starting MiamiVice runtime...".into();
        st.push_log("=== Launching game ===");
    }

    std::thread::spawn(move || {
        let exe = victory_exe_path(&cfg);
        if !exe.is_file() {
            let msg = format!("Missing runtime binary: {}", exe.display());
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.push_log(msg.clone());
            st.status = msg;
            st.busy = false;
            st.active_task = ActiveTask::Idle;
            return;
        }
        let env = build_launch_env(&cfg, &hw, None);
        let console_arg = if cfg.effective_console_series_x() {
            "series-x"
        } else {
            "series-s"
        };
        let log_sink = open_session_log_file();
        if let Some((ref path, _)) = log_sink {
            worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_log(format!("Log file: {}", path.display()));
        }

        if cfg.preload_before_launch {
            let game_dir = Path::new(&cfg.game_exe)
                .parent()
                .unwrap_or_else(|| Path::new(&cfg.game_exe));
            let mut pre = Command::new(&exe);
            pre.current_dir(&cfg.runtime_dir)
                .arg("shaders")
                .args(shader_scan_targets(game_dir))
                .envs(&env)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            hide_window(&mut pre);
            stream_command(
                pre,
                &worker,
                "Preload",
                (0.05, 0.90),
                log_sink.as_ref().map(|(_, f)| Arc::clone(f)),
            );
        }

        cfg.sync_game_xml();

        let mut cmd = Command::new(&exe);
        cmd.current_dir(&cfg.runtime_dir)
            .arg("run")
            .arg(&cfg.game_exe)
            .arg("--console")
            .arg(console_arg)
            .arg("--execute");
        if cfg.mod_skip_intro {
            cmd.arg("--").arg("-skipToIIS");
        }
        cmd.envs(&env)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hide_window(&mut cmd);

        {
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.progress = 1.0;
            st.status = format!("Running · {} · {}", cfg.preset.short_label(), cfg.resolution.label());
        }
        stream_command(
            cmd,
            &worker,
            "Game",
            (0.0, 1.0),
            log_sink.as_ref().map(|(_, f)| Arc::clone(f)),
        );

        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 0.0;
        st.stats_dirty = true;
        st.status = "Game session ended.".into();
    });
}

pub fn spawn_sdk_fetch(runtime_dir: String, is_nvidia: bool, worker: Arc<Mutex<WorkerState>>) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.active_task = ActiveTask::InstallingSdk;
        st.progress = 0.3;
        st.status = if is_nvidia {
            "Fetching NVIDIA Streamline DLSS SDK..."
        } else {
            "Fetching AMD FidelityFX FSR 3 SDK..."
        }
        .into();
    }
    std::thread::spawn(move || {
        let _ = run_sdk_script(&runtime_dir, is_nvidia, &worker, (0.3, 0.98));
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = false;
        st.paused = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 1.0;
        st.status = "SDK check finished.".into();
    });
}

fn format_eta(cur: f32, total: f32, tail: &str) -> String {
    let secs = tail
        .trim()
        .strip_suffix('s')
        .unwrap_or(tail.trim())
        .trim()
        .parse::<f32>()
        .ok();
    let Some(elapsed) = secs else {
        return String::new();
    };
    if cur <= 0.0 || elapsed <= 0.0 || cur >= total {
        return String::new();
    }
    let rem = (((total - cur) / (cur / elapsed)).round().max(0.0)) as u64;
    if rem >= 3600 {
        format!(" (ETA ~{}h {}m)", rem / 3600, (rem % 3600) / 60)
    } else if rem >= 60 {
        format!(" (ETA ~{}m {}s)", rem / 60, rem % 60)
    } else {
        format!(" (ETA ~{rem}s)")
    }
}

fn parse_progress_fraction(line: &str) -> Option<(f32, String)> {
    let trimmed = line.trim();
    // Pattern 1: "14000 shaders in the cache, 406 s"
    if let Some((num_part, rest)) = trimmed.split_once(" shaders in the cache")
        && let Ok(n) = num_part.trim().parse::<f32>()
    {
        let frac = (n / 25_765.0).clamp(0.0, 1.0);
        let eta = rest.split_once(',').map(|(_, t)| format_eta(n, 25_765.0, t)).unwrap_or_default();
        return Some((frac, format!("Compiling shaders: {} / 25,765{eta}", n as u32)));
    }
    // Pattern 1b: "warm-up      4000 shaders so far, 12 s"
    if let Some((_, rest)) = trimmed.split_once("warm-up")
        && let Some((num_part, tail)) = rest.split_once(" shaders so far")
        && let Ok(n) = num_part.trim().parse::<f32>()
    {
        let frac = (n / 25_765.0).clamp(0.0, 1.0);
        let eta = tail.split_once(',').map(|(_, t)| format_eta(n, 25_765.0, t)).unwrap_or_default();
        return Some((frac, format!("Compiling shaders: {} / 25,765{eta}", n as u32)));
    }
    // Pattern 2: "3000 of 83564, 387 s"
    if let Some((lhs, rhs_all)) = trimmed.split_once(" of ")
        && let Ok(cur) = lhs.trim().parse::<f32>()
        && let Some((total_str, tail)) = rhs_all.split_once(',')
        && let Ok(total) = total_str.trim().parse::<f32>()
        && total > 0.0
    {
        let frac = (cur / total).clamp(0.0, 1.0);
        let eta = format_eta(cur, total, tail);
        return Some((frac, format!("Warming PSOs: {} / {}{eta}", cur as u32, total as u32)));
    }
    // Pattern 3: preload/warm tracing milestones from victory.exe stderr.
    if trimmed.contains("preload done") {
        return Some((1.0, "Preload complete — saving PSO cache...".into()));
    }
    if trimmed.contains("every queued one is made") {
        return Some((0.92, "Flushing warmed PSO cache to disk...".into()));
    }
    if trimmed.contains("creations in earlier runs are queued") {
        return Some((0.25, "Preloading listed PSO pipelines...".into()));
    }
    if trimmed.contains("host pipeline workers: started") {
        return Some((0.12, "Compiling GPU PSO pipelines (Auto-Preload)...".into()));
    }
    None
}

/// Suspends or resumes an active background worker process tree in-place without losing progress.
pub fn toggle_pause_worker(worker: &Arc<Mutex<WorkerState>>) {
    let (pid, currently_paused) = {
        let st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if !st.busy || st.active_task == ActiveTask::GameRunning {
            return;
        }
        (st.active_pid, st.paused)
    };
    let Some(pid) = pid else {
        return;
    };
    if currently_paused {
        win_proc::resume_tree(pid);
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.paused = false;
        let restored = std::mem::take(&mut st.pre_pause_status);
        st.status = if restored.is_empty() {
            "Resumed.".into()
        } else {
            restored
        };
        st.toast_pending = Some("Task resumed.".into());
        st.push_log("[Task] Resumed process.");
    } else if win_proc::suspend_tree(pid) {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.paused = true;
        if st.pre_pause_status.is_empty() {
            st.pre_pause_status = st.status.clone();
        }
        st.status = format!("Paused at {:.0}% — click Play to resume", st.progress * 100.0);
        st.toast_pending = Some("Paused — click Play to resume.".into());
        st.push_log("[Task] Paused process (progress preserved in memory).");
    }
}

/// Cancels or pauses an active background worker process.
pub fn stop_worker_process(worker: &Arc<Mutex<WorkerState>>, pause: bool) {
    if pause {
        toggle_pause_worker(worker);
        return;
    }
    let pid = {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if !st.busy {
            return;
        }
        st.paused = false;
        st.pre_pause_status.clear();
        st.launch_after_compile = false;
        st.launch_ready = false;
        st.stop_mode = StopMode::Cancel;
        st.active_pid
    };
    if let Some(pid) = pid {
        let _ = win_proc::resume_tree(pid);
        let mut kill = Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &pid.to_string()]);
        hide_window(&mut kill);
        let _ = kill.spawn();
    }
}

/// Terminates any active or paused non-game worker child process on launcher exit.
pub fn terminate_worker_on_exit(worker: &Arc<Mutex<WorkerState>>) {
    let pid = {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if !st.busy || st.active_task == ActiveTask::GameRunning {
            return;
        }
        st.stop_mode = if st.paused { StopMode::Pause } else { StopMode::Cancel };
        st.active_pid
    };
    if let Some(pid) = pid {
        let _ = win_proc::resume_tree(pid);
        let mut kill = Command::new("taskkill");
        kill.args(["/F", "/T", "/PID", &pid.to_string()]);
        hide_window(&mut kill);
        let _ = kill.output();
    }
}

/// Spawns `cmd`, streams stdout/stderr logs and progress, joins reader threads, and returns exit status.
fn stream_command(
    mut cmd: Command,
    worker: &Arc<Mutex<WorkerState>>,
    tag: &str,
    range: (f32, f32),
    file_sink: Option<Arc<Mutex<std::fs::File>>>,
) -> Option<std::process::ExitStatus> {
    match cmd.spawn() {
        Ok(mut child) => {
            if let Ok(mut st) = worker.lock() {
                st.active_pid = Some(child.id());
            }
            let out_handle = child.stdout.take().map(|stdout| {
                let w = Arc::clone(worker);
                let t = tag.to_string();
                let sink = file_sink.clone();
                std::thread::spawn(move || {
                    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                        if let Some(ref f) = sink
                            && let Ok(mut fh) = f.lock()
                        {
                            let _ = writeln!(fh, "{line}");
                        }
                        let mut st = w.lock().unwrap_or_else(|e| e.into_inner());
                        if !st.paused
                            && let Some((frac, status)) = parse_progress_fraction(&line)
                        {
                            st.progress = range.0 + frac * (range.1 - range.0);
                            st.status = status;
                        }
                        st.push_log(format!("[{t}] {line}"));
                    }
                })
            });
            let err_handle = child.stderr.take().map(|stderr| {
                let w = Arc::clone(worker);
                let t = tag.to_string();
                let sink = file_sink.clone();
                std::thread::spawn(move || {
                    for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                        if let Some(ref f) = sink
                            && let Ok(mut fh) = f.lock()
                        {
                            let _ = writeln!(fh, "{line}");
                        }
                        let mut st = w.lock().unwrap_or_else(|e| e.into_inner());
                        if !st.paused
                            && let Some((frac, status)) = parse_progress_fraction(&line)
                        {
                            st.progress = range.0 + frac * (range.1 - range.0);
                            st.status = status;
                        }
                        st.push_log(format!("[{t}!] {line}"));
                    }
                })
            });
            let wait_res = child.wait();
            if let Some(h) = out_handle {
                let _ = h.join();
            }
            if let Some(h) = err_handle {
                let _ = h.join();
            }
            match wait_res {
                Ok(status) => {
                    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_pid = None;
                    st.push_log(format!("[{tag}] exited with {status}"));
                    Some(status)
                }
                Err(err) => {
                    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_pid = None;
                    st.push_log(format!("[{tag}] wait error: {err}"));
                    None
                }
            }
        }
        Err(err) => {
            worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_log(format!("[{tag}] failed to spawn: {err}"));
            None
        }
    }
}

fn encode_utf16_base64(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b2 & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn create_desktop_shortcut(cfg: &LauncherConfig) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let icon = Path::new(&cfg.runtime_dir).join("miamivice.ico");
    let icon_loc = if icon.is_file() {
        icon.to_string_lossy().into_owned()
    } else {
        exe.to_string_lossy().into_owned()
    };
    let ps = format!(
        "$ErrorActionPreference = 'Stop'\n\
         $d = [Environment]::GetFolderPath('Desktop')\n\
         if ([string]::IsNullOrWhiteSpace($d)) {{ $d = Join-Path $env:USERPROFILE 'Desktop' }}\n\
         $lnk = Join-Path $d 'MiamiVice.lnk'\n\
         $w = New-Object -ComObject WScript.Shell\n\
         $s = $w.CreateShortcut($lnk)\n\
         $s.TargetPath = '{}'\n\
         $s.WorkingDirectory = '{}'\n\
         $s.IconLocation = '{}'\n\
         $s.Save()\n\
         if (-not (Test-Path -LiteralPath $lnk)) {{ throw 'Shortcut write failed' }}\n\
         Write-Output $lnk",
        exe.to_string_lossy().replace('\'', "''"),
        cfg.runtime_dir.replace('\'', "''"),
        icon_loc.replace('\'', "''")
    );
    let encoded = encode_utf16_base64(&ps);
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Ok(p)
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("PowerShell exited with {}", out.status)
        } else {
            err
        })
    }
}

pub fn spawn_desktop_shortcut(
    cfg: LauncherConfig,
    worker: Arc<Mutex<WorkerState>>,
    ctx: egui::Context,
) {
    std::thread::spawn(move || {
        match create_desktop_shortcut(&cfg) {
            Ok(path) => {
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                let msg = format!("Desktop shortcut created: {path}");
                st.status = msg.clone();
                st.toast_pending = Some(msg);
                st.shortcut_result = Some(Ok(path.clone()));
                st.push_log(format!("[Shortcut] Created {path}"));
            }
            Err(err) => {
                let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                let msg = format!("Shortcut error: {err}");
                st.status = msg.clone();
                st.toast_pending = Some(msg);
                st.shortcut_result = Some(Err(err.clone()));
                st.push_log(format!("[Shortcut!] Error: {err}"));
            }
        }
        ctx.request_repaint();
    });
}

pub fn open_folder(path: &Path) {
    let _ = Command::new("explorer.exe").arg(path).spawn();
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn pause_and_resume_preserve_worker_process() {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", "ping -n 6 127.0.0.1 >nul"]);
        hide_window(&mut cmd);
        let mut child = cmd.spawn().expect("spawn test child");
        let pid = child.id();

        let worker = Arc::new(Mutex::new(WorkerState {
            busy: true,
            active_task: ActiveTask::CompilingShaders,
            active_pid: Some(pid),
            progress: 0.42,
            status: "Compiling shaders: 10000 / 25,765".into(),
            ..Default::default()
        }));

        toggle_pause_worker(&worker);
        {
            let st = worker.lock().unwrap();
            assert!(st.busy);
            assert!(st.paused);
            assert!((st.progress - 0.42).abs() < 1e-4);
            assert!(st.status.contains("Paused"));
        }
        assert!(child.try_wait().unwrap().is_none());

        toggle_pause_worker(&worker);
        {
            let st = worker.lock().unwrap();
            assert!(st.busy);
            assert!(!st.paused);
            assert_eq!(st.status, "Compiling shaders: 10000 / 25,765");
        }
        assert!(child.try_wait().unwrap().is_none());

        let _ = child.kill();
        let _ = child.wait();
    }

    #[test]
    fn shader_scan_targets_skips_bulk_ttpf_packs() {
        let dir = std::env::temp_dir().join(format!("mivc_scan_test_{}", std::process::id()));
        let ttdb = dir.join("data").join("ttdb");
        let _ = std::fs::create_dir_all(&ttdb);
        let shaders = dir.join("shaders.rpf");
        let exe = dir.join("game_scarlett_master.exe");
        let dll = dir.join("XboxBvhBuilder.dll");
        let ttpf = ttdb.join("ttdb_terrain_0_7.ttpf");
        std::fs::write(&shaders, b"x").unwrap();
        std::fs::write(&exe, b"x").unwrap();
        std::fs::write(&dll, b"x").unwrap();
        std::fs::write(&ttpf, b"x").unwrap();

        let targets = shader_scan_targets(&dir);
        assert_eq!(targets[0], shaders);
        assert_eq!(targets[1], exe);
        assert!(targets.contains(&dll));
        assert!(!targets.contains(&ttpf));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
