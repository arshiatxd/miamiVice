// --- Process & Cache Utilities ---

use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn hide_window(cmd: &mut Command) {
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
}

use crate::config::{
    ControlsMode, DisplayMode, FRAME_LOCK_MAX_CAP, FRAME_LOCK_VSYNC,
    LauncherConfig, UpscalerChoice,
};
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::win_proc;

/// Summarized shader, PSO, and texture cache file counts and sizes.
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

/// Identifies the currently executing background launcher worker operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveTask {
    #[default]
    Idle,
    GameRunning,
    CompilingShaders,
    WarmingPsos,
    InstallingSdk,
    BuildingLayout,
    UnpackingArchives,
}

/// Indicates whether a stop request pauses or cancels the active worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StopMode {
    #[default]
    None,
    Pause,
    Cancel,
}

/// Shared worker progress, pause status, logs, and completion signals.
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
    let mut driver_hashes = std::fs::read_to_string(pipe_dir.join("warm-done.txt"))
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
    if warmed_psos == 0
        && let Ok(top) = std::fs::read_dir(&pipe_dir)
    {
        let mut blob_dir_revs = 0usize;
        for entry in top.flatten() {
            let path = entry.path();
            let is_blob_dir = path.is_dir()
                && entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("blobs"));
            if !is_blob_dir {
                continue;
            }
            let mut count = 0usize;
            let mut stack = vec![path];
            while let Some(dir) = stack.pop() {
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for sub in rd.flatten() {
                        if let Ok(ft) = sub.file_type() {
                            if ft.is_file() {
                                count += 1;
                            } else if ft.is_dir() {
                                stack.push(sub.path());
                            }
                        }
                    }
                }
            }
            if count > 0 {
                warmed_psos += count;
                blob_dir_revs += 1;
            }
        }
        if driver_hashes == 0 && blob_dir_revs > 0 {
            driver_hashes = blob_dir_revs;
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

pub fn runtime_exe_path(cfg: &LauncherConfig) -> PathBuf {
    let profile = if cfg.use_diag_build { "diag" } else { "release" };
    let candidates = if cfg.use_diag_build {
        [
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join(profile)
                .join("MiamiViceRuntime.exe"),
            Path::new(&cfg.runtime_dir).join("MiamiViceRuntime-diag.exe"),
            Path::new(&cfg.runtime_dir).join("MiamiViceRuntime.exe"),
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join(profile)
                .join("victory.exe"),
            Path::new(&cfg.runtime_dir).join("victory-diag.exe"),
            Path::new(&cfg.runtime_dir).join("victory.exe"),
        ]
    } else {
        [
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join("dist")
                .join("MiamiViceRuntime.exe"),
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join(profile)
                .join("MiamiViceRuntime.exe"),
            Path::new(&cfg.runtime_dir).join("MiamiViceRuntime.exe"),
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join("dist")
                .join("victory.exe"),
            Path::new(&cfg.runtime_dir)
                .join("target")
                .join(profile)
                .join("victory.exe"),
            Path::new(&cfg.runtime_dir).join("victory.exe"),
        ]
    };
    if let Some(found) = candidates.iter().find(|p| p.is_file()) {
        return found.clone();
    }
    candidates.into_iter().next().unwrap()
}

pub fn logs_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Temp"))
        .join("MiamiVice")
        .join("logs")
}

#[derive(Debug, Clone)]
pub struct ExternalMod {
    pub display_name: String,
    pub folder: String,
    pub path: PathBuf,
    pub enabled: bool,
    pub size_bytes: u64,
    pub modified_secs: u64,
    pub pe_version: Option<String>,
}

pub fn mods_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("mods")
}

pub fn scan_external_mods(runtime_dir: &str) -> Vec<ExternalMod> {
    let rt = Path::new(runtime_dir);
    let roots = [
        ("mods", rt.join("mods")),
        ("plugins", rt.join("plugins")),
        ("scripthook/shvi/plugins", rt.join("scripthook").join("shvi").join("plugins")),
    ];
    let mut out = Vec::new();
    for (folder, dir) in roots {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            let (display_name, enabled) = if lower.ends_with(".dll") || lower.ends_with(".asi") {
                (name, true)
            } else if lower
                .strip_suffix(".disabled")
                .is_some_and(|s| s.ends_with(".dll") || s.ends_with(".asi"))
            {
                (name[..name.len() - ".disabled".len()].to_owned(), false)
            } else {
                continue;
            };
            let meta = std::fs::metadata(&p).ok();
            let size_bytes = meta.as_ref().map_or(0, std::fs::Metadata::len);
            let modified_secs = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::SystemTime::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let pe_version = crate::file_track::cached_pe_version(&p)
                .map(|v| v.preferred().to_owned());
            out.push(ExternalMod {
                display_name,
                folder: folder.to_owned(),
                path: p,
                enabled,
                size_bytes,
                modified_secs,
                pe_version,
            });
        }
    }
    out.sort_by(|a, b| {
        a.folder
            .cmp(&b.folder)
            .then_with(|| a.display_name.to_ascii_lowercase().cmp(&b.display_name.to_ascii_lowercase()))
    });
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
    runtime_exe_path(cfg)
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

/// Toast shown once a run when the runtime stops writing the texture store.
const STORE_PAUSED_TOAST: &str =
    "Texture store paused: the cache drive has under 6 GB free. Free some space or move the Cache Folder.";

/// The runtime's log line for texture store writes paused at the free-space floor.
fn is_store_paused_line(line: &str) -> bool {
    line.contains("dstorage store") && line.contains("writes paused")
}

