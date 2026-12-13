//! Startup hardware, driver & client-preflight advisor for `MiamiVice`.
//!
//! Checks (read-only, sub-millisecond, no admin required):
//! 1. Early console advisor (`check`): NVIDIA shader heap `< 2048` MiB (`0x001ABC0F`),
//!    SMBIOS Type 17 RAM below rated speed (XMP/EXPO off).
//! 2. Client-preflight overlay checks (`check_preflight`):
//!    - Windows page file too small for installed RAM / Series X profile
//!    - Selected upscaler / FG SDK DLLs missing
//!    - NVIDIA shader cache / heap < 2048 MiB
//!    - Outdated / crash-prone GPU driver or missing `D3D12_OPTIONS22`
//!    - Shader / pipeline cache placed on HDD when an SSD is available
//!    - Stray conflicting DLLs (e.g. `winmm.dll`) or runtime inside game folder
//!
//! Set `MIVC_NO_ADVISOR=1` to silence all advisor/preflight checks.
//! Set `MIVC_PREFLIGHT_OVERLAY=0` to suppress only the in-game corner banner.

use std::path::{Path, PathBuf};

use mivc_gpu::overlay::preflight::{
    LOW_RAM_COMMIT_MIN_MB, LOW_RAM_THRESHOLD_MB, NVIDIA_SHADER_HEAP_MIN_MB, PAGE_FILE_MIN_MB,
    PreflightCode, PreflightSeverity, PreflightWarning, evaluate_gpu_driver, probe_adapter_driver,
};

// --- Early Console Advisor ---

#[cfg(windows)]
pub fn check() {
    if advisor_disabled() {
        return;
    }

    // 1. NVIDIA shader heap check (< 2048 MiB)
    let own = current_exe_name();
    if let Some(heap_mb) = crate::nvprofile::query_heap_mb(&own)
        && heap_mb.is_none_or(|mb| mb < NVIDIA_SHADER_HEAP_MIN_MB)
    {
        match heap_mb {
            Some(mb) => mivc_core::safe_eprintln!(
                "[advisor] NVIDIA shader heap is {mb} MiB (< {NVIDIA_SHADER_HEAP_MIN_MB} MiB; \
                 2048 MiB recommended to avoid 0x887A0005 Device Lost crashes)."
            ),
            None => mivc_core::safe_eprintln!("{}", mivc_core::i18n::text("advisor.nv_heap_warn")),
        }
        mivc_core::safe_eprintln!("{}", mivc_core::i18n::text("advisor.nv_heap_fix"));
    }

    // 2. SMBIOS Type 17 RAM speed vs rated speed check (XMP/EXPO off detection)
    if let Some((configured, rated)) = check_ram_below_rated() {
        mivc_core::safe_eprintln!(
            "{}",
            mivc_core::i18n::format("advisor.ram_below_rated", &[&configured, &rated])
        );
    }
}

#[cfg(not(windows))]
pub fn check() {}

fn advisor_disabled() -> bool {
    mivc_core::env("MIVC_NO_ADVISOR").is_ok_and(|v| v.trim() == "1")
}

fn current_exe_name() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "MiamiViceRuntime.exe".to_owned())
}

// --- Runtime Client-Preflight Evaluation ---

/// Runtime context supplied by `apps/mivc/src/run.rs` after settings,
/// console profile, cache directories, and low-4G cushion are initialized.
#[derive(Debug, Clone)]
pub struct PreflightContext {
    pub exe_path: Option<PathBuf>,
    pub title_dir: PathBuf,
    pub shader_cache_dir: Option<PathBuf>,
    pub pipeline_cache_dir: Option<PathBuf>,
    pub settings_path: PathBuf,
    pub series_x: bool,
}

