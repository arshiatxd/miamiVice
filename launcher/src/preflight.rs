// --- Client Preflight Checks & Remediation Hints ---
//! Evaluates client environment prerequisites (page file, upscaler/FG DLLs,
//! NVIDIA shader heap, GPU driver freshness, HDD cache placement, and stray
//! proxy DLLs) matching the runtime `@preflight-overlay` contract.

use std::path::{Path, PathBuf};

use crate::config::{FrameGenChoice, LauncherConfig, UpscalerChoice};
use crate::gpu::{GpuVendor, HardwareInfo};
use crate::nvheap::{HeapStatus, NVIDIA_SHADER_HEAP_MIN_MB};

/// Ordered preflight warning codes matching `mivc_gpu::overlay` / `advisor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PreflightCode {
    PageFileSmall,
    UpscalerDllMissing,
    NvidiaShaderHeapLow,
    GpuDriverOutdated,
    CacheOnHdd,
    StrayConflictingDll,
}

impl PreflightCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PageFileSmall => "PAGE_FILE_SMALL",
            Self::UpscalerDllMissing => "UPSCALER_DLL_MISSING",
            Self::NvidiaShaderHeapLow => "NVIDIA_SHADER_HEAP_LOW",
            Self::GpuDriverOutdated => "GPU_DRIVER_OUTDATED",
            Self::CacheOnHdd => "CACHE_ON_HDD",
            Self::StrayConflictingDll => "STRAY_CONFLICTING_DLL",
        }
    }
}

/// One actionable preflight notice rendered on Home/Game panels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightWarning {
    pub code: PreflightCode,
    pub title: String,
    pub detail: String,
    pub hint: String,
}

/// True unless `MIVC_PREFLIGHT_OVERLAY` is `"0"`, `"off"`, `"false"`, or `"hidden"`.
pub fn overlay_enabled() -> bool {
    let Ok(raw) = std::env::var("MIVC_PREFLIGHT_OVERLAY") else {
        return true;
    };
    !matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "off" | "false" | "hidden"
    )
}

/// True when `MIVC_NO_ADVISOR=1` silences all preflight checks.
pub fn advisor_disabled() -> bool {
    std::env::var("MIVC_NO_ADVISOR").is_ok_and(|v| v.trim() == "1")
}

/// Inspects live disk paths, environment variables, and hardware telemetry for preflight warnings.
pub fn collect_warnings(
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
    heap: &HeapStatus,
) -> Vec<PreflightWarning> {
    if advisor_disabled() || !overlay_enabled() {
        return Vec::new();
    }
    let cache_is_hdd = if cfg.cache_root.trim().is_empty() {
        false
    } else {
        crate::gpu::detect_storage_kind(&cfg.cache_root).0.is_hdd()
    };
    let dll_state = probe_upscaler_dlls(cfg);
    let stray = probe_stray_dlls(cfg);
    evaluate_preflight(&PreflightSnapshot {
        cfg,
        hw,
        heap,
        cache_is_hdd,
        dlls: dll_state,
        stray,
    })
}

/// Deterministic input snapshot for preflight evaluation and unit tests.
pub struct PreflightSnapshot<'a> {
    pub cfg: &'a LauncherConfig,
    pub hw: &'a HardwareInfo,
    pub heap: &'a HeapStatus,
    pub cache_is_hdd: bool,
    pub dlls: UpscalerDllPresence,
    pub stray: StrayDllFindings,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UpscalerDllPresence {
    pub dlss_sr: bool,
    pub dlss_fg: bool,
    pub fsr_sr: bool,
    pub fsr_fg: bool,
    pub xess_sr: bool,
    pub xess_fg: bool,
}

#[derive(Debug, Clone, Default)]
pub struct StrayDllFindings {
    pub runtime_winmm: bool,
    pub game_winmm: bool,
    pub runtime_dxgi_or_d3d12: Option<&'static str>,
    pub runtime_inside_game_dir: bool,
}