/// Hard-links (else copies) legacy `nvngx_*.dll` files into `dlss\` when it lacks `nvngx_dlss.dll`, so one model folder holds every DLL.
fn link_legacy_nvngx(legacy: &Path, target: &Path) {
    if target.join("nvngx_dlss.dll").is_file() || !legacy.join("nvngx_dlss.dll").is_file() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(legacy) else {
        return;
    };
    let _ = std::fs::create_dir_all(target);
    for e in entries.flatten() {
        let name = e.file_name();
        let lower = name.to_string_lossy().to_ascii_lowercase();
        if !matches!(lower.as_str(), "nvngx_dlss.dll" | "nvngx_dlssg.dll" | "nvngx_dlssd.dll") {
            continue;
        }
        let dst = target.join(&name);
        if dst.exists() {
            continue;
        }
        if std::fs::hard_link(e.path(), &dst).is_err() {
            let _ = std::fs::copy(e.path(), &dst);
        }
    }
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

    env.insert(
        "MIVC_GAME_DIR".into(),
        game_dir.to_string_lossy().into_owned(),
    );
    env.insert(
        "MIVC_CACHE_DIR".into(),
        cache_dir.to_string_lossy().into_owned(),
    );
    env.insert("MIVC_DATA_DIR".into(), cfg.data_root.clone());
    // A seed list shipped beside the runtime: an empty cache makes the pipelines play draws first.
    let seed = Path::new(&cfg.runtime_dir).join("pipeline-seed").join(vendor.cache_subdir());
    let played = ssd_pipelines_dir(cfg, hw, vendor).unwrap_or_else(|| cache_dir.join("pipelines"));
    refresh_pipeline_seed(&played, &seed);
    if seed.join("drawn-pipelines.txt").is_file() {
        env.insert("MIVC_PIPELINE_SEED_DIR".into(), seed.to_string_lossy().into_owned());
    }
    if let Some(dir) = ssd_pipelines_dir(cfg, hw, vendor) {
        let _ = std::fs::create_dir_all(&dir);
        env.insert("MIVC_PIPELINE_CACHE_DIR".into(), dir.to_string_lossy().into_owned());
    }

    let is_borderless = cfg.display_mode == DisplayMode::Borderless;
    env.insert("MIVC_DISPLAY_MODE".into(), if is_borderless { "borderless" } else { "windowed" }.into());

    let res_str = cfg.resolution.env_str();
    env.insert("MIVC_RESOLUTION".into(), res_str.clone());

    let fps_env = if cfg.frame_lock > FRAME_LOCK_MAX_CAP {
        "1000".to_owned()
    } else if cfg.frame_lock == FRAME_LOCK_VSYNC {
        "60".to_owned()
    } else {
        cfg.frame_lock.clamp(1, 1000).to_string()
    };
    env.insert("MIVC_FRAME_RATE".into(), fps_env);

    let no_tearing = !cfg.allow_tearing || cfg.frame_lock == FRAME_LOCK_VSYNC;
    env.insert("MIVC_NO_TEARING".into(), if no_tearing { "1" } else { "0" }.into());

    if cfg.thin_threads > 0 {
        env.insert("MIVC_SUBRENDER_WORKERS".into(), cfg.thin_threads.to_string());
    }

    let hdd_flag = if cfg.dstorage_hdd_io { "1" } else { "0" };
    let ds_workers = if cfg.dstorage_workers > 0 {
        cfg.dstorage_workers.clamp(1, 16) as usize
    } else if cfg.dstorage_hdd_io {
        (hw.logical_cpus / 3).clamp(2, 4)
    } else {
        (hw.logical_cpus / 2).clamp(4, 8)
    };
    env.insert("MIVC_DSTORAGE_WORKERS".into(), ds_workers.to_string());
    let storage_base = crate::config::StorageBase::from_kinds(
        if cfg.dstorage_hdd_io {
            crate::gpu::StorageKind::Hdd7200
        } else {
            crate::gpu::StorageKind::NvmeSsd
        },
        if cfg.ssd_shaders_enabled || !cfg.dstorage_hdd_io {
            crate::gpu::StorageKind::NvmeSsd
        } else {
            crate::gpu::StorageKind::Hdd7200
        },
    );
    env.insert("MIVC_STORAGE_CLASS".into(), storage_base.runtime_class().into());
    env.insert("MIVC_DSTORAGE_HDD_MODE".into(), hdd_flag.into());
    env.insert("MIVC_DSTORAGE_HDD_ELEVATOR".into(), hdd_flag.into());
    if cfg.dstorage_hdd_io {
        // Bound rotational concurrency and coalesce nearby ranges so cutscenes & real-time audio never crackle.
        let conc = cfg.hdd_concurrency.clamp(1, 8);
        let qd = cfg.hdd_overlapped_qd.clamp(1, 63);
        let gap_kb = cfg.hdd_merge_gap_kb.clamp(64, 2048);
        let cache_mb = cfg.hdd_cache_mb.clamp(512, 8192);
        env.insert("MIVC_DSTORAGE_HDD_CONCURRENCY".into(), conc.to_string());
        env.insert("MIVC_DSTORAGE_HDD_OVERLAPPED_QD".into(), qd.to_string());
        env.insert("MIVC_DSTORAGE_HDD_MERGE_GAP_KB".into(), gap_kb.to_string());
        env.insert("MIVC_DSTORAGE_HDD_FLAGS".into(), "none".into());
        env.insert("MIVC_DSTORAGE_HDD_CACHE_MB".into(), cache_mb.to_string());
        env.insert("MIVC_HDD_AUDIO_PLAIN".into(), "1".into());
        env.insert("MIVC_HDD_AUDIO_GUARD".into(), "1".into());
        env.insert("MIVC_HDD_PREFETCH".into(), if cfg.hdd_prefetch { "1" } else { "0" }.into());
    }
    env.insert("MIVC_DSTORAGE_STAGING_MB".into(), cfg.dstorage_staging_mb.to_string());
    if hw.is_16gb_or_less() {
        env.insert("MIVC_HOST_RAM_FLOOR_MB".into(), "768".into());
    }
    // Auto releases unasked PSOs on <=16 GB systems so pipeline workers never stall UI/interiors.
    let keep = match cfg.keep_drawn_pipelines {
        crate::config::TriState::On => Some("1"),
        crate::config::TriState::Off => Some("0"),
        crate::config::TriState::Auto => hw.is_16gb_or_less().then_some("0"),
    };
    if let Some(v) = keep {
        env.insert("MIVC_KEEP_DRAWN_PIPELINES".into(), v.into());
    }
    if cfg.pipeline_ram_floor_mb > 0 {
        env.insert("MIVC_PIPELINE_RAM_FLOOR_MB".into(), cfg.pipeline_ram_floor_mb.min(8192).to_string());
    } else if hw.is_16gb_or_less() {
        env.insert("MIVC_PIPELINE_RAM_FLOOR_MB".into(), "1024".into());
    }
    let kept_mips = if cfg.kept_mips_mb > 0 {
        cfg.kept_mips_mb
    } else {
        crate::config::auto_kept_mips_mb_for(hw)
    };
    if kept_mips > 0 {
        env.insert("MIVC_KEPT_MIPS_MB".into(), kept_mips.to_string());
    }
    if cfg.texture_store_cap_gb > 0 {
        env.insert("MIVC_DSTORAGE_CACHE_GB".into(), cfg.texture_store_cap_gb.to_string());
    }
    if !cfg.hdd_layout_enabled {
        env.insert("MIVC_HDD_LAYOUT".into(), "0".into());
    }
    if cfg.zlib_unpack_enabled && !cfg.zlib_unpack_dir.trim().is_empty() {
        env.insert("MIVC_ZLIB_UNPACK_DIR".into(), cfg.zlib_unpack_dir.trim().to_owned());
    }
    if !cfg.ssd_shaders_enabled {
        env.insert("MIVC_SHADERS_COPY".into(), "0".into());
    }
    if cfg.shader_replace_enabled {
        let sr_dir = Path::new(&cfg.runtime_dir).join("shader-replace");
        if sr_dir.is_dir() {
            let sr_str = sr_dir.to_string_lossy().into_owned();
            env.insert("MIVC_SHADER_REPLACE".into(), sr_str.clone());
        }
    } else {
    }

    let blobs_flag = if cfg.pipeline_binary_cache { "1" } else { "0" };
    env.insert("MIVC_PIPELINE_BLOBS".into(), blobs_flag.into());
    let workers_str = cfg.pipeline_workers.max(1).to_string();
    env.insert("MIVC_PIPELINE_WORKERS".into(), workers_str.clone());
    env.insert("MIVC_PRELOAD_THREADS".into(), workers_str.clone());
    if let Some(smooth) = cfg.effective_pipeline_smooth(hw) {
        env.insert("MIVC_PIPELINE_SMOOTH".into(), if smooth { "1" } else { "0" }.into());
        if smooth {
            env.insert("MIVC_PIPELINE_WAIT_MS".into(), "8".into());
        }
    }

    // --- Upscalers & Frame Gen ---
    let rt_path = Path::new(&cfg.runtime_dir);
    let sl_legacy = rt_path.join("nvidia-sdk").join("Streamline").join("bin").join("x64");
    let dlss_new = rt_path.join("dlss");
    let sl_new = rt_path.join("streamline");
    link_legacy_nvngx(&sl_legacy, &dlss_new);
    let dlss_dir = if dlss_new.join("nvngx_dlss.dll").is_file() {
        dlss_new.clone()
    } else if sl_legacy.join("nvngx_dlss.dll").is_file() {
        sl_legacy.clone()
    } else {
        dlss_new.clone()
    };
    let sl_dir = if sl_new.join("sl.interposer.dll").is_file() {
        sl_new
    } else if sl_legacy.join("sl.interposer.dll").is_file() {
        sl_legacy
    } else {
        dlss_dir.clone()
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

    let sl_ok = sl_dir.join("sl.interposer.dll").is_file() || dlss_dir.join("nvngx_dlss.dll").is_file();
    let fsr_up_ok = fx_dir.join("amd_fidelityfx_upscaler_dx12.dll").is_file();
    let fsr_fg_ok = fx_dir.join("amd_fidelityfx_framegeneration_dx12.dll").is_file();

    if sl_ok {
        env.insert("MIVC_DLSS_PATH".into(), dlss_dir.to_string_lossy().into_owned());
        env.insert("MIVC_STREAMLINE_DIR".into(), sl_dir.to_string_lossy().into_owned());
    }
    if fsr_up_ok || fsr_fg_ok {
        let fx_str = fx_dir.to_string_lossy().into_owned();
        env.insert("MIVC_FSR_PATH".into(), fx_str);
    }

    let xess_up_ok = crate::xess::upscaler_installed(&cfg.runtime_dir);
    let up_arg = match cfg.upscaler {
        UpscalerChoice::Native => "off",
        UpscalerChoice::NvidiaDlss => {
            if sl_ok { "dlss" } else { "off" }
        }
        UpscalerChoice::AmdFsr => {
            if fsr_up_ok { "fsr" } else { "off" }
        }
        UpscalerChoice::IntelXess => {
            if xess_up_ok { "xess" } else { "off" }
        }
        UpscalerChoice::Auto => {
            // The card in the PC decides: an AMD or Intel card on the NVIDIA cache route gets no DLSS.
            if hw.vendor == GpuVendor::Nvidia && sl_ok {
                "dlss"
            } else if fsr_up_ok {
                "fsr"
            } else {
                "auto"
            }
        }
    };
    // `auto` (neither DLSS nor FSR found) is the runtime's own default: not sent, since the in-game option
    // takes no such value and logged a warning for it.
    if up_arg != "auto" {
        env.insert("MIVC_UPSCALER".into(), up_arg.into());
    }
    if up_arg == "xess" {
        // The runtime loads libxess.dll from this folder (the SDK fetched in Performance > Upscaler SDKs).
        env.insert("MIVC_XESS_PATH".into(), crate::xess::dir(&cfg.runtime_dir).to_string_lossy().into_owned());
    }
    if cfg.upscaler != UpscalerChoice::Native {
        env.insert(
            "MIVC_UPSCALER_SCALE".into(),
            cfg.upscale_quality.scale_arg().into(),
        );
    }
    env.insert("MIVC_SHARPENING".into(), format!("{:.2}", cfg.sharpening));
    // DLSS render preset: unset means each mode's own (runtime `dlss::preset_for`).
    let dlss_preset = cfg.dlss_preset.trim();
    if !dlss_preset.is_empty() && !dlss_preset.eq_ignore_ascii_case("auto") {
        env.insert("MIVC_DLSS_PRESET".into(), dlss_preset.to_ascii_uppercase());
    }
    env.insert("MIVC_REFLEX".into(), cfg.reflex_mode.clone());
    if let Some(v) = cfg.postfx_depth_of_field.env_flag() {
        env.insert("MIVC_DEPTH_OF_FIELD".into(), v.into());
    }
    if let Some(v) = cfg.postfx_aim_vignette.env_flag() {
        env.insert("MIVC_AIM_VIGNETTE".into(), v.into());
    }
    // AMD-only options: sent only when the card is AMD's, so a setting saved on one PC does nothing on another.
    if hw.vendor == crate::gpu::GpuVendor::Amd {
        env.insert("MIVC_ANTILAG2".into(), if cfg.amd_antilag2 { "1" } else { "0" }.into());
        env.insert("MIVC_FSR_FG_PROXY".into(), if cfg.amd_fsr_fg_proxy { "1" } else { "0" }.into());
    }
    if hw.vendor == crate::gpu::GpuVendor::Amd || up_arg == "fsr" {
        let fsr_ver = cfg.amd_fsr_version.trim();
        if !fsr_ver.is_empty() && !fsr_ver.eq_ignore_ascii_case("auto") {
            env.insert("MIVC_FSR_VERSION".into(), fsr_ver.to_owned());
        }
        let fsr_fg_ver = cfg.amd_fsr_fg_version.trim();
        if !fsr_fg_ver.is_empty() && !fsr_fg_ver.eq_ignore_ascii_case("auto") {
            env.insert("MIVC_FSR_FG_VERSION".into(), fsr_fg_ver.to_owned());
        }
        if let Some(v) = cfg.amd_fsr_auto_exposure.env_flag() {
            env.insert("MIVC_FSR_AUTO_EXPOSURE".into(), v.into());
        }
    }
    env.insert(
        "MIVC_TEXTURE_DETAIL".into(),
        ["full", "1 level down", "2 levels down"][usize::from(crate::config::texture_detail_levels(cfg.texture_max_dim))]
            .into(),
    );

    // CPU world draw/density scales and low-stutter engine threading toggles.
    env.insert("MIVC_DRAW_SCALE".into(), format!("{:.2}", cfg.draw_scale.clamp(0.20, 1.50)));
    env.insert("MIVC_CROWD_DENSITY".into(), format!("{:.2}", cfg.crowd_density.clamp(0.0, 1.50)));
    env.insert("MIVC_TRAFFIC_DENSITY".into(), format!("{:.2}", cfg.traffic_density.clamp(0.0, 1.50)));
    env.insert("MIVC_OPT_RECORD_PRIORITY".into(), if cfg.opt_record_priority { "1" } else { "0" }.into());
    env.insert("MIVC_LASTING_LIVE_WAIT_MS".into(), cfg.lasting_live_wait_ms.clamp(10, 10_000).to_string());
    env.insert("MIVC_OPUS_ASYNC".into(), if cfg.opus_async { "1" } else { "0" }.into());
    env.insert("MIVC_TEXTURE_AT_CACHE".into(), "1".into());

    let resolved_fg = cfg.resolve_frame_gen(hw, sl_ok, fsr_fg_ok || fsr_up_ok);
    if resolved_fg.active && resolved_fg.engine_arg == "xess" {
        // Intel's swap chain generates and paces itself; the layer's own generator stays off.
        env.insert("MIVC_FRAME_GENERATION".into(), "off".into());
        env.insert("MIVC_XESS_FG".into(), resolved_fg.effective_mult.to_string());
        env.insert("MIVC_XESS_PATH".into(), crate::xess::dir(&cfg.runtime_dir).to_string_lossy().into_owned());
    } else if resolved_fg.active {
        let mult_s = format!("{}x", resolved_fg.effective_mult);
        env.insert("MIVC_FRAME_GENERATION".into(), mult_s);
        env.insert("MIVC_FRAME_GENERATOR".into(), resolved_fg.engine_arg.into());
        let sl_runtime_ok = ["sl.interposer.dll", "sl.common.dll", "sl.dlss_g.dll", "sl.reflex.dll", "sl.pcl.dll"]
            .iter()
            .all(|f| sl_dir.join(f).is_file());
        let backend = if resolved_fg.engine_arg == "dlss" && sl_runtime_ok {
            "streamline"
        } else {
            resolved_fg.engine_arg
        };
        env.insert("MIVC_FG_BACKEND".into(), backend.into());
        env.insert(
            "MIVC_FG_HUDLESS".into(),
            if cfg.hudless_fg { "1" } else { "0" }.into(),
        );
    } else {
        env.insert("MIVC_FRAME_GENERATION".into(), "off".into());
    }

    // RTX 20/30: `dlssg_sm86` runs DLSS FG and optional DLSS SR speed-up.
    let sm86_fg = resolved_fg.active && resolved_fg.engine_arg == "dlss" && cfg.dlssg_sm86_ready(hw);
    let sm86_sr = up_arg == "dlss" && cfg.dlssg_sm86_sr_ready(hw);
    if sm86_fg || sm86_sr {
        let dir = crate::sm86::dir(&cfg.runtime_dir);
        let generated = sm86_fg.then(|| resolved_fg.effective_mult.saturating_sub(1).max(1));
        let sr = if sm86_sr { crate::sm86::sr_ini_mode(&cfg.dlssg_sm86_sr) } else { "Off" };
        let _ = crate::sm86::write_settings(&dir, generated, sr);
        env.insert("MIVC_DLSSG_SM86".into(), dir.to_string_lossy().into_owned());
    } else {
        env.insert("MIVC_DLSSG_SM86".into(), "0".into());
    }

    let controls_ini = cfg.write_controls_ini();
    let controls_str = controls_ini.to_string_lossy().into_owned();
    env.insert("MIVC_CONTROLS_INI".into(), controls_str);
    let mivc_ctrl = match cfg.controls_mode {
        ControlsMode::GamepadOnly => "pad",
        ControlsMode::KeyboardMouse => {
            if cfg.use_both_inputs { "auto" } else { "mnk" }
        }
        ControlsMode::Auto => "auto",
    };
    env.insert("MIVC_CONTROLS".into(), mivc_ctrl.into());
    env.insert("MIVC_MOUSE_SENS".into(), format!("{:.3}", cfg.mouse_sensitivity));
    env.insert("MIVC_MOUSE_CAMERA_SENS".into(), format!("{:.3}", cfg.mouse_sensitivity));
    env.insert("MIVC_MOUSE_INVERT_Y".into(), if cfg.invert_y { "1" } else { "0" }.into());
    env.insert(
        "MIVC_VEHICLE_AUTO_CENTER".into(),
        if cfg.keybinds.vehicle_auto_center { "1" } else { "0" }.into(),
    );
    env.insert(
        "MIVC_KEYBOARD_DRIVING".into(),
        if cfg.keybinds.drive_ws_triggers { "1" } else { "0" }.into(),
    );
    env.insert(
        "MIVC_WHEEL_SCROLL_INVERT".into(),
        if cfg.keybinds.wheel_invert { "1" } else { "0" }.into(),
    );

    let fp_mod = if cfg.mod_first_person { "1" } else { "0" };
    env.insert("MIVC_FIRST_PERSON_MOD".into(), fp_mod.into());
    if cfg.mod_direct_mouse {
        env.insert("MIVC_MOUSE_CAMERA".into(), "direct".into());
    }
    env.insert(
        "MIVC_MAP_MOUSE".into(),
        if cfg.mod_map_mouse { "1" } else { "0" }.into(),
    );
    env.insert("MIVC_PROMPTS".into(), prompts_value(&cfg.mod_prompts, cfg.controls_mode).into());
    env.insert("MIVC_PS_INPUT".into(), cfg.ps_input_mode.trim().to_ascii_lowercase());
    env.insert("MIVC_DS_TRIGGERS".into(), if cfg.ds_triggers { "1" } else { "0" }.into());
    env.insert("MIVC_DS_TRIGGER_STRENGTH".into(), cfg.ds_trigger_strength.trim().to_ascii_lowercase());
    let lightbar_val = match cfg.ds_lightbar_mode.trim().to_ascii_lowercase().as_str() {
        "custom" => format!("{},{},{}", cfg.ds_lightbar_rgb[0], cfg.ds_lightbar_rgb[1], cfg.ds_lightbar_rgb[2]),
        other => other.to_owned(),
    };
    env.insert("MIVC_DS_LIGHTBAR".into(), lightbar_val);
    env.insert(
        "MIVC_DS_LIGHTBAR_BRIGHTNESS".into(),
        cfg.ds_lightbar_brightness.min(100).to_string(),
    );
    env.insert("MIVC_DS_HAPTICS_USB".into(), if cfg.ds_haptics_usb { "1" } else { "0" }.into());

    env.insert("MIVC_DYNAMIC_WEATHER".into(), dynamic_weather_value(&cfg.dynamic_weather).into());
    if crate::modcatalog::is_on(&cfg.runtime_dir, "scripthook") {
        env.insert("MIVC_SCRIPTHOOK".into(), "1".into());
    }
    let coop_mode = cfg.coop_mode.trim().to_ascii_lowercase();
    if matches!(coop_mode.as_str(), "host" | "join") {
        env.insert("MIVC_COOP_MODE".into(), coop_mode);
        if !cfg.coop_join_target.trim().is_empty() {
            env.insert("MIVC_COOP_ADDR".into(), cfg.coop_join_target.trim().to_owned());
        }
    } else {
        env.insert("MIVC_COOP_MODE".into(), "off".into());
    }
    let coop_port = if cfg.coop_port == 0 { 27777 } else { cfg.coop_port };
    env.insert("MIVC_COOP_PORT".into(), coop_port.to_string());
    if !cfg.coop_player_name.trim().is_empty() {
        env.insert("MIVC_COOP_NAME".into(), cfg.coop_player_name.trim().to_owned());
    }
    if let Ok(pin) = cfg.coop_pin.trim().parse::<u16>() {
        env.insert("MIVC_COOP_PIN".into(), pin.to_string());
    }
    env.insert("MIVC_COOP_SYNC_WORLD".into(), if cfg.coop_sync_world { "1" } else { "0" }.into());
    env.insert("MIVC_COOP_FRIENDLY_FIRE".into(), if cfg.coop_friendly_fire { "1" } else { "0" }.into());
    let _ = crate::modcatalog::apply_kerosene_keys(&cfg.runtime_dir);
    let _ = crate::modcatalog::apply_vise_menu_settings(&cfg.runtime_dir);
    if !cfg.mod_loader_enabled {
        env.insert("MIVC_NO_MODS".into(), "1".into());
    }

    let hold_flag = if cfg.skip_startup_pipeline_hold { "0" } else { "1" };
    let skip_hold = if cfg.skip_startup_pipeline_hold { "1" } else { "0" };
    env.insert("MIVC_HOLD_PIPELINES".into(), hold_flag.into());
    env.insert("MIVC_SKIP_HOLD".into(), skip_hold.into());
    env.insert("MIVC_AUDIO_LOCK".into(), "1".into());

    if cfg.dred {
        env.insert("MIVC_D3D12_DRED".into(), "1".into());
    }
    if cfg.gpu_timing {
        env.insert("MIVC_GPU_TIMING".into(), "1".into());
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
                "Missing compiler/runtime binary: {} (select MiamiVice or build `MiamiViceRuntime`)",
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
            // DLSS files only for an NVIDIA card (an Intel card also takes the NVIDIA cache route).
            let need_nv = !sl_ok && hw.vendor == GpuVendor::Nvidia;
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
            // Compile All reads the whole game folder; the scan index skips unchanged files.
            .arg(&game_dir)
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
            for k in ["MIVC_PRELOAD"] {
                warm_env.insert(k.into(), "1".into());
            }
            for k in ["MIVC_HOLD_PIPELINES"] {
                warm_env.insert(k.into(), "1".into());
            }
            for k in ["MIVC_SKIP_HOLD"] {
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
            "MIVC_GAME_DIR".into(),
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
            .arg(&game_dir)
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

/// Warms D3D12 PSO pipelines via `MiamiViceRuntime.exe warm` so the GPU driver cache matches `MiamiViceRuntime.exe`.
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
            "=== Warming {} {} PSOs via MiamiViceRuntime.exe ===",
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
            "MIVC_GAME_DIR".into(),
            game_dir.to_string_lossy().into_owned(),
        );
        for k in ["MIVC_PRELOAD"] {
            warm_env.insert(k.into(), "1".into());
        }
        for k in ["MIVC_HOLD_PIPELINES"] {
            warm_env.insert(k.into(), "1".into());
        }
        for k in ["MIVC_SKIP_HOLD"] {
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
fn diagnostics_files(cfg: &LauncherConfig, logs: &Path) -> Vec<(PathBuf, String)> {
    let ini = cfg.engine_settings_ini_path();
    let mut files = vec![
        (cfg.config_file_path(), "miamivice_launcher.json".to_owned()),
        (ini.clone(), "settings.ini".to_owned()),
        (ini.with_file_name("menu_style.ini"), "menu_style.ini".to_owned()),
        (cfg.game_settings_xml_path(), "settings.xml".to_owned()),
        (ini.with_file_name("crashes.log"), "crashes.log".to_owned()),
        (Path::new(&cfg.data_root).join("stalls.log"), "stalls.log".to_owned()),
        (
            Path::new(&cfg.runtime_dir)
                .join("mfg")
                .join("dlssg_sm86")
                .join("dlssg_sm86")
                .join("logs")
                .join("dlssg_sm86.log"),
            "dlssg_sm86.log".to_owned(),
        ),
    ];
    let mut recent: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(logs)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with("miamivice-") && n.ends_with(".log")))
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in recent.into_iter().take(2) {
        if let Some(name) = p.file_name() {
            files.push((p.clone(), name.to_string_lossy().into_owned()));
        }
    }
    files.retain(|(p, _)| p.is_file());
    files
}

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

            for (src, name) in diagnostics_files(&cfg, &logs_dir()) {
                let _ = std::fs::copy(&src, stage_dir.join(name));
            }

            let ui_logs = worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .logs
                .join("\n");
            let _ = std::fs::write(stage_dir.join("launcher_console.log"), ui_logs);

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
    let base = logs_dir();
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
        let exe = runtime_exe_path(&cfg);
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
        let mut log_sink = open_session_log_file();
        let log_path = log_sink.as_ref().map(|(p, _)| p.clone());
        if let Some(ref path) = log_path {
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
        if let Some((_, file_arc)) = log_sink.take()
            && let Ok(mut fh) = file_arc.lock()
        {
            let _ = fh.flush();
        }

        cfg.sync_game_xml();

        let mut cmd = Command::new(&exe);
        cmd.current_dir(&cfg.runtime_dir)
            .arg("run")
            .arg(&cfg.game_exe)
            .arg("--console")
            .arg(console_arg)
            .arg("--execute");
        if cfg.stream_budget_mb > 0 {
            cmd.arg("--stream-budget").arg(cfg.stream_budget_mb.to_string());
        }
        if cfg.mod_skip_intro {
            cmd.arg("--").arg("-skipToIIS");
        }
        cmd.envs(&env);
        hide_window(&mut cmd);

        {
            let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
            st.progress = 1.0;
            st.status = format!("Running · {} · {}", cfg.preset.short_label(), cfg.resolution.label());
        }
        run_game_with_log_tail(cmd, &worker, log_path.as_deref());

        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 0.0;
        st.stats_dirty = true;
        st.status = "Game session ended.".into();
    });
}