/// Runs all client-preflight checks, logs actionable diagnostics, and populates
/// the faint in-game preflight overlay via `mivc_gpu::overlay::set_preflight_warnings`.
pub fn check_preflight(ctx: &PreflightContext) {
    if advisor_disabled() {
        mivc_gpu::overlay::set_preflight_warnings(Vec::new());
        return;
    }

    let mut warnings = Vec::new();
    let exe_dir = ctx.exe_path.as_deref().and_then(Path::parent);

    // 1. Windows page file vs installed RAM & profile
    if let Some((total_ram_mb, commit_limit_mb)) = query_memory_status_mb()
        && let Some(w) = evaluate_page_file(total_ram_mb, commit_limit_mb, ctx.series_x)
    {
        warnings.push(w);
    }

    // 2. Selected upscaler / FG SDK DLLs
    let selection = read_upscaler_selection(&ctx.settings_path);
    let dll_status = probe_upscaler_dlls(&selection, exe_dir);
    if let Some(w) = evaluate_upscaler_dlls(&selection, &dll_status) {
        warnings.push(w);
    }

    // 3. GPU driver (D3D12_OPTIONS22 + crash-prone versions) & NVIDIA shader heap < 2048 MiB
    let gpu_probe = probe_adapter_driver();
    if let Some(probe) = gpu_probe.as_ref()
        && let Some(w) = evaluate_gpu_driver(probe)
    {
        warnings.push(w);
    }

    #[cfg(windows)]
    {
        let own = current_exe_name();
        let heap_query = crate::nvprofile::query_heap_mb(&own);
        let is_nvidia = gpu_probe.as_ref().map_or(heap_query.is_some(), |p| p.vendor_id == 0x10DE);
        if let Some(heap_mb) = heap_query
            && let Some(w) = evaluate_nvidia_heap(is_nvidia, Some(heap_mb))
        {
            warnings.push(w);
        }
    }

    // 4. Shader / pipeline cache on HDD while an SSD is available
    let cache_path = ctx
        .pipeline_cache_dir
        .as_deref()
        .or(ctx.shader_cache_dir.as_deref());
    if let Some(path) = cache_path {
        let drive = drive_letter_of(path);
        let is_hdd = drive.is_some_and(detect_drive_is_hdd);
        let fastest_ssd = if is_hdd { detect_fastest_ssd() } else { None };
        if let Some(w) = evaluate_cache_storage(is_hdd, drive, fastest_ssd) {
            warnings.push(w);
        }
    }

    // 5. Stray conflicting DLLs (e.g. winmm.dll) or runtime inside game folder
    if let Some(exe_dir) = exe_dir {
        let mfg_on = mivc_hle::mfg::enabled()
            || mivc_core::env_os("MIVC_MFG_UNLOCKER_DLL").is_some_and(|v| !v.is_empty());
        if let Some(w) = evaluate_stray_dlls(exe_dir, &ctx.title_dir, mfg_on, |p| p.is_file()) {
            warnings.push(w);
        }
    }

    for w in &warnings {
        tracing::warn!(code = w.code.as_str(), hint = %w.hint, "preflight: {}", w.title);
        mivc_core::safe_eprintln!("[preflight:{}] {} — {}", w.code.as_str(), w.title, w.hint);
    }
    mivc_gpu::overlay::set_preflight_warnings(warnings);
}

// --- Rule 1: Page File Size ---

/// Checks whether the Windows page file or commit limit is too small for
/// installed RAM (`<= 16 GiB`) or the Series X profile (matching #9 contract).
pub fn evaluate_page_file(
    total_ram_mb: u64,
    commit_limit_mb: u64,
    series_x: bool,
) -> Option<PreflightWarning> {
    if commit_limit_mb == 0 {
        return None;
    }
    let page_file_mb = commit_limit_mb.saturating_sub(total_ram_mb);
    let low_pf = page_file_mb < PAGE_FILE_MIN_MB;
    let low_commit = (total_ram_mb <= LOW_RAM_THRESHOLD_MB || series_x) && commit_limit_mb < LOW_RAM_COMMIT_MIN_MB;
    if !low_pf && !low_commit {
        return None;
    }
    let pf_gb = page_file_mb as f64 / 1024.0;
    let commit_gb = commit_limit_mb as f64 / 1024.0;
    let min_pf_needed = if total_ram_mb <= LOW_RAM_THRESHOLD_MB || series_x {
        PAGE_FILE_MIN_MB.max(LOW_RAM_COMMIT_MIN_MB.saturating_sub(total_ram_mb))
    } else {
        PAGE_FILE_MIN_MB
    };
    let min_gb = min_pf_needed.div_ceil(1024);
    let severity = if page_file_mb < 4096 || (total_ram_mb <= LOW_RAM_THRESHOLD_MB && series_x) {
        PreflightSeverity::Critical
    } else {
        PreflightSeverity::Warn
    };
    let hint = if total_ram_mb <= LOW_RAM_THRESHOLD_MB && series_x {
        format!("Set >=16 GB SSD page file (commit >=24 GB) or switch to Series S")
    } else {
        format!("Set Windows page file to System managed or >={min_gb} GB on SSD")
    };
    Some(PreflightWarning::new(
        PreflightCode::PageFileSmall,
        severity,
        format!("Page file {pf_gb:.1} GB / commit {commit_gb:.1} GB (need >= {min_gb} GB PF)"),
        hint,
    ))
}

// --- Rule 2: Selected Upscaler / FG SDK DLLs ---

/// Selected upscaler and frame generator options resolved from env / `settings.ini`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpscalerSelection {
    pub upscaler: Option<String>,
    pub frame_generation: Option<String>,
    pub frame_generator: Option<String>,
    pub fg_backend: Option<String>,
    pub xess_fg: bool,
    pub is_nvidia: bool,
}

/// Presence probe results for required upscaler / FG SDK DLLs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpscalerDllStatus {
    pub missing: Vec<&'static str>,
}