/// Evaluates all 6 ordered preflight rules from a deterministic snapshot.
pub fn evaluate_preflight(snap: &PreflightSnapshot<'_>) -> Vec<PreflightWarning> {
    let mut out = Vec::new();
    let cfg = snap.cfg;
    let hw = snap.hw;

    // 1. PAGE_FILE_SMALL
    if hw.page_file_small(cfg.effective_console_series_x()) {
        out.push(PreflightWarning {
            code: PreflightCode::PageFileSmall,
            title: "Small Windows Page File".into(),
            detail: format!(
                "Page file is {:.1} GiB (commit limit {:.1} GiB for {:.1} GiB RAM).",
                hw.page_file_mb() as f64 / 1024.0,
                hw.commit_limit_mb as f64 / 1024.0,
                hw.total_ram_mb as f64 / 1024.0,
            ),
            hint: "Set Windows page file to System managed or >=16 GiB on SSD (or switch to Series S on <=16 GiB RAM).".into(),
        });
    }

    // 2. UPSCALER_DLL_MISSING
    if let Some((title, detail)) = check_upscaler_dlls(cfg, hw, &snap.dlls) {
        out.push(PreflightWarning {
            code: PreflightCode::UpscalerDllMissing,
            title,
            detail,
            hint: "Fetch missing SDKs in Performance > Upscaler SDKs, or switch Upscaler / Frame Gen.".into(),
        });
    }

    // 3. NVIDIA_SHADER_HEAP_LOW (< 2048 MiB)
    if hw.vendor == GpuVendor::Nvidia {
        let heap_mb = match snap.heap {
            HeapStatus::Default => Some(512),
            HeapStatus::Set(mb) | HeapStatus::OldName(mb) if *mb < NVIDIA_SHADER_HEAP_MIN_MB => Some(*mb),
            _ => None,
        };
        if let Some(mb) = heap_mb {
            out.push(PreflightWarning {
                code: PreflightCode::NvidiaShaderHeapLow,
                title: format!("NVIDIA Shader Heap {mb} MiB (< {NVIDIA_SHADER_HEAP_MIN_MB} MiB)"),
                detail: "Driver shader heap below 2048 MiB can cause 0x887A0005 Device Lost crashes in long sessions.".into(),
                hint: format!("Click Fix Heap below or run MiamiViceRuntime.exe nv-profile --mb {NVIDIA_SHADER_HEAP_MIN_MB} (Admin)."),
            });
        }
    }

    // 4. GPU_DRIVER_OUTDATED
    if let Some(reason) = hw.driver_outdated_reason() {
        out.push(PreflightWarning {
            code: PreflightCode::GpuDriverOutdated,
            title: "Outdated or Crash-Prone GPU Driver".into(),
            detail: reason,
            hint: "Update your GPU driver to the latest WHQL release (NVIDIA 576+ / AMD Adrenalin 26.x+ with OPTIONS22).".into(),
        });
    }

    // 5. CACHE_ON_HDD
    if snap.cache_is_hdd && !cfg.pipelines_on_ssd
        && let Some(ssd) = hw.fastest_ssd
    {
        out.push(PreflightWarning {
            code: PreflightCode::CacheOnHdd,
            title: "Shader/Pipeline Cache on HDD".into(),
            detail: format!("Cache Root is on a mechanical HDD while SSD {ssd}: is available."),
            hint: format!("Enable Pipelines On SSD in Performance > Streaming, or move Cache Root to {ssd}:\\miamivice-cache."),
        });
    }

    // 6. STRAY_CONFLICTING_DLL
    if let Some(detail) = describe_stray_dlls(&snap.stray) {
        out.push(PreflightWarning {
            code: PreflightCode::StrayConflictingDll,
            title: "Conflicting DLL or Layout Detected".into(),
            detail,
            hint: "Remove stray winmm.dll / dxgi.dll / d3d12.dll and keep the runtime folder separate from the game folder.".into(),
        });
    }

    out
}