/// `MIVC_DYNAMIC_WEATHER` from the setting: `on` or `off` as given, `auto` otherwise.
pub fn dynamic_weather_value(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "on" => "on",
        "off" => "off",
        _ => "auto",
    }
}

/// Resolves `MIVC_PROMPTS`, forcing keyboard keycaps when KeyboardOnly mode is active.
pub fn prompts_value(raw: &str, mode: ControlsMode) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "keys" | "keycaps" | "keyboard" | "kb" => "keys",
        "xbox" => "xbox",
        "playstation" | "ps" | "dualsense" => "playstation",
        _ if mode == ControlsMode::KeyboardMouse => "keys",
        _ => "auto",
    }
}

#[cfg(test)]
mod prompts_value_tests {
    use super::{ControlsMode, prompts_value};

    #[test]
    fn auto_prompts_follow_the_launcher_controls() {
        assert_eq!(prompts_value("auto", ControlsMode::KeyboardMouse), "keys");
        assert_eq!(prompts_value("auto", ControlsMode::GamepadOnly), "auto");
        assert_eq!(prompts_value("auto", ControlsMode::Auto), "auto");
        assert_eq!(prompts_value("xbox", ControlsMode::KeyboardMouse), "xbox");
        assert_eq!(prompts_value("playstation", ControlsMode::GamepadOnly), "playstation");
        assert_eq!(prompts_value("keys", ControlsMode::GamepadOnly), "keys");
    }
}