fn read_setting_or_env(settings_path: &Path, env_key: &str, ini_key: &str) -> Option<String> {
    mivc_core::env(env_key)
        .ok()
        .map(|v| v.trim().to_ascii_lowercase())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            mivc_hle::settings::layer_value(settings_path, ini_key)
                .map(|v| v.trim().to_ascii_lowercase())
                .filter(|v| !v.is_empty())
        })
}

fn read_upscaler_selection(settings_path: &Path) -> UpscalerSelection {
    let xess_fg = mivc_core::env("MIVC_XESS_FG")
        .ok()
        .and_then(|v| v.trim().trim_end_matches(['x', 'X']).parse::<u32>().ok())
        .is_some_and(|n| (2..=4).contains(&n));
    let is_nvidia = probe_adapter_driver().is_some_and(|p| p.vendor_id == 0x10DE);
    UpscalerSelection {
        upscaler: read_setting_or_env(settings_path, "MIVC_UPSCALER", "upscaler"),
        frame_generation: read_setting_or_env(settings_path, "MIVC_FRAME_GENERATION", "frame_generation"),
        frame_generator: read_setting_or_env(settings_path, "MIVC_FRAME_GENERATOR", "frame_generator"),
        fg_backend: read_setting_or_env(settings_path, "MIVC_FG_BACKEND", "fg_backend"),
        xess_fg,
        is_nvidia,
    }
}

fn fg_is_enabled(val: Option<&str>) -> bool {
    val.is_some_and(|v| !matches!(v.trim(), "" | "off" | "0" | "none" | "1x" | "default"))
}