fn check_upscaler_dlls(
    cfg: &LauncherConfig,
    hw: &HardwareInfo,
    dlls: &UpscalerDllPresence,
) -> Option<(String, String)> {
    let mut missing: Vec<&'static str> = Vec::new();
    match cfg.upscaler {
        UpscalerChoice::NvidiaDlss => {
            if !dlls.dlss_sr {
                missing.push("nvngx_dlss.dll");
            }
        }
        UpscalerChoice::AmdFsr => {
            if !dlls.fsr_sr {
                missing.push("amd_fidelityfx_loader_dx12.dll / amd_fidelityfx_upscaler_dx12.dll");
            }
        }
        UpscalerChoice::IntelXess => {
            if !dlls.xess_sr {
                missing.push("libxess.dll");
            }
        }
        UpscalerChoice::Auto => {
            if hw.vendor == GpuVendor::Nvidia && !dlls.dlss_sr && !dlls.fsr_sr {
                missing.push("nvngx_dlss.dll");
            } else if hw.vendor == GpuVendor::Amd && !dlls.fsr_sr {
                missing.push("amd_fidelityfx_upscaler_dx12.dll");
            } else if hw.vendor == GpuVendor::Intel && !dlls.xess_sr && !dlls.fsr_sr {
                missing.push("libxess.dll");
            }
        }
        UpscalerChoice::Native => {}
    }

    if cfg.upscaler != UpscalerChoice::Native {
        match cfg.frame_gen {
            FrameGenChoice::DlssFg if !dlls.dlss_fg => missing.push("nvngx_dlssg.dll"),
            FrameGenChoice::Fsr3 if !dlls.fsr_fg => missing.push("amd_fidelityfx_framegeneration_dx12.dll"),
            FrameGenChoice::XessFg if !dlls.xess_fg => missing.push("libxess_fg.dll / libxell.dll"),
            _ => {}
        }
    }

    if missing.is_empty() {
        None
    } else {
        Some((
            "Selected Upscaler / FG DLL Missing".into(),
            format!("Missing: {}.", missing.join(", ")),
        ))
    }
}

fn describe_stray_dlls(stray: &StrayDllFindings) -> Option<String> {
    let mut parts = Vec::new();
    if stray.runtime_winmm {
        parts.push("winmm.dll beside MiamiViceRuntime.exe".to_owned());
    }
    if stray.game_winmm {
        parts.push("winmm.dll in game folder".to_owned());
    }
    if let Some(dll) = stray.runtime_dxgi_or_d3d12 {
        parts.push(format!("stray {dll} beside MiamiViceRuntime.exe"));
    }
    if stray.runtime_inside_game_dir {
        parts.push("MiamiViceRuntime.exe extracted inside game folder".to_owned());
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("; "))
    }
}

/// Probes the filesystem and env vars for DLSS / FSR / XeSS SDK DLLs.
pub fn probe_upscaler_dlls(cfg: &LauncherConfig) -> UpscalerDllPresence {
    let rt = Path::new(&cfg.runtime_dir);
    let mut dlss_dirs = vec![
        rt.join("nvidia-sdk").join("Streamline").join("bin").join("x64"),
        rt.join("dlss"),
        rt.join("streamline"),
        rt.to_path_buf(),
    ];
    if let Ok(p) = std::env::var("MIVC_DLSS_PATH")
        && !p.trim().is_empty()
    {
        dlss_dirs.insert(0, PathBuf::from(p.trim()));
    }
    let dlss_sr = dlss_dirs.iter().any(|d| d.join("nvngx_dlss.dll").is_file());
    let sm86_fg = cfg.dlssg_sm86_enabled && crate::sm86::installed(&cfg.runtime_dir);
    let sl_fg = dlss_dirs
        .iter()
        .any(|d| d.join("nvngx_dlssg.dll").is_file() && d.join("sl.interposer.dll").is_file() && d.join("sl.dlss_g.dll").is_file());
    let dlss_fg = sm86_fg || sl_fg;

    let mut fsr_dirs = vec![
        rt.join("amd-sdk").join("FidelityFX").join("bin"),
        rt.join("fsr"),
        rt.to_path_buf(),
    ];
    if let Ok(p) = std::env::var("MIVC_FSR_PATH")
        && !p.trim().is_empty()
    {
        fsr_dirs.insert(0, PathBuf::from(p.trim()));
    }
    let fsr_sr = fsr_dirs
        .iter()
        .any(|d| d.join("amd_fidelityfx_loader_dx12.dll").is_file() && d.join("amd_fidelityfx_upscaler_dx12.dll").is_file());
    let fsr_fg = fsr_dirs
        .iter()
        .any(|d| d.join("amd_fidelityfx_framegeneration_dx12.dll").is_file());

    let mut xess_dirs = vec![crate::xess::dir(&cfg.runtime_dir), rt.to_path_buf()];
    if let Ok(p) = std::env::var("MIVC_XESS_PATH")
        && !p.trim().is_empty()
    {
        xess_dirs.insert(0, PathBuf::from(p.trim()));
    }
    let xess_sr = xess_dirs.iter().any(|d| d.join("libxess.dll").is_file());
    let xess_fg = xess_sr
        && xess_dirs
            .iter()
            .any(|d| d.join("libxess_fg.dll").is_file() && d.join("libxell.dll").is_file());

    UpscalerDllPresence {
        dlss_sr,
        dlss_fg,
        fsr_sr,
        fsr_fg,
        xess_sr,
        xess_fg,
    }
}