/// Returns `<ssd>:\miamivice-cache\<vendor>\pipelines` when moving pipelines off an HDD cache.
pub fn ssd_pipelines_dir_for(
    enabled: bool,
    cache_root: &str,
    cache_is_hdd: bool,
    fastest_ssd: Option<char>,
    vendor_sub: &str,
) -> Option<PathBuf> {
    let ssd = fastest_ssd?.to_ascii_uppercase();
    let cache_letter = cache_root.trim().chars().next().map(|c| c.to_ascii_uppercase());
    (enabled && cache_is_hdd && cache_letter != Some(ssd))
        .then(|| PathBuf::from(format!(r"{ssd}:\miamivice-cache")).join(vendor_sub).join("pipelines"))
}

/// [`ssd_pipelines_dir_for`] for the saved settings; reads the cache folder's drive type.
pub fn ssd_pipelines_dir(cfg: &LauncherConfig, hw: &HardwareInfo, vendor: GpuVendor) -> Option<PathBuf> {
    if !cfg.pipelines_on_ssd {
        return None;
    }
    let cache_is_hdd = crate::gpu::detect_storage_type(&cfg.cache_root).0;
    ssd_pipelines_dir_for(true, &cfg.cache_root, cache_is_hdd, hw.fastest_ssd, vendor.cache_subdir())
}

#[cfg(test)]
mod ssd_pipelines_tests {
    use super::ssd_pipelines_dir_for;
    use std::path::PathBuf;

    #[test]
    fn pipelines_move_only_from_a_hard_drive_to_another_ssd() {
        assert_eq!(
            ssd_pipelines_dir_for(true, r"F:\ggs\cacge", true, Some('c'), "nvidia"),
            Some(PathBuf::from(r"C:\miamivice-cache\nvidia\pipelines"))
        );
        assert_eq!(ssd_pipelines_dir_for(false, r"F:\ggs\cacge", true, Some('C'), "nvidia"), None);
        assert_eq!(ssd_pipelines_dir_for(true, r"F:\ggs\cacge", false, Some('C'), "nvidia"), None);
        assert_eq!(ssd_pipelines_dir_for(true, r"C:\cache", true, Some('C'), "amd"), None);
        assert_eq!(ssd_pipelines_dir_for(true, r"F:\ggs\cacge", true, None, "amd"), None);
    }
}

/// The least drawn pipelines a history needs to become the seed list (the title screen alone
/// draws a handful; the cold run of 12-12 recorded 3).
const SEED_MIN_DRAWN: usize = 200;

/// Refreshes `<runtime>/pipeline-seed/<vendor>` if the current pipeline history is larger.
pub fn refresh_pipeline_seed(pipelines: &Path, seed: &Path) -> bool {
    let lines = |p: &Path| {
        std::fs::read_to_string(p).map(|s| s.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0)
    };
    let have = lines(&pipelines.join("drawn-pipelines.txt"));
    if have < SEED_MIN_DRAWN || have <= lines(&seed.join("drawn-pipelines.txt")) {
        return false;
    }
    if std::fs::create_dir_all(seed).is_err() {
        return false;
    }
    let mut ok = true;
    // Drawn last: a copy cut short is retried at the next start.
    for f in ["dispatched-pipelines.txt", "drawn-pipelines.txt"] {
        let src = pipelines.join(f);
        if src.is_file() {
            ok &= std::fs::copy(&src, seed.join(f)).is_ok();
        }
    }
    ok
}

#[cfg(test)]
mod pipeline_seed_tests {
    use super::refresh_pipeline_seed;