fn env_dir(var: &str) -> Option<PathBuf> {
    mivc_core::env_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

fn has_file_in_dirs(dirs: &[PathBuf], file: &str) -> bool {
    dirs.iter().any(|d| d.join(file).is_file())
}

fn probe_upscaler_dlls(sel: &UpscalerSelection, exe_dir: Option<&Path>) -> UpscalerDllStatus {
    let mut missing = Vec::new();

    let mut dlss_dirs = Vec::new();
    if let Some(p) = env_dir("MIVC_DLSS_PATH") {
        dlss_dirs.push(p);
    }
    if let Some(p) = env_dir("MIVC_STREAMLINE_DIR") {
        dlss_dirs.push(p);
    }
    if let Some(p) = env_dir("MIVC_DLSSG_SM86") {
        dlss_dirs.push(p.join("sr"));
        dlss_dirs.push(p.join("runtime"));
        dlss_dirs.push(p);
    }
    if let Some(d) = exe_dir {
        dlss_dirs.push(d.join("dlss"));
        dlss_dirs.push(d.join("streamline"));
        dlss_dirs.push(d.join("dlssg_sm86").join("sr"));
        dlss_dirs.push(d.join("dlssg_sm86").join("runtime"));
        dlss_dirs.push(d.to_path_buf());
    }

    let mut sl_dirs = Vec::new();
    if let Some(p) = env_dir("MIVC_STREAMLINE_DIR") {
        sl_dirs.push(p);
    }
    if let Some(p) = env_dir("MIVC_DLSS_PATH") {
        sl_dirs.push(p);
    }
    if let Some(d) = exe_dir {
        sl_dirs.push(d.join("streamline"));
        sl_dirs.push(d.join("dlss"));
    }

    let mut fsr_dirs = Vec::new();
    if let Some(p) = env_dir("MIVC_FSR_PATH") {
        fsr_dirs.push(p);
    }
    if let Some(d) = exe_dir {
        fsr_dirs.push(d.join("fsr"));
        fsr_dirs.push(d.to_path_buf());
    }

    let mut ditto_dirs = Vec::new();
    if let Some(p) = env_dir("MIVC_DITTOSR_PATH") {
        ditto_dirs.push(p);
    }
    if let Some(d) = exe_dir {
        ditto_dirs.push(d.join("dittosr"));
    }

    let mut xess_dirs = Vec::new();
    if let Some(p) = env_dir("MIVC_XESS_PATH") {
        xess_dirs.push(p);
    }
    if let Some(d) = exe_dir {
        xess_dirs.push(d.join("xess"));
        xess_dirs.push(d.to_path_buf());
    }

    match sel.upscaler.as_deref() {
        Some("dlss") => {
            if !has_file_in_dirs(&dlss_dirs, "nvngx_dlss.dll") {
                missing.push("nvngx_dlss.dll");
            }
        }
        Some("fsr") => {
            if !has_file_in_dirs(&fsr_dirs, "amd_fidelityfx_loader_dx12.dll") {
                missing.push("amd_fidelityfx_loader_dx12.dll");
            }
            if !has_file_in_dirs(&fsr_dirs, "amd_fidelityfx_upscaler_dx12.dll") {
                missing.push("amd_fidelityfx_upscaler_dx12.dll");
            }
        }
        Some("dittosr") => {
            if !has_file_in_dirs(&ditto_dirs, "amd_fidelityfx_dx12.dll") {
                missing.push("amd_fidelityfx_dx12.dll");
            }
        }
        Some("xess") => {
            if !has_file_in_dirs(&xess_dirs, "libxess.dll") {
                missing.push("libxess.dll");
            }
        }
        _ => {}
    }

    if sel.xess_fg || (fg_is_enabled(sel.frame_generation.as_deref()) && sel.frame_generator.as_deref() == Some("xess"))
    {
        for dll in ["libxess_fg.dll", "libxell.dll"] {
            if !has_file_in_dirs(&xess_dirs, dll) && !missing.contains(&dll) {
                missing.push(dll);
            }
        }
    } else if fg_is_enabled(sel.frame_generation.as_deref()) {
        let fg_gen = sel.frame_generator.as_deref().unwrap_or("auto");
        match fg_gen {
            "fsr" => {
                for dll in [
                    "amd_fidelityfx_loader_dx12.dll",
                    "amd_fidelityfx_framegeneration_dx12.dll",
                ] {
                    if !has_file_in_dirs(&fsr_dirs, dll) && !missing.contains(&dll) {
                        missing.push(dll);
                    }
                }
            }
            "ditto" => {
                if !has_file_in_dirs(&ditto_dirs, "amd_fidelityfx_dx12.dll")
                    && !missing.contains(&"amd_fidelityfx_dx12.dll")
                {
                    missing.push("amd_fidelityfx_dx12.dll");
                }
            }
            "mvfg" => {}
            "dlss" | "streamline" => {
                if !has_file_in_dirs(&dlss_dirs, "nvngx_dlssg.dll") {
                    missing.push("nvngx_dlssg.dll");
                }
                if matches!(sel.fg_backend.as_deref(), Some("streamline" | "sl")) {
                    for dll in ["sl.interposer.dll", "sl.dlss_g.dll"] {
                        if !has_file_in_dirs(&sl_dirs, dll) && !missing.contains(&dll) {
                            missing.push(dll);
                        }
                    }
                }
            }
            _ if sel.is_nvidia && sel.upscaler.as_deref() == Some("dlss") => {
                if !has_file_in_dirs(&dlss_dirs, "nvngx_dlssg.dll") {
                    missing.push("nvngx_dlssg.dll");
                }
            }
            _ => {}
        }
    }

    UpscalerDllStatus { missing }
}

/// Evaluates whether required DLLs for the selected upscaler / FG mode are missing.
pub fn evaluate_upscaler_dlls(
    sel: &UpscalerSelection,
    status: &UpscalerDllStatus,
) -> Option<PreflightWarning> {
    if status.missing.is_empty() {
        return None;
    }
    let joined = status.missing.join(", ");
    let hint = if status.missing.iter().any(|d| d.starts_with("libxess") || *d == "libxell.dll") {
        "Install Intel XeSS SDK in Launcher -> Performance -> Upscaler SDKs"
    } else if status.missing.iter().any(|d| d.starts_with("amd_fidelityfx")) {
        "Install AMD FidelityFX SDK in Launcher -> Performance -> Upscaler SDKs"
    } else if sel.upscaler.as_deref() == Some("dlss") || status.missing.contains(&"nvngx_dlssg.dll") {
        "Install DLSS / Streamline DLLs in Launcher -> Upscaler SDKs (MIVC_DLSS_PATH)"
    } else {
        "Install the selected upscaler SDK DLLs via Launcher -> Upscaler SDKs"
    };
    Some(PreflightWarning::new(
        PreflightCode::UpscalerDllMissing,
        PreflightSeverity::Warn,
        format!("Missing SDK DLL: {joined}"),
        hint,
    ))
}

// --- Rule 3: NVIDIA Shader Cache / Heap < 2048 MiB ---

/// Checks whether the NVIDIA driver shader heap (`0x001ABC0F`) is unset (512 MiB)
/// or below `2048` MiB.
pub fn evaluate_nvidia_heap(
    is_nvidia: bool,
    heap_mb: Option<Option<u32>>,
) -> Option<PreflightWarning> {
    if !is_nvidia {
        return None;
    }
    let Some(queried) = heap_mb else {
        return None;
    };
    match queried {
        None => Some(PreflightWarning::new(
            PreflightCode::NvidiaShaderHeapLow,
            PreflightSeverity::Warn,
            format!("NVIDIA shader heap at default 512 MiB (< {NVIDIA_SHADER_HEAP_MIN_MB} MiB)"),
            "Run Admin: MiamiViceRuntime.exe nv-profile --mb 2048",
        )),
        Some(mb) if mb < NVIDIA_SHADER_HEAP_MIN_MB => Some(PreflightWarning::new(
            PreflightCode::NvidiaShaderHeapLow,
            PreflightSeverity::Warn,
            format!("NVIDIA shader heap is {mb} MiB (< {NVIDIA_SHADER_HEAP_MIN_MB} MiB)"),
            "Run Admin: MiamiViceRuntime.exe nv-profile --mb 2048",
        )),
        Some(_) => None,
    }
}

// --- Rule 4: Shader Cache on HDD When SSD Available ---

/// Checks whether the shader/pipeline cache resides on an HDD while an SSD exists.
pub fn evaluate_cache_storage(
    cache_is_hdd: bool,
    cache_drive: Option<char>,
    fastest_ssd: Option<char>,
) -> Option<PreflightWarning> {
    if !cache_is_hdd {
        return None;
    }
    let ssd = fastest_ssd?;
    let hdd = cache_drive.unwrap_or('?');
    Some(PreflightWarning::new(
        PreflightCode::CacheOnHdd,
        PreflightSeverity::Warn,
        format!("Shader/pipeline cache on HDD ({hdd}:) while SSD {ssd}: exists"),
        format!("Enable Pipelines On SSD ({ssd}:\\) in Launcher or MIVC_CACHE_DIR"),
    ))
}

// --- Rule 5: Stray Conflicting DLLs ---

/// Checks for stray conflicting proxy DLLs (`winmm.dll`, `dxgi.dll`, `d3d12.dll`)
/// or the runtime installed directly inside the game folder.
pub fn evaluate_stray_dlls(
    exe_dir: &Path,
    title_dir: &Path,
    mfg_unlocker_on: bool,
    has_file: impl Fn(&Path) -> bool,
) -> Option<PreflightWarning> {
    let same_dir = paths_equal_ci(exe_dir, title_dir);
    if same_dir {
        return Some(PreflightWarning::new(
            PreflightCode::StrayConflictingDll,
            PreflightSeverity::Critical,
            "MiamiViceRuntime is inside the game folder",
            "Extract MiamiVice into its own clean folder (not game_scarlett_master dir)",
        ));
    }
    if !mfg_unlocker_on && has_file(&exe_dir.join("winmm.dll")) {
        return Some(PreflightWarning::new(
            PreflightCode::StrayConflictingDll,
            PreflightSeverity::Critical,
            "Stray winmm.dll beside MiamiViceRuntime.exe",
            "Remove stray winmm.dll (or enable MFG Unlocker if intentional)",
        ));
    }
    if has_file(&title_dir.join("winmm.dll")) {
        return Some(PreflightWarning::new(
            PreflightCode::StrayConflictingDll,
            PreflightSeverity::Critical,
            "Stray winmm.dll inside game folder",
            "Remove stray winmm.dll from the game directory",
        ));
    }
    for proxy in ["dxgi.dll", "d3d12.dll"] {
        if has_file(&exe_dir.join(proxy)) {
            return Some(PreflightWarning::new(
                PreflightCode::StrayConflictingDll,
                PreflightSeverity::Critical,
                format!("Stray {proxy} beside MiamiViceRuntime.exe"),
                format!("Remove conflicting {proxy} proxy from runtime folder"),
            ));
        }
    }
    None
}

fn paths_equal_ci(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim()
            .trim_start_matches(r"\\?\")
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase()
    };
    !norm(a).is_empty() && norm(a) == norm(b)
}

// --- Windows Memory & Storage Probes ---

#[cfg(windows)]
fn query_memory_status_mb() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: zeroed MEMORYSTATUSEX with dwLength initialized to struct size.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status) == 0 {
            return None;
        }
        Some((status.ullTotalPhys >> 20, status.ullTotalPageFile >> 20))
    }
}