/// Probes runtime and game folders for stray `winmm.dll`, `dxgi.dll`, `d3d12.dll`, or mixed folders.
pub fn probe_stray_dlls(cfg: &LauncherConfig) -> StrayDllFindings {
    let rt_dir = Path::new(&cfg.runtime_dir);
    let mfg_on = std::env::var("MIVC_MFG_UNLOCKER").is_ok_and(|v| v.trim() == "1")
        || crate::modcatalog::is_on(&cfg.runtime_dir, "mfg_unlocker");
    let runtime_winmm = !mfg_on && rt_dir.join("winmm.dll").is_file();
    let runtime_dxgi_or_d3d12 = if rt_dir.join("dxgi.dll").is_file() {
        Some("dxgi.dll")
    } else if rt_dir.join("d3d12.dll").is_file() {
        Some("d3d12.dll")
    } else {
        None
    };

    let game_dir = Path::new(&cfg.game_exe).parent();
    let game_winmm = game_dir.is_some_and(|d| d.join("winmm.dll").is_file());
    let runtime_inside_game_dir = game_dir.is_some_and(|d| {
        d.join("MiamiViceRuntime.exe").is_file() || d.join("victory.exe").is_file()
    });

    StrayDllFindings {
        runtime_winmm,
        game_winmm,
        runtime_dxgi_or_d3d12,
        runtime_inside_game_dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HardwarePreset;

    fn base_ok_snapshot<'a>(
        cfg: &'a LauncherConfig,
        hw: &'a HardwareInfo,
        heap: &'a HeapStatus,
    ) -> PreflightSnapshot<'a> {
        PreflightSnapshot {
            cfg,
            hw,
            heap,
            cache_is_hdd: false,
            dlls: UpscalerDllPresence {
                dlss_sr: true,
                dlss_fg: true,
                fsr_sr: true,
                fsr_fg: true,
                xess_sr: true,
                xess_fg: true,
            },
            stray: StrayDllFindings::default(),
        }
    }

    #[test]
    fn healthy_system_emits_no_preflight_warnings() {
        let mut cfg = LauncherConfig::default();
        cfg.preset = HardwarePreset::XboxSeriesX;
        let hw = HardwareInfo {
            vendor: GpuVendor::Nvidia,
            total_ram_mb: 32_768,
            commit_limit_mb: 49_152,
            fastest_ssd: Some('C'),
            ..HardwareInfo::default()
        };
        let heap = HeapStatus::Set(2048);
        let warnings = evaluate_preflight(&base_ok_snapshot(&cfg, &hw, &heap));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn all_six_preflight_warnings_trigger_in_priority_order() {
        let mut cfg = LauncherConfig::default();
        cfg.preset = HardwarePreset::XboxSeriesX;
        cfg.upscaler = UpscalerChoice::NvidiaDlss;
        cfg.frame_gen = FrameGenChoice::DlssFg;
        cfg.pipelines_on_ssd = false;

        let umd = (32u64 << 48) | (0u64 << 32) | (15u64 << 16) | 6636u64; // 566.36 (< 570.00)
        let hw = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 4070".into(),
            vendor: GpuVendor::Nvidia,
            device_id: 0x2786,
            vram_mb: 12_288,
            driver_umd_version: Some(umd),
            d3d12_options22_byte_offset_views: Some(true),
            total_ram_mb: 16_384,
            commit_limit_mb: 20_480, // 4 GB page file (< 8 GB & commit < 24 GB)
            fastest_ssd: Some('C'),
            ..HardwareInfo::default()
        };
        let heap = HeapStatus::Set(1024); // < 2048 MiB
        let snap = PreflightSnapshot {
            cfg: &cfg,
            hw: &hw,
            heap: &heap,
            cache_is_hdd: true,
            dlls: UpscalerDllPresence::default(),
            stray: StrayDllFindings {
                runtime_winmm: false,
                game_winmm: true,
                runtime_dxgi_or_d3d12: None,
                runtime_inside_game_dir: false,
            },
        };
        let warnings = evaluate_preflight(&snap);
        let codes: Vec<PreflightCode> = warnings.iter().map(|w| w.code).collect();
        assert_eq!(
            codes,
            vec![
                PreflightCode::PageFileSmall,
                PreflightCode::UpscalerDllMissing,
                PreflightCode::NvidiaShaderHeapLow,
                PreflightCode::GpuDriverOutdated,
                PreflightCode::CacheOnHdd,
                PreflightCode::StrayConflictingDll,
            ]
        );
    }

    #[test]
    fn xess_and_fsr_missing_dlls_are_detected() {
        let mut cfg = LauncherConfig::default();
        cfg.upscaler = UpscalerChoice::IntelXess;
        cfg.frame_gen = FrameGenChoice::XessFg;
        let hw = HardwareInfo {
            vendor: GpuVendor::Intel,
            total_ram_mb: 32_768,
            commit_limit_mb: 49_152,
            ..HardwareInfo::default()
        };
        let heap = HeapStatus::Unavailable;
        let mut snap = base_ok_snapshot(&cfg, &hw, &heap);
        snap.dlls.xess_sr = false;
        snap.dlls.xess_fg = false;
        let w_xess = evaluate_preflight(&snap);
        assert_eq!(w_xess.len(), 1);
        assert_eq!(w_xess[0].code, PreflightCode::UpscalerDllMissing);
        assert!(w_xess[0].detail.contains("libxess.dll"), "{w_xess:?}");

        cfg.upscaler = UpscalerChoice::AmdFsr;
        cfg.frame_gen = FrameGenChoice::Fsr3;
        let mut snap_fsr = base_ok_snapshot(&cfg, &hw, &heap);
        snap_fsr.dlls.fsr_sr = false;
        snap_fsr.dlls.fsr_fg = false;
        let w_fsr = evaluate_preflight(&snap_fsr);
        assert_eq!(w_fsr.len(), 1);
        assert!(w_fsr[0].detail.contains("amd_fidelityfx"), "{w_fsr:?}");
    }

    #[test]
    fn pipelines_on_ssd_suppresses_cache_on_hdd_warning() {
        let mut cfg = LauncherConfig::default();
        cfg.pipelines_on_ssd = true;
        let hw = HardwareInfo {
            vendor: GpuVendor::Amd,
            total_ram_mb: 32_768,
            commit_limit_mb: 49_152,
            fastest_ssd: Some('C'),
            ..HardwareInfo::default()
        };
        let heap = HeapStatus::Unavailable;
        let mut snap = base_ok_snapshot(&cfg, &hw, &heap);
        snap.cache_is_hdd = true;
        assert!(evaluate_preflight(&snap).is_empty());
    }
}