    #[test]
    fn only_a_larger_played_history_becomes_the_seed() {
        let root = std::env::temp_dir().join(format!("mivc-seed-launcher-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (played, seed) = (root.join("pipelines"), root.join("seed"));
        std::fs::create_dir_all(&played).unwrap();
        let keys = |n: usize| (0..n).map(|i| format!("{i:032x}\n")).collect::<String>();
        // The title screen alone: too few.
        std::fs::write(played.join("drawn-pipelines.txt"), keys(3)).unwrap();
        assert!(!refresh_pipeline_seed(&played, &seed));
        std::fs::write(played.join("drawn-pipelines.txt"), keys(900)).unwrap();
        std::fs::write(played.join("dispatched-pipelines.txt"), keys(40)).unwrap();
        assert!(refresh_pipeline_seed(&played, &seed));
        assert!(seed.join("dispatched-pipelines.txt").is_file());
        // A smaller history (a cleared cache) does not replace it.
        std::fs::write(played.join("drawn-pipelines.txt"), keys(500)).unwrap();
        assert!(!refresh_pipeline_seed(&played, &seed));
        assert_eq!(std::fs::read_to_string(seed.join("drawn-pipelines.txt")).unwrap().lines().count(), 900);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// The cache folder the runtime uses for the active GPU vendor.
pub fn launcher_cache_dir(cfg: &LauncherConfig, hw: &HardwareInfo) -> PathBuf {
    Path::new(&cfg.cache_root).join(cfg.effective_vendor(hw).cache_subdir())
}

/// What `<cache>/hdd-layout/status.txt` says about the HDD layout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LayoutStatus {
    /// `none` (no load recorded), `recorded`, `planned`, `building`, `partial`,
    /// `built`, `checked`, `outdated`, `off` or `failed`.
    pub state: String,
    pub total_mb: u64,
    pub needed_mb: u64,
    pub built_mb: u64,
    pub ranges: u64,
    pub files: u64,
    pub note: String,
    /// Whether the layout folder exists (Undo has something to remove).
    pub exists: bool,
}

pub fn parse_layout_status(text: &str) -> LayoutStatus {
    let mut s = LayoutStatus::default();
    for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
        let n = || v.trim().parse::<u64>().unwrap_or(0);
        match k.trim() {
            "state" => s.state = v.trim().to_owned(),
            "total_mb" => s.total_mb = n(),
            "needed_mb" => s.needed_mb = n(),
            "built_mb" => s.built_mb = n(),
            "ranges" => s.ranges = n(),
            "files" => s.files = n(),
            "note" => s.note = v.trim().to_owned(),
            _ => {}
        }
    }
    s
}

pub fn read_layout_status(cache_dir: &Path) -> LayoutStatus {
    let dir = cache_dir.join("hdd-layout");
    let mut s = parse_layout_status(&std::fs::read_to_string(dir.join("status.txt")).unwrap_or_default());
    s.exists = dir.is_dir();
    if s.state.is_empty() {
        s.state = if cache_dir.join("load-prefetch.bin").is_file() { "recorded" } else { "none" }.into();
    }
    s
}

/// One line of `<cache>/load-times.txt`: a run's time to the world's first frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadTime {
    pub ms: u64,
    pub hdd: bool,
    pub layout: bool,
    pub read_mb: u64,
}

pub fn parse_load_times(text: &str) -> Vec<LoadTime> {
    text.lines()
        .filter_map(|l| {
            let (mut ms, mut hdd, mut layout, mut read_mb) = (None, None, false, 0);
            for tok in l.split_whitespace() {
                match tok.split_once('=') {
                    Some(("ms", v)) => ms = v.parse().ok(),
                    Some(("hdd", v)) => hdd = Some(v == "1"),
                    Some(("layout", v)) => layout = v == "1",
                    Some(("read_mb", v)) => read_mb = v.parse().unwrap_or(0),
                    _ => {}
                }
            }
            Some(LoadTime {
                ms: ms?,
                hdd: hdd?,
                layout,
                read_mb,
            })
        })
        .collect()
}

pub fn read_load_times(cache_dir: &Path) -> Vec<LoadTime> {
    parse_load_times(&std::fs::read_to_string(cache_dir.join("load-times.txt")).unwrap_or_default())
}

fn avg_load_secs(times: &[LoadTime], pick: impl Fn(&LoadTime) -> bool) -> Option<(f64, usize)> {
    let picked: Vec<u64> = times.iter().filter(|t| pick(t)).map(|t| t.ms).collect();
    (!picked.is_empty()).then(|| (picked.iter().sum::<u64>() as f64 / picked.len() as f64 / 1000.0, picked.len()))
}

/// Average load to the world over the last 20 runs, by HDD order and layout.
pub fn load_time_summary(times: &[LoadTime]) -> Option<String> {
    let recent = &times[times.len().saturating_sub(20)..];
    let parts: Vec<String> = [
        ("HDD order on", avg_load_secs(recent, |t| t.hdd && !t.layout)),
        ("HDD order off", avg_load_secs(recent, |t| !t.hdd && !t.layout)),
        ("with layout", avg_load_secs(recent, |t| t.layout)),
    ]
    .into_iter()
    .filter_map(|(name, avg)| avg.map(|(secs, n)| format!("{name} {secs:.1} s ({n} runs)")))
    .collect();
    (!parts.is_empty()).then(|| format!("Load to world, average: {}", parts.join(" · ")))
}

const LAYOUT_TAG: &str = "HDD Layout";

/// The runtime's last result line for a layout action (stdout summary or stderr error).
fn last_layout_line(logs: &[String]) -> Option<String> {
    logs.iter().rev().take(80).find_map(|l| {
        let rest = l
            .strip_prefix("[HDD Layout] ")
            .or_else(|| l.strip_prefix("[HDD Layout!] "))?;
        (rest.starts_with("hdd layout") || rest.starts_with("Error")).then(|| rest.to_owned())
    })
}

/// Runs `MiamiViceRuntime hdd-layout <action>` (`plan`, `build`, `verify`, `undo`).
pub fn spawn_hdd_layout(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    action: &'static str,
    worker: Arc<Mutex<WorkerState>>,
) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.paused = false;
        st.stop_mode = StopMode::None;
        st.active_task = ActiveTask::BuildingLayout;
        st.progress = 0.02;
        st.status = match action {
            "build" => "Building HDD layout...",
            "verify" => "Checking HDD layout hashes...",
            "undo" => "Removing HDD layout...",
            _ => "Checking space for the HDD layout...",
        }
        .into();
        st.push_log(format!("=== HDD Layout: {action} ==="));
    }
    std::thread::spawn(move || {
        let exe = runtime_exe_path(&cfg);
        let summary = if exe.is_file() {
            let env = build_launch_env(&cfg, &hw, None);
            let mut cmd = Command::new(&exe);
            cmd.current_dir(&cfg.runtime_dir)
                .arg("hdd-layout")
                .arg(action)
                .envs(&env)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            hide_window(&mut cmd);
            let status = stream_command(cmd, &worker, LAYOUT_TAG, (0.02, 0.99), None);
            let st = worker.lock().unwrap_or_else(|e| e.into_inner());
            last_layout_line(&st.logs).unwrap_or_else(|| match status {
                Some(s) if s.success() => "HDD layout: done.".into(),
                _ => "HDD layout: the runtime stopped with an error.".into(),
            })
        } else {
            format!("Missing runtime binary: {}", exe.display())
        };
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = false;
        st.paused = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 0.0;
        st.stats_dirty = true;
        st.status = summary.clone();
        st.toast_pending = Some(summary);
    });
}

/// One archive in the game folder, for the unpack checklist.
#[derive(Clone, Debug, Default)]
pub struct UnpackArchive {
    /// The path as the runtime compares it (lower case, backslashes).
    pub key: String,
    pub path: String,
    /// The path under the game folder.
    pub name: String,
    pub size_mb: u64,
    /// Zlib requests recorded for it, and the MB they inflate to.
    pub recorded: u64,
    pub recorded_mb: u64,
    /// `built` or `outdated` when it is unpacked in the chosen folder.
    pub state: String,
    pub unpacked_mb: u64,
}

/// A path as the runtime's unpack files name it.
pub fn unpack_key(path: &str) -> String {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    p.replace('/', "\\").to_lowercase()
}

fn read_tab_lines(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.split('\t').map(str::to_owned).collect())
        .collect()
}

fn find_rpfs(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if depth > 0 {
                find_rpfs(&p, depth - 1, out);
            }
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("rpf")) {
            out.push(p);
        }
    }
}

/// The folder holding the game executable.
pub fn unpack_game_folder(cfg: &LauncherConfig) -> Option<PathBuf> {
    let exe = cfg.game_exe.trim();
    if exe.is_empty() {
        return None;
    }
    Path::new(exe).parent().map(Path::to_path_buf).filter(|d| d.is_dir())
}

/// The game's shaders.rpf, if it is there.
pub fn unpack_shaders_rpf(cfg: &LauncherConfig) -> Option<PathBuf> {
    unpack_game_folder(cfg).map(|d| d.join("shaders.rpf")).filter(|p| p.is_file())
}

/// Lists game `.rpf` archives (excluding `shaders.rpf`) with recorded zlib read stats.
pub fn scan_unpack_archives(cfg: &LauncherConfig, cache_dir: &Path) -> Vec<UnpackArchive> {
    let Some(game) = unpack_game_folder(cfg) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    find_rpfs(&game, 3, &mut files);
    let recorded: std::collections::HashMap<String, (u64, u64)> = read_tab_lines(&cache_dir.join("zlib-reads.txt"))
        .into_iter()
        .filter_map(|c| {
            let n = c.get(1)?.parse::<u64>().ok()?;
            let bytes = c.get(3)?.parse::<u64>().ok()?;
            Some((unpack_key(c.first()?), (n, bytes.div_ceil(1 << 20))))
        })
        .collect();
    let dir = cfg.zlib_unpack_dir.trim();
    let unpacked: std::collections::HashMap<String, (String, u64)> = if dir.is_empty() {
        std::collections::HashMap::new()
    } else {
        read_tab_lines(&Path::new(dir).join("status.txt"))
            .into_iter()
            .filter_map(|c| Some((unpack_key(c.first()?), (c.get(1)?.clone(), c.get(3)?.parse::<u64>().ok()?))))
            .collect()
    };
    let mut list: Vec<UnpackArchive> = files
        .into_iter()
        .filter(|p| !p.file_name().is_some_and(|n| n.eq_ignore_ascii_case("shaders.rpf")))
        .map(|p| {
            let path = p.to_string_lossy().into_owned();
            let key = unpack_key(&path);
            let (recorded, recorded_mb) = recorded.get(&key).copied().unwrap_or_default();
            let (state, unpacked_mb) = unpacked.get(&key).cloned().unwrap_or_default();
            UnpackArchive {
                name: p.strip_prefix(&game).map_or_else(|_| path.clone(), |r| r.display().to_string()),
                size_mb: std::fs::metadata(&p).map_or(0, |m| m.len() >> 20),
                key,
                path,
                recorded,
                recorded_mb,
                state,
                unpacked_mb,
            }
        })
        .collect();
    list.sort_by(|a, b| b.recorded_mb.cmp(&a.recorded_mb).then(b.size_mb.cmp(&a.size_mb)));
    list
}

/// One line on the unpack folder, the shader copy and the recording.
pub fn unpack_summary(cfg: &LauncherConfig, cache_dir: &Path) -> String {
    let dir = cfg.zlib_unpack_dir.trim();
    let mut parts = Vec::new();
    if dir.is_empty() {
        parts.push("No unpack folder chosen.".to_owned());
    } else {
        let rows = read_tab_lines(&Path::new(dir).join("status.txt"));
        let built = rows.iter().filter(|c| c.get(1).is_some_and(|s| s == "built")).count();
        let outdated = rows.len() - built;
        let mb: u64 = rows.iter().filter_map(|c| c.get(3)?.parse::<u64>().ok()).sum();
        if rows.is_empty() {
            parts.push(format!("Nothing unpacked in {dir} yet."));
        } else if outdated > 0 {
            parts.push(format!("{built} archives unpacked in {dir} ({mb} MB), {outdated} outdated (read from the archive)."));
        } else {
            parts.push(format!("{built} archives unpacked in {dir} ({mb} MB)."));
        }
    }
    let copy = cache_dir.join("ssd-shaders").join("shaders.rpf");
    parts.push(if copy.is_file() { "shaders.rpf copy in the cache folder: present." } else { "shaders.rpf copy in the cache folder: none." }.to_owned());
    if read_tab_lines(&cache_dir.join("zlib-reads.txt")).is_empty() {
        parts.push("No zlib reads recorded yet: start the game once.".to_owned());
    }
    parts.join(" ")
}