#[cfg(not(windows))]
fn query_memory_status_mb() -> Option<(u64, u64)> {
    None
}

fn drive_letter_of(path: &Path) -> Option<char> {
    let raw = path.to_string_lossy();
    let parse = |s: &str| {
        let s = s.trim().trim_start_matches(r"\\?\").trim_start_matches("//?/");
        let mut chars = s.chars();
        let ch = chars.next()?;
        (ch.is_ascii_alphabetic() && chars.next() == Some(':')).then(|| ch.to_ascii_uppercase())
    };
    parse(&raw).or_else(|| {
        std::path::absolute(path)
            .ok()
            .and_then(|abs| parse(&abs.to_string_lossy()))
    })
}

#[cfg(windows)]
fn detect_drive_is_hdd(letter: char) -> bool {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};

    #[repr(C)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 1],
    }
    #[repr(C)]
    #[derive(Default)]
    struct DeviceSeekPenaltyDescriptor {
        version: u32,
        size: u32,
        incurs_seek_penalty: u8,
    }
    #[repr(C)]
    #[derive(Default)]
    struct DeviceTrimDescriptor {
        version: u32,
        size: u32,
        trim_enabled: u8,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sec: *const std::ffi::c_void,
            disp: u32,
            flags: u32,
            template: HANDLE,
        ) -> HANDLE;
        fn DeviceIoControl(
            device: HANDLE,
            code: u32,
            in_buf: *const std::ffi::c_void,
            in_size: u32,
            out_buf: *mut std::ffi::c_void,
            out_size: u32,
            returned: *mut u32,
            overlapped: *mut std::ffi::c_void,
        ) -> i32;
    }

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const PROPERTY_STANDARD_QUERY: u32 = 0;
    const SEEK_PENALTY_PROP: u32 = 7;
    const TRIM_PROP: u32 = 8;

    let vol = format!(r"\\.\{}:", letter.to_ascii_uppercase());
    let wide: Vec<u16> = OsStr::new(&vol).encode_wide().chain(Some(0)).collect();
    // SAFETY: read-attribute volume handle open and fixed-size DeviceIoControl queries.
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return false;
        }
        let query_prop = |prop_id: u32, out_ptr: *mut std::ffi::c_void, out_len: u32| -> bool {
            let q = StoragePropertyQuery {
                property_id: prop_id,
                query_type: PROPERTY_STANDARD_QUERY,
                additional_parameters: [0],
            };
            let mut returned = 0u32;
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                (&raw const q).cast(),
                size_of::<StoragePropertyQuery>() as u32,
                out_ptr,
                out_len,
                &raw mut returned,
                std::ptr::null_mut(),
            ) != 0
                && returned >= out_len
        };

        let mut seek = DeviceSeekPenaltyDescriptor::default();
        let seek_ok = query_prop(
            SEEK_PENALTY_PROP,
            (&raw mut seek).cast(),
            size_of::<DeviceSeekPenaltyDescriptor>() as u32,
        );
        let is_hdd = if seek_ok {
            seek.incurs_seek_penalty != 0
        } else {
            let mut trim = DeviceTrimDescriptor::default();
            let trim_ok = query_prop(
                TRIM_PROP,
                (&raw mut trim).cast(),
                size_of::<DeviceTrimDescriptor>() as u32,
            );
            trim_ok && trim.trim_enabled == 0
        };
        let _ = CloseHandle(handle);
        is_hdd
    }
}

#[cfg(not(windows))]
fn detect_drive_is_hdd(_letter: char) -> bool {
    false
}

#[cfg(windows)]
fn detect_fastest_ssd() -> Option<char> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            avail: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }

    const DRIVE_FIXED: u32 = 3;
    const MIN_FREE_BYTES: u64 = 4u64 << 30;

    let mut best: Option<(char, u64)> = None;
    for letter in 'C'..='Z' {
        let root = format!("{letter}:\\");
        let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
        // SAFETY: NUL-terminated root path queries.
        unsafe {
            if GetDriveTypeW(wide.as_ptr()) != DRIVE_FIXED {
                continue;
            }
            if detect_drive_is_hdd(letter) {
                continue;
            }
            let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
            if GetDiskFreeSpaceExW(wide.as_ptr(), &raw mut avail, &raw mut total, &raw mut free) != 0
                && avail >= MIN_FREE_BYTES
                && best.is_none_or(|(_, best_avail)| avail > best_avail)
            {
                best = Some((letter, avail));
            }
        }
    }
    best.map(|(l, _)| l)
}

#[cfg(not(windows))]
fn detect_fastest_ssd() -> Option<char> {
    None
}

// --- SMBIOS Type 17 RAM Speed Check ---

/// Reads SMBIOS Type 17 (Memory Device) tables via `GetSystemFirmwareTable('RSMB', 0)`.
/// Returns `Some((configured_mts, rated_mts))` if any populated DIMM is running
/// meaningfully below its rated speed (e.g., 2133 vs 3200 MT/s).
#[cfg(windows)]
fn check_ram_below_rated() -> Option<(u16, u16)> {
    const RSMB: u32 = u32::from_be_bytes(*b"RSMB");
    unsafe extern "system" {
        fn GetSystemFirmwareTable(
            provider: u32,
            id: u32,
            buf: *mut u8,
            size: u32,
        ) -> u32;
    }
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, std::ptr::null_mut(), 0) };
    if !(16..=4 * 1024 * 1024).contains(&size) {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let got = unsafe { GetSystemFirmwareTable(RSMB, 0, buf.as_mut_ptr(), size) };
    if got < 16 || got > size {
        return None;
    }
    // RawSMBIOSData header is 8 bytes; table data starts at offset 8.
    parse_smbios_ram_below_rated(&buf[8..got as usize])
}