const UNPACK_TAG: &str = "Zlib Unpack";

/// The runtime's last result line for an unpack action (stdout summary or stderr error).
fn last_unpack_line(logs: &[String]) -> Option<String> {
    logs.iter().rev().take(80).find_map(|l| {
        let rest = l
            .strip_prefix("[Zlib Unpack] ")
            .or_else(|| l.strip_prefix("[Zlib Unpack!] "))?;
        let result = (rest.starts_with("zlib unpack") && !rest.starts_with("zlib unpack: building")) || rest.starts_with("Error");
        result.then(|| rest.to_owned())
    })
}

/// Runs `MiamiViceRuntime zlib-unpack <action>` (`build`, `delete`, `status`)
/// on `archives` with `out` as the folder; `shaders` adds the game's shaders.rpf.
pub fn spawn_zlib_unpack(
    cfg: LauncherConfig,
    hw: HardwareInfo,
    action: &'static str,
    archives: Vec<String>,
    out: Option<String>,
    shaders: bool,
    worker: Arc<Mutex<WorkerState>>,
) {
    {
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        if st.busy {
            return;
        }
        st.busy = true;
        st.paused = false;
        st.stop_mode = StopMode::None;
        st.active_task = ActiveTask::UnpackingArchives;
        st.progress = 0.02;
        st.status = match action {
            "build" => "Unpacking archives...",
            "delete" => "Removing unpacked files...",
            _ => "Checking unpacked files...",
        }
        .into();
        st.push_log(format!("=== Zlib Unpack: {action} ({} archives) ===", archives.len()));
    }
    std::thread::spawn(move || {
        let exe = runtime_exe_path(&cfg);
        let summary = if exe.is_file() {
            let env = build_launch_env(&cfg, &hw, None);
            let mut cmd = Command::new(&exe);
            cmd.current_dir(&cfg.runtime_dir).arg("zlib-unpack").arg(action);
            if let Some(out) = &out {
                cmd.arg("--out").arg(out);
            }
            for a in &archives {
                cmd.arg("--archive").arg(a);
            }
            if shaders
                && let Some(s) = unpack_shaders_rpf(&cfg)
            {
                cmd.arg("--shaders").arg(s);
            }
            cmd.envs(&env).stdout(Stdio::piped()).stderr(Stdio::piped());
            hide_window(&mut cmd);
            let status = stream_command(cmd, &worker, UNPACK_TAG, (0.02, 0.99), None);
            let st = worker.lock().unwrap_or_else(|e| e.into_inner());
            last_unpack_line(&st.logs).unwrap_or_else(|| match status {
                Some(s) if s.success() => "zlib unpack: done.".into(),
                _ => "zlib unpack: the runtime stopped with an error.".into(),
            })
        } else {
            format!("Missing runtime binary: {}", exe.display())
        };
        let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
        st.busy = false;
        st.paused = false;
        st.active_task = ActiveTask::Idle;
        st.progress = 0.0;
        st.stats_dirty = true;
        st.status = summary.clone();
        st.toast_pending = Some(summary);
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

/// Parses shader translation, PSO warming, and preload milestones into progress fraction and status.
fn parse_progress_fraction(line: &str) -> Option<(f32, String)> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed
        .strip_prefix("hdd layout: building ")
        .or_else(|| trimmed.strip_prefix("hdd layout: checking "))
        && let Some((cur, tot)) = rest.trim_end_matches(" MB").split_once(" of ")
        && let (Ok(cur), Ok(tot)) = (cur.trim().parse::<f32>(), tot.trim().parse::<f32>())
        && tot > 0.0
    {
        let verb = if trimmed.contains("checking") { "Checking" } else { "Building" };
        return Some((
            (cur / tot).clamp(0.0, 1.0),
            format!("{verb} HDD layout: {} / {} MB", cur as u32, tot as u32),
        ));
    }
    if let Some(rest) = trimmed.strip_prefix("zlib unpack: building ")
        && let Some((cur, tot)) = rest.trim_end_matches(" MB").split_once(" of ")
        && let (Ok(cur), Ok(tot)) = (cur.trim().parse::<f32>(), tot.trim().parse::<f32>())
        && tot > 0.0
    {
        return Some((
            (cur / tot).clamp(0.0, 1.0),
            format!("Unpacking archives: {} / {} MB", cur as u32, tot as u32),
        ));
    }
    if let Some((num_part, rest)) = trimmed.split_once(" shaders in the cache")
        && let Ok(n) = num_part.trim().parse::<f32>()
    {
        let frac = (n / 25_765.0).clamp(0.0, 1.0);
        let eta = rest.split_once(',').map(|(_, t)| format_eta(n, 25_765.0, t)).unwrap_or_default();
        return Some((frac, format!("Compiling shaders: {} / 25,765{eta}", n as u32)));
    }
    if let Some((_, rest)) = trimmed.split_once("warm-up")
        && let Some((num_part, tail)) = rest.split_once(" shaders so far")
        && let Ok(n) = num_part.trim().parse::<f32>()
    {
        let frac = (n / 25_765.0).clamp(0.0, 1.0);
        let eta = tail.split_once(',').map(|(_, t)| format_eta(n, 25_765.0, t)).unwrap_or_default();
        return Some((frac, format!("Compiling shaders: {} / 25,765{eta}", n as u32)));
    }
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

/// Reads lines lossily so invalid UTF-8 bytes never truncate piped child output.
fn read_lines_lossy<R: std::io::Read>(reader: R, mut on_line: impl FnMut(&str)) {
    let mut br = BufReader::new(reader);
    let mut buf = Vec::with_capacity(256);
    loop {
        buf.clear();
        match br.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                on_line(line.trim_end_matches(['\r', '\n']));
            }
        }
    }
}

/// Runs the game with stdout/stderr redirected directly to the session log file so closing
/// the launcher never closes the runtime's stdio handles, while tailing new lines for the UI.
fn run_game_with_log_tail(
    mut cmd: Command,
    worker: &Arc<Mutex<WorkerState>>,
    log_path: Option<&Path>,
) -> Option<std::process::ExitStatus> {
    let initial_offset = log_path
        .and_then(|p| std::fs::metadata(p).ok())
        .map_or(0, |m| m.len());
    let redirected = log_path.and_then(|p| {
        let out = OpenOptions::new().create(true).append(true).open(p).ok()?;
        let err = out.try_clone().ok()?;
        Some((out, err))
    });
    if let Some((out, err)) = redirected {
        cmd.stdout(Stdio::from(out)).stderr(Stdio::from(err));
    } else {
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
    }

    let spawn_res = cmd.spawn();
    drop(cmd);

    match spawn_res {
        Ok(mut child) => {
            if let Ok(mut st) = worker.lock() {
                st.active_pid = Some(child.id());
            }
            let done = Arc::new(AtomicBool::new(false));
            let tail_handle = log_path.map(|p| {
                let path = p.to_path_buf();
                let w = Arc::clone(worker);
                let stop = Arc::clone(&done);
                std::thread::spawn(move || {
                    let mut offset = initial_offset;
                    let mut store_paused_noted = false;
                    let mut buf = Vec::with_capacity(512);
                    loop {
                        let finished = stop.load(Ordering::Acquire);
                        if let Ok(file) = OpenOptions::new().read(true).open(&path) {
                            let mut br = BufReader::new(file);
                            if br.seek(SeekFrom::Start(offset)).is_ok() {
                                loop {
                                    buf.clear();
                                    match br.read_until(b'\n', &mut buf) {
                                        Ok(0) | Err(_) => break,
                                        Ok(n) => {
                                            if !buf.ends_with(b"\n") && !finished {
                                                break;
                                            }
                                            offset += n as u64;
                                            let line = String::from_utf8_lossy(&buf);
                                            let trimmed = line.trim_end_matches(['\r', '\n']);
                                            let mut st = w.lock().unwrap_or_else(|e| e.into_inner());
                                            if !store_paused_noted && is_store_paused_line(trimmed) {
                                                store_paused_noted = true;
                                                st.toast_pending = Some(STORE_PAUSED_TOAST.into());
                                            }
                                            st.push_log(format!("[Game] {trimmed}"));
                                        }
                                    }
                                }
                            }
                        }
                        if finished {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(150));
                    }
                })
            });

            let wait_res = child.wait();
            done.store(true, Ordering::Release);
            if let Some(h) = tail_handle {
                let _ = h.join();
            }
            match wait_res {
                Ok(status) => {
                    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_pid = None;
                    st.push_log(format!("[Game] exited with {status}"));
                    Some(status)
                }
                Err(err) => {
                    let mut st = worker.lock().unwrap_or_else(|e| e.into_inner());
                    st.active_pid = None;
                    st.push_log(format!("[Game] wait error: {err}"));
                    None
                }
            }
        }
        Err(err) => {
            worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push_log(format!("[Game] failed to launch: {err}"));
            None
        }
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
                    read_lines_lossy(stdout, |line| {
                        if let Some(ref f) = sink
                            && let Ok(mut fh) = f.lock()
                        {
                            let _ = writeln!(fh, "{line}");
                        }
                        let mut st = w.lock().unwrap_or_else(|e| e.into_inner());
                        if !st.paused
                            && st.active_task != ActiveTask::GameRunning
                            && let Some((frac, status)) = parse_progress_fraction(line)
                        {
                            st.progress = range.0 + frac * (range.1 - range.0);
                            st.status = status;
                        }
                        st.push_log(format!("[{t}] {line}"));
                    });
                })
            });
            let err_handle = child.stderr.take().map(|stderr| {
                let w = Arc::clone(worker);
                let t = tag.to_string();
                let sink = file_sink.clone();
                std::thread::spawn(move || {
                    read_lines_lossy(stderr, |line| {
                        if let Some(ref f) = sink
                            && let Ok(mut fh) = f.lock()
                        {
                            let _ = writeln!(fh, "{line}");
                        }
                        let mut st = w.lock().unwrap_or_else(|e| e.into_inner());
                        if !st.paused
                            && st.active_task != ActiveTask::GameRunning
                            && let Some((frac, status)) = parse_progress_fraction(line)
                        {
                            st.progress = range.0 + frac * (range.1 - range.0);
                            st.status = status;
                        }
                        st.push_log(format!("[{t}!] {line}"));
                    });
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

    #[test]
    fn build_launch_env_sets_hdd_defaults_and_vram_kept_mip_threshold() {
        let mut cfg = LauncherConfig::default();
        cfg.dstorage_hdd_io = true;
        cfg.texture_max_dim = 2048;

        let mut hw = HardwareInfo::default();
        hw.vram_mb = 10_240;
        hw.total_ram_mb = 32_768;
        let env_10g = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_10g.get("MIVC_DSTORAGE_HDD_CONCURRENCY").map(String::as_str), Some("2"));
        assert_eq!(env_10g.get("MIVC_DSTORAGE_HDD_OVERLAPPED_QD").map(String::as_str), Some("4"));
        assert_eq!(env_10g.get("MIVC_DSTORAGE_HDD_FLAGS").map(String::as_str), Some("none"));
        assert_eq!(env_10g.get("MIVC_HDD_AUDIO_PLAIN").map(String::as_str), Some("1"));
        assert_eq!(env_10g.get("MIVC_HDD_AUDIO_GUARD").map(String::as_str), Some("1"));
        assert_eq!(env_10g.get("MIVC_DSTORAGE_HDD_CACHE_MB").map(String::as_str), Some("2560"));
        assert_eq!(env_10g.get("MIVC_TEXTURE_DETAIL").map(String::as_str), Some("1 level down"));
        assert_eq!(env_10g.get("MIVC_OPUS_ASYNC").map(String::as_str), Some("1"));
        assert_eq!(env_10g.get("MIVC_OPT_RECORD_PRIORITY").map(String::as_str), Some("1"));
        assert_eq!(env_10g.get("MIVC_LASTING_LIVE_WAIT_MS").map(String::as_str), Some("50"));
        assert!(!env_10g.contains_key("MIVC_KEPT_MIPS_MB"));
        assert!(!env_10g.contains_key("MIVC_DRS_TARGET_FPS"));
        assert!(!env_10g.contains_key("MIVC_DRS_MIN"));

        hw.total_ram_mb = 16_384;
        let env_10g_16gb = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_10g_16gb.get("MIVC_KEPT_MIPS_MB").map(String::as_str), Some("256"));

        // 2048 streams one level down on every card, 16 GB ones included.
        hw.vram_mb = 16_384;
        let env_16g = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_16g.get("MIVC_TEXTURE_DETAIL").map(String::as_str), Some("1 level down"));
        assert!(!env_16g.contains_key("MIVC_LANGUAGE") && !env_16g.contains_key("MIVC_MENU_FILE"));

        hw.vram_mb = 8_192;
        let env_8g = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_8g.get("MIVC_KEPT_MIPS_MB").map(String::as_str), Some("192"));

        hw.vram_mb = 5_920;
        let env_6g = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_6g.get("MIVC_KEPT_MIPS_MB").map(String::as_str), Some("128"));
        assert_eq!(env_6g.get("MIVC_PIPELINE_SMOOTH").map(String::as_str), Some("1"));
        assert_eq!(env_6g.get("MIVC_PIPELINE_WAIT_MS").map(String::as_str), Some("8"));
    }

    #[test]
    fn diagnostics_collect_the_real_settings_files_and_the_newest_logs() {
        let root = std::env::temp_dir().join(format!("mivc-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("7952987A");
        let logs = root.join("logs");
        std::fs::create_dir_all(data.join("storage").join("settings")).unwrap();
        std::fs::create_dir_all(&logs).unwrap();
        for f in ["settings.ini", "menu_style.ini", "crashes.log"] {
            std::fs::write(data.join(f), "x").unwrap();
        }
        std::fs::write(root.join("stalls.log"), "x").unwrap();
        let sm86_logs = root.join("mfg").join("dlssg_sm86").join("dlssg_sm86").join("logs");
        std::fs::create_dir_all(&sm86_logs).unwrap();
        std::fs::write(sm86_logs.join("dlssg_sm86.log"), "x").unwrap();
        std::fs::write(data.join("storage").join("settings").join("settings.xml"), "x").unwrap();
        std::fs::write(root.join("miamivice_launcher.json"), "{}").unwrap();
        std::fs::write(logs.join("unrelated.log"), "x").unwrap();
        for (i, n) in ["miamivice-1.log", "miamivice-2.log", "miamivice-3.log"].iter().enumerate() {
            let p = logs.join(n);
            std::fs::write(&p, "x").unwrap();
            let t = UNIX_EPOCH + std::time::Duration::from_secs(1_000_000 + i as u64);
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(t).unwrap();
        }
        let cfg = LauncherConfig {
            data_root: root.to_string_lossy().into_owned(),
            runtime_dir: root.to_string_lossy().into_owned(),
            ..LauncherConfig::default()
        };
        let names: Vec<String> = diagnostics_files(&cfg, &logs).into_iter().map(|(_, n)| n).collect();
        assert_eq!(
            names,
            [
                "miamivice_launcher.json",
                "settings.ini",
                "menu_style.ini",
                "settings.xml",
                "crashes.log",
                "stalls.log",
                "dlssg_sm86.log",
                "miamivice-3.log",
                "miamivice-2.log"
            ]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn keep_drawn_and_ram_floor_auto_match_v119_and_overrides_apply() {
        use crate::config::TriState;
        let env_of = |keep: TriState, floor: u32, ram: u64| {
            let cfg = LauncherConfig { keep_drawn_pipelines: keep, pipeline_ram_floor_mb: floor, ..LauncherConfig::default() };
            let hw = HardwareInfo { total_ram_mb: ram, vram_mb: 10_240, ..HardwareInfo::default() };
            let env = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
            (
                env.get("MIVC_KEEP_DRAWN_PIPELINES").cloned(),
                env.get("MIVC_PIPELINE_RAM_FLOOR_MB").cloned(),
            )
        };
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(env_of(TriState::Auto, 0, 16_384), (s("0"), s("1024")));
        assert_eq!(env_of(TriState::Auto, 0, 32_768), (None, None));
        assert_eq!(env_of(TriState::On, 0, 16_384), (s("1"), s("1024")));
        assert_eq!(env_of(TriState::Off, 0, 32_768), (s("0"), None));
        assert_eq!(env_of(TriState::Auto, 2048, 32_768), (None, s("2048")));
        assert_eq!(env_of(TriState::Auto, 99_999, 16_384), (s("0"), s("8192")));
    }

    #[test]
    fn build_launch_env_passes_texture_store_cap_only_when_set() {
        let mut cfg = LauncherConfig::default();
        let hw = HardwareInfo::default();
        let auto = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert!(!auto.contains_key("MIVC_DSTORAGE_CACHE_GB"));
        cfg.texture_store_cap_gb = 16;
        let set = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(set.get("MIVC_DSTORAGE_CACHE_GB").map(String::as_str), Some("16"));
    }

    #[test]
    fn layout_and_load_time_files_parse() {
        let s = parse_layout_status("state=partial\ntotal_mb=900\nneeded_mb=400\nbuilt_mb=500\nranges=12\nfiles=3\nnote=a build stopped part way\n");
        assert_eq!(s.state, "partial");
        assert_eq!((s.total_mb, s.needed_mb, s.built_mb, s.ranges, s.files), (900, 400, 500, 12, 3));
        assert_eq!(s.note, "a build stopped part way");

        let t = parse_load_times(
            "1 ms=40000 hdd=1 layout=0 read_mb=900\n2 ms=60000 hdd=0 layout=0 read_mb=900\n3 ms=44000 hdd=1 layout=0\n4 ms=20000 hdd=1 layout=1\nbroken\n",
        );
        assert_eq!(t.len(), 4);
        let summary = load_time_summary(&t).unwrap();
        assert!(summary.contains("HDD order on 42.0 s (2 runs)"), "{summary}");
        assert!(summary.contains("HDD order off 60.0 s (1 runs)"), "{summary}");
        assert!(summary.contains("with layout 20.0 s (1 runs)"), "{summary}");
        assert!(load_time_summary(&[]).is_none());

        let (frac, status) = parse_progress_fraction("hdd layout: building 250 of 1000 MB").unwrap();
        assert!((frac - 0.25).abs() < 1e-6);
        assert_eq!(status, "Building HDD layout: 250 / 1000 MB");

        let logs = vec![
            "[HDD Layout] hdd layout: building 10 of 20 MB".to_owned(),
            "[HDD Layout!] Error: not enough space".to_owned(),
            "[HDD Layout] exited with exit code: 1".to_owned(),
        ];
        assert_eq!(last_layout_line(&logs).as_deref(), Some("Error: not enough space"));

        let hw = HardwareInfo::default();
        let mut cfg = LauncherConfig::default();
        assert!(!build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia)).contains_key("MIVC_HDD_LAYOUT"));
        cfg.hdd_layout_enabled = false;
        let env = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env.get("MIVC_HDD_LAYOUT").map(String::as_str), Some("0"));
    }

    #[test]
    fn dynamic_weather_setting_reaches_the_runtime() {
        let hw = HardwareInfo::default();
        let mut cfg = LauncherConfig::default();
        assert_eq!(cfg.dynamic_weather, "auto");
        let env = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env.get("MIVC_DYNAMIC_WEATHER").map(String::as_str), Some("auto"));
        cfg.dynamic_weather = "Off".into();
        let env = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env.get("MIVC_DYNAMIC_WEATHER").map(String::as_str), Some("off"));
        assert_eq!(dynamic_weather_value("on"), "on");
        assert_eq!(dynamic_weather_value("; rm -rf"), "auto");
    }

    #[test]
    fn store_paused_line_matches_the_runtime_warning() {
        assert!(is_store_paused_line(
            "2026-12-10T04:12:01.123Z  WARN mivc_hle::modules::dstorage::store: dstorage store: cache volume below free-space floor; writes paused min_free_gb=6"
        ));
        assert!(!is_store_paused_line("dstorage store: a write failed; nothing more is stored in this run"));
    }

    #[test]
    fn build_launch_env_controls_first_person_mod_without_forcing_spawn_state() {
        let hw = HardwareInfo::default();

        let mut cfg_on = LauncherConfig::default();
        cfg_on.mod_first_person = true;
        let env_on = build_launch_env(&cfg_on, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_on.get("MIVC_FIRST_PERSON_MOD").map(String::as_str), Some("1"));
        assert_eq!(env_on.get("MIVC_FIRST_PERSON_MOD").map(String::as_str), Some("1"));
        assert!(!env_on.contains_key("MIVC_FIRST_PERSON"));

        let mut cfg_off = LauncherConfig::default();
        cfg_off.mod_first_person = false;
        let env_off = build_launch_env(&cfg_off, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env_off.get("MIVC_FIRST_PERSON_MOD").map(String::as_str), Some("0"));
        assert_eq!(env_off.get("MIVC_FIRST_PERSON_MOD").map(String::as_str), Some("0"));
        assert!(!env_off.contains_key("MIVC_FIRST_PERSON"));
    }

    #[test]
    fn read_lines_lossy_handles_invalid_utf8_without_stopping() {
        let data: &[u8] = b"first line\r\nbad \xff\xfe bytes\nthird line\n";
        let mut lines = Vec::new();
        read_lines_lossy(data, |line| lines.push(line.to_owned()));
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "first line");
        assert!(lines[1].starts_with("bad "));
        assert_eq!(lines[2], "third line");
    }

    #[test]
    fn run_game_with_log_tail_writes_to_file_and_worker_logs() {
        let dir = std::env::temp_dir().join(format!("mivc_tail_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let log_path = dir.join("session.log");
        let worker = Arc::new(Mutex::new(WorkerState::default()));

        let mut cmd = Command::new("cmd");
        cmd.args(["/C", "echo line_one & echo line_two 1>&2"]);
        hide_window(&mut cmd);

        let status = run_game_with_log_tail(cmd, &worker, Some(&log_path));
        assert!(status.is_some_and(|s| s.success()));

        let file_text = std::fs::read_to_string(&log_path).unwrap();
        assert!(file_text.contains("line_one"), "{file_text}");
        assert!(file_text.contains("line_two"), "{file_text}");

        let logs = worker.lock().unwrap().logs.clone();
        assert!(logs.iter().any(|l| l.contains("line_one")), "{logs:?}");
        assert!(logs.iter().any(|l| l.contains("line_two")), "{logs:?}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_launch_env_emits_storage_tier_tunings_and_never_emits_drs() {
        let hw = HardwareInfo {
            logical_cpus: 12,
            total_ram_mb: 16_384,
            commit_limit_mb: 32_768,
            game_is_hdd: true,
            game_storage_kind: crate::gpu::StorageKind::Hdd5400,
            ..HardwareInfo::default()
        };
        let mut cfg = LauncherConfig::default();
        let _ = cfg.apply_streaming_auto_optimize_for_kinds(
            &hw,
            crate::gpu::StorageKind::Hdd5400,
            "F: HDD (5400 RPM)",
            crate::gpu::StorageKind::Hdd5400,
            "F: HDD (5400 RPM)",
            Some(200.0),
        );
        let env = build_launch_env(&cfg, &hw, Some(GpuVendor::Nvidia));
        assert_eq!(env.get("MIVC_DSTORAGE_HDD_MODE").map(String::as_str), Some("1"));
        assert_eq!(env.get("MIVC_DSTORAGE_WORKERS").map(String::as_str), Some("2"));
        assert_eq!(env.get("MIVC_DSTORAGE_HDD_CONCURRENCY").map(String::as_str), Some("1"));
        assert_eq!(env.get("MIVC_DSTORAGE_HDD_OVERLAPPED_QD").map(String::as_str), Some("2"));
        assert_eq!(env.get("MIVC_DSTORAGE_HDD_MERGE_GAP_KB").map(String::as_str), Some("512"));
        assert_eq!(env.get("MIVC_DSTORAGE_HDD_CACHE_MB").map(String::as_str), Some("1536"));
        assert_eq!(env.get("MIVC_HDD_PREFETCH").map(String::as_str), Some("1"));
        assert!(!env.contains_key("MIVC_DRS_TARGET_FPS"));
        assert!(!env.contains_key("MIVC_DRS_MIN"));
    }

    #[test]
    fn build_launch_env_emits_hybrid_laptop_and_3600x_hdd_tunings() {
        let hw_4050 = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 4050 Laptop GPU".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 5_920,
            dxr_supported: true,
            total_ram_mb: 24_284,
            commit_limit_mb: 32_768,
            logical_cpus: 12,
            cpu_topology: crate::gpu::CpuTopology {
                physical_cores: 8,
                logical_cpus: 12,
                p_cores: 4,
                p_logical_cpus: 8,
                e_cores: 4,
                is_hybrid: true,
            },
            game_is_hdd: false,
            game_storage_kind: crate::gpu::StorageKind::NvmeSsd,
            gpu_tier: crate::gpu::GpuTier::Entry,
            native_resolution: (1920, 1080),
            refresh_hz: 144,
            ..HardwareInfo::default()
        };
        let mut cfg_4050 = LauncherConfig::default();
        let _ = cfg_4050.apply_auto_optimize(&hw_4050, true, false);
        let env_4050 = build_launch_env(&cfg_4050, &hw_4050, Some(GpuVendor::Nvidia));
        assert_eq!(cfg_4050.stream_budget_mb, 1800);
        assert_eq!(env_4050.get("MIVC_SUBRENDER_WORKERS").map(String::as_str), Some("5"));
        assert_eq!(env_4050.get("MIVC_KEPT_MIPS_MB").map(String::as_str), Some("128"));
        assert_eq!(env_4050.get("MIVC_PIPELINE_SMOOTH").map(String::as_str), Some("1"));
        assert_eq!(env_4050.get("MIVC_PIPELINE_WAIT_MS").map(String::as_str), Some("8"));
        assert_eq!(env_4050.get("MIVC_FRAME_GENERATION").map(String::as_str), Some("2x"));

        let hw_3600x = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3080".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 10_051,
            dxr_supported: true,
            total_ram_mb: 16_384,
            commit_limit_mb: 32_768,
            logical_cpus: 12,
            cpu_topology: crate::gpu::CpuTopology::uniform(12),
            game_is_hdd: true,
            game_storage_kind: crate::gpu::StorageKind::Hdd7200,
            gpu_tier: crate::gpu::GpuTier::High,
            native_resolution: (1920, 1080),
            refresh_hz: 60,
            ..HardwareInfo::default()
        };
        let mut cfg_3600x = LauncherConfig::default();
        let _ = cfg_3600x.apply_auto_optimize(&hw_3600x, true, false);
        let env_3600x = build_launch_env(&cfg_3600x, &hw_3600x, Some(GpuVendor::Nvidia));
        assert_eq!(env_3600x.get("MIVC_SUBRENDER_WORKERS").map(String::as_str), Some("6"));
        assert_eq!(env_3600x.get("MIVC_STORAGE_CLASS").map(String::as_str), Some("hdd"));
        assert_eq!(env_3600x.get("MIVC_DSTORAGE_HDD_MODE").map(String::as_str), Some("1"));
        assert_eq!(env_3600x.get("MIVC_DSTORAGE_WORKERS").map(String::as_str), Some("4"));
        assert_eq!(env_3600x.get("MIVC_PIPELINE_WORKERS").map(String::as_str), Some("3"));
        assert_eq!(env_3600x.get("MIVC_PIPELINE_SMOOTH").map(String::as_str), Some("1"));
        assert_eq!(env_3600x.get("MIVC_PIPELINE_WAIT_MS").map(String::as_str), Some("8"));
        assert_eq!(env_3600x.get("MIVC_KEEP_DRAWN_PIPELINES").map(String::as_str), Some("0"));
        assert_eq!(env_3600x.get("MIVC_PIPELINE_RAM_FLOOR_MB").map(String::as_str), Some("1024"));
        assert_eq!(env_3600x.get("MIVC_FRAME_GENERATION").map(String::as_str), Some("2x"));
        assert!(!env_3600x.contains_key("MIVC_RAY_RECONSTRUCTION"));
        assert!(!env_3600x.contains_key("MIVC_FRAME_WARP"));
        assert!(!env_3600x.contains_key("MIVC_NEURAL_RENDERING"));
        assert!(!env_3600x.contains_key("MIVC_VIGNETTE"));
        assert!(!env_3600x.contains_key("MIVC_DARK_EDGES"));
        assert!(!env_3600x.contains_key("MIVC_HEAT_HAZE"));
    }
}

#[cfg(test)]
mod sdk_link_tests {
    use super::*;

    #[test]
    fn legacy_nvngx_files_join_a_dlss_folder_that_only_has_newer_sdks() {
        let root = std::env::temp_dir().join(format!("mivc-sdk-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let legacy = root.join("nvidia-sdk/Streamline/bin/x64");
        let dlss = root.join("dlss");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::create_dir_all(&dlss).unwrap();
        std::fs::write(legacy.join("nvngx_dlss.dll"), b"dlss").unwrap();
        std::fs::write(legacy.join("nvngx_dlssg.dll"), b"dlssg").unwrap();
        std::fs::write(dlss.join("nvngx_dlssd.dll"), b"rr").unwrap();

        link_legacy_nvngx(&legacy, &dlss);

        assert!(dlss.join("nvngx_dlss.dll").is_file());
        assert!(dlss.join("nvngx_dlssg.dll").is_file());
        assert_eq!(std::fs::read(dlss.join("nvngx_dlssd.dll")).unwrap(), b"rr");
        let _ = std::fs::remove_dir_all(&root);
    }
}