/// Parses raw SMBIOS table bytes (after the 8-byte `RawSMBIOSData` header)
/// for Type 17 (Memory Device) entries running meaningfully below their rated
/// speed.
fn parse_smbios_ram_below_rated(data: &[u8]) -> Option<(u16, u16)> {
    let mut i = 0usize;
    let mut worst: Option<(u16, u16)> = None;
    while i + 4 <= data.len() {
        let kind = data[i];
        let len = data[i + 1] as usize;
        if len < 4 || i + len > data.len() {
            break;
        }
        // SMBIOS Type 17: Memory Device
        // Offset 0x0C: Size (u16; 0 = empty slot, 0xFFFF = unknown)
        // Offset 0x15: Speed (rated MT/s, u16)
        // Offset 0x20: Configured Memory Speed (MT/s, u16, SMBIOS 2.7+)
        if kind == 17 && len >= 0x22 {
            let mem_size = u16::from_le_bytes([data[i + 0x0C], data[i + 0x0D]]);
            let rated = u16::from_le_bytes([data[i + 0x15], data[i + 0x16]]);
            let configured = u16::from_le_bytes([data[i + 0x20], data[i + 0x21]]);
            if mem_size != 0
                && mem_size != 0xFFFF
                && (2400..20000).contains(&rated)
                && configured >= 1600
                && configured.saturating_add(200) < rated
            {
                worst = Some(match worst {
                    Some((c, r)) if c <= configured => (c, r),
                    _ => (configured, rated),
                });
            }
        }
        // Advance past formatted area + double-NUL string section.
        let mut j = i + len;
        let mut terminated = false;
        while j + 1 < data.len() {
            if data[j] == 0 && data[j + 1] == 0 {
                j += 2;
                terminated = true;
                break;
            }
            j += 1;
        }
        if !terminated {
            break;
        }
        i = j;
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type17(mem_size: u16, rated: u16, configured: u16, strings: &[u8]) -> Vec<u8> {
        let mut t = vec![0u8; 0x28];
        t[0] = 17;
        t[1] = t.len() as u8;
        t[0x0C..0x0E].copy_from_slice(&mem_size.to_le_bytes());
        t[0x15..0x17].copy_from_slice(&rated.to_le_bytes());
        t[0x20..0x22].copy_from_slice(&configured.to_le_bytes());
        if strings.is_empty() {
            t.extend_from_slice(&[0, 0]);
        } else {
            t.extend_from_slice(strings);
            t.push(0);
        }
        t
    }

    #[test]
    fn detects_xmp_off_and_picks_slowest_populated_dimm() {
        let mut table = Vec::new();
        table.extend_from_slice(&[0, 8, 0, 0, 0, 0, 0, 0]);
        table.extend_from_slice(b"BIOS\0\0");
        table.extend_from_slice(&type17(16384, 3200, 3200, b"DIMM_A1\0"));
        assert_eq!(parse_smbios_ram_below_rated(&table), None);

        table.extend_from_slice(&type17(16384, 3600, 2666, b"DIMM_A2\0"));
        table.extend_from_slice(&type17(16384, 3200, 2133, b"DIMM_B2\0"));
        assert_eq!(parse_smbios_ram_below_rated(&table), Some((2133, 3200)));
    }

    #[test]
    fn ignores_empty_and_unknown_size_slots() {
        let mut table = Vec::new();
        table.extend_from_slice(&type17(0, 3200, 2133, &[]));
        table.extend_from_slice(&type17(0xFFFF, 3200, 2133, &[]));
        assert_eq!(parse_smbios_ram_below_rated(&table), None);
    }

    #[test]
    fn ignores_out_of_range_configured_speeds_without_overflowing() {
        for configured in [u16::MAX - 100, u16::MAX] {
            let table = type17(16384, 3200, configured, &[]);
            assert_eq!(parse_smbios_ram_below_rated(&table), None);
        }
    }

    #[test]
    fn handles_truncated_and_malformed_tables_without_panicking() {
        assert_eq!(parse_smbios_ram_below_rated(&[]), None);
        assert_eq!(parse_smbios_ram_below_rated(&[17, 2, 0, 0]), None);
        assert_eq!(parse_smbios_ram_below_rated(&[17, 0x28, 0, 0, 0, 0]), None);
        let mut unterminated = type17(16384, 3200, 2133, &[]);
        unterminated.pop();
        assert_eq!(parse_smbios_ram_below_rated(&unterminated), Some((2133, 3200)));
    }

    #[test]
    fn page_file_rule_guards_16gb_ram_and_series_x() {
        // 16 GB RAM + Series X + 8 GB pagefile (commit 24,462 < 24,576) -> warns Critical
        let w = evaluate_page_file(16_270, 16_270 + 8192, true).expect("16 GB + commit < 24 GiB warns");
        assert_eq!(w.code, PreflightCode::PageFileSmall);
        assert_eq!(w.severity, PreflightSeverity::Critical);

        // 16 GB RAM + Series S + 8 GB pagefile with commit 24,462 (< 24,576) -> warns Warn
        let w_s = evaluate_page_file(16_270, 16_270 + 8192, false).expect("16 GB + commit < 24 GiB warns");
        assert_eq!(w_s.code, PreflightCode::PageFileSmall);
        assert_eq!(w_s.severity, PreflightSeverity::Warn);

        // 16 GB RAM + 10 GB pagefile (commit >= 24,576 and PF >= 8,192) -> ok on both Series S & X
        assert_eq!(evaluate_page_file(16_270, 16_270 + 10_240, false), None);
        assert_eq!(evaluate_page_file(16_270, 16_270 + 10_240, true), None);

        // 8 GB RAM + 8 GB pagefile (commit 16,384 < 24,576) -> warns
        assert!(evaluate_page_file(8_192, 16_384, false).is_some());

        // 8 GB RAM + 16 GB pagefile (commit 24,576 >= 24,576 and PF >= 8,192) -> ok
        assert_eq!(evaluate_page_file(8_192, 24_576, false), None);

        // 32 GB RAM + 4 GB pagefile (PF < 8,192) -> warns; 8 GB pagefile -> ok
        assert!(evaluate_page_file(32_768, 32_768 + 4096, true).is_some());
        assert_eq!(evaluate_page_file(32_768, 32_768 + 8192, true), None);

        // Unknown commit limit -> silent
        assert_eq!(evaluate_page_file(16_384, 0, true), None);
    }

    #[test]
    fn upscaler_dll_rule_reports_missing_sdk_libraries() {
        let sel = UpscalerSelection {
            upscaler: Some("dlss".to_owned()),
            frame_generation: Some("2x".to_owned()),
            ..Default::default()
        };
        assert_eq!(evaluate_upscaler_dlls(&sel, &UpscalerDllStatus::default()), None);

        let missing_dlss = UpscalerDllStatus {
            missing: vec!["nvngx_dlss.dll", "nvngx_dlssg.dll"],
        };
        let w = evaluate_upscaler_dlls(&sel, &missing_dlss).expect("missing DLSS DLLs");
        assert_eq!(w.code, PreflightCode::UpscalerDllMissing);
        assert!(w.title.contains("nvngx_dlss.dll"));
        assert!(w.hint.contains("DLSS"));

        let missing_fsr = UpscalerDllStatus {
            missing: vec!["amd_fidelityfx_upscaler_dx12.dll"],
        };
        let w_fsr = evaluate_upscaler_dlls(&UpscalerSelection::default(), &missing_fsr).unwrap();
        assert!(w_fsr.hint.contains("FidelityFX"));

        let missing_xess = UpscalerDllStatus {
            missing: vec!["libxess.dll"],
        };
        let w_xess = evaluate_upscaler_dlls(&UpscalerSelection::default(), &missing_xess).unwrap();
        assert!(w_xess.hint.contains("XeSS"));
    }

    #[test]
    fn nvidia_heap_rule_requires_2048_mib() {
        assert_eq!(evaluate_nvidia_heap(false, Some(None)), None);
        assert_eq!(evaluate_nvidia_heap(true, None), None);
        assert!(evaluate_nvidia_heap(true, Some(None)).is_some());
        assert!(evaluate_nvidia_heap(true, Some(Some(512))).is_some());
        assert!(evaluate_nvidia_heap(true, Some(Some(1024))).is_some());
        assert_eq!(evaluate_nvidia_heap(true, Some(Some(2048))), None);
    }

    #[test]
    fn cache_storage_rule_warns_only_when_cache_on_hdd_and_ssd_exists() {
        assert_eq!(evaluate_cache_storage(false, Some('C'), Some('C')), None);
        assert_eq!(evaluate_cache_storage(true, Some('D'), None), None);
        let w = evaluate_cache_storage(true, Some('D'), Some('C')).expect("HDD cache with SSD available");
        assert_eq!(w.code, PreflightCode::CacheOnHdd);
        assert!(w.title.contains("D:"));
        assert!(w.hint.contains("C:"));
    }

    #[test]
    fn stray_dll_rule_detects_winmm_proxies_and_same_dir_install() {
        let exe = Path::new(r"C:\MiamiVice\bin");
        let game = Path::new(r"D:\Games\Vice");

        // Clean setup -> ok
        assert_eq!(evaluate_stray_dlls(exe, game, false, |_| false), None);

        // Runtime extracted directly in game folder -> critical
        let same = evaluate_stray_dlls(game, game, false, |_| false).expect("same dir warned");
        assert_eq!(same.code, PreflightCode::StrayConflictingDll);

        // Stray winmm.dll beside runtime without MFG Unlocker -> critical; with MFG Unlocker -> ok
        let stray_rt = evaluate_stray_dlls(exe, game, false, |p| p == exe.join("winmm.dll"))
            .expect("stray winmm beside runtime");
        assert!(stray_rt.title.contains("winmm.dll"));
        assert_eq!(evaluate_stray_dlls(exe, game, true, |p| p == exe.join("winmm.dll")), None);

        // Stray winmm.dll in game dir -> always critical
        let stray_game = evaluate_stray_dlls(exe, game, true, |p| p == game.join("winmm.dll"))
            .expect("stray winmm in game dir");
        assert!(stray_game.title.contains("game folder"));

        // Stray dxgi.dll beside runtime -> critical
        let stray_dxgi = evaluate_stray_dlls(exe, game, false, |p| p == exe.join("dxgi.dll"))
            .expect("stray dxgi beside runtime");
        assert!(stray_dxgi.title.contains("dxgi.dll"));
    }
}
