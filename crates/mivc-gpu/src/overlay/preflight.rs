//! Faint, dismissible client-preflight warning banner (`Place::TopRight`).
//!
//! Populated once at startup from `apps/mivc/src/advisor.rs` / `run.rs` via
//! [`set_warnings`] and rendered directly inside `overlay::record` without
//! modifying `host.rs`. Dismissible via `F9` or suppressed via
//! `MIVC_PREFLIGHT_OVERLAY=0`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use super::canvas::{self, BODY_FACE, Canvas, TITLE_FACE, palette};

// --- Preflight Warning Contract & Thresholds ---

/// Minimum Windows page file size (MiB) before warning.
pub const PAGE_FILE_MIN_MB: u64 = 8192;
/// Physical RAM threshold (MiB) at or below which <= 16 GiB safeguards apply.
pub const LOW_RAM_THRESHOLD_MB: u64 = 16_896;
/// Physical RAM threshold (MiB) at or below which <= 10 GiB safeguards apply.
pub const SMALL_RAM_THRESHOLD_MB: u64 = 10_240;
/// Recommended page file floor (MiB) for <= 16 GiB + Series X or <= 10 GiB RAM.
pub const LOW_RAM_PAGE_FILE_MIN_MB: u64 = 12_288;
/// Minimum NVIDIA shader cache / heap size (MiB) (`0x001ABC0F`).
pub const NVIDIA_SHADER_HEAP_MIN_MB: u32 = 2048;
/// Minimum recommended NVIDIA display driver version (`570.00`).
pub const NVIDIA_MIN_DRIVER_VERSION: u32 = 57000;
/// Known crash-prone NVIDIA driver branch (`572.00..573.00`).
pub const NVIDIA_CRASH_BRANCH_RANGE: (u32, u32) = (57200, 57300);
/// Known crash-prone AMD UMD version (`32.0.21045.29003`).
pub const AMD_CRASH_UMD_VERSION: u64 = (32u64 << 48) | (21045u64 << 16) | 29003u64;

/// Canonical preflight warning identifiers shared with the launcher UI.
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
    /// Stable wire/log identifier matching the launcher preflight strip.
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

/// Visual priority for a preflight warning item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreflightSeverity {
    Warn,
    Critical,
}

/// Actionable client-preflight warning displayed in the faint corner pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightWarning {
    pub code: PreflightCode,
    pub title: String,
    pub hint: String,
    pub severity: PreflightSeverity,
}

impl PreflightWarning {
    pub fn new(
        code: PreflightCode,
        severity: PreflightSeverity,
        title: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            code,
            title: title.into(),
            hint: hint.into(),
            severity,
        }
    }
}

// --- Static Warning State & Dismissal ---

static WARNINGS: OnceLock<Vec<PreflightWarning>> = OnceLock::new();
static SHOWN: AtomicBool = AtomicBool::new(false);
static DISMISSED: AtomicBool = AtomicBool::new(false);
static DISMISSED_AT_MS: AtomicU64 = AtomicU64::new(0);
static F9_DOWN: AtomicBool = AtomicBool::new(false);

fn elapsed_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Populates the startup preflight warning list and activates the faint
/// top-right corner banner when warnings are present and enabled.
pub fn set_warnings(mut warnings: Vec<PreflightWarning>) {
    warnings.sort_by_key(|w| w.code);
    warnings.dedup_by_key(|w| w.code);
    let has_warnings = !warnings.is_empty();
    let _ = WARNINGS.set(warnings);
    if has_warnings && mivc_core::config::preflight_overlay_enabled() && !DISMISSED.load(Ordering::Acquire) {
        SHOWN.store(true, Ordering::Release);
        super::show_in_top_right_painted(Arc::new(|w, h| {
            let list = WARNINGS.get()?;
            paint_preflight(list, w, h)
        }));
    } else {
        SHOWN.store(false, Ordering::Release);
        super::hide_top_right();
    }
}

/// Returns the startup preflight warnings registered for this run.
pub fn warnings() -> &'static [PreflightWarning] {
    WARNINGS.get().map_or(&[], Vec::as_slice)
}

/// Whether the preflight warning banner is currently visible.
pub fn is_shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// Dismisses the preflight warning banner cleanly. Returns `true` if it was visible.
pub fn dismiss() -> bool {
    DISMISSED.store(true, Ordering::Release);
    let was_shown = SHOWN.swap(false, Ordering::AcqRel);
    if was_shown {
        DISMISSED_AT_MS.store(elapsed_ms().max(1), Ordering::Release);
        super::hide_top_right();
    }
    was_shown
}

/// Polls `VK_F9` on the active window while the preflight banner is visible so
/// the user can dismiss it even before title input polling starts.
pub(super) fn poll_f9_dismiss() {
    if !SHOWN.load(Ordering::Acquire) {
        return;
    }
    let down = is_f9_pressed_focused();
    let prev = F9_DOWN.swap(down, Ordering::AcqRel);
    if down && !prev {
        dismiss();
    }
}

/// Handles `perf::toggle()` when `F9` was used to dismiss the preflight banner
/// so a single `F9` press does not unexpectedly pop open the performance HUD.
pub(super) fn handle_perf_toggle_if_f9() -> bool {
    if SHOWN.load(Ordering::Acquire) && is_f9_pressed_focused() {
        F9_DOWN.store(true, Ordering::Release);
        dismiss();
        return true;
    }
    let stamp = DISMISSED_AT_MS.load(Ordering::Acquire);
    if stamp != 0 && elapsed_ms().saturating_sub(stamp) <= 300 {
        DISMISSED_AT_MS.store(0, Ordering::Release);
        return true;
    }
    false
}

#[cfg(all(windows, not(test)))]
fn is_f9_pressed_focused() -> bool {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }

    const VK_F9: i32 = 0x78;
    // SAFETY: Win32 window and key state queries with plain integer returns.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&raw mut pid));
        pid == GetCurrentProcessId() && GetAsyncKeyState(VK_F9) < 0
    }
}

#[cfg(not(all(windows, not(test))))]
fn is_f9_pressed_focused() -> bool {
    false
}

// --- D3D12 / DXGI Driver Probe ---

/// Hardware adapter and driver capabilities probed via DXGI + D3D12.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuDriverProbe {
    pub adapter_name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub umd_version: u64,
    pub byte_offset_views: bool,
    pub on_wine: bool,
}

/// Formats a packed 64-bit UMD version (`CheckInterfaceSupport`) as `a.b.c.d`.
pub fn format_umd_version(umd: u64) -> String {
    format!(
        "{}.{}.{}.{}",
        umd >> 48,
        (umd >> 32) & 0xffff,
        (umd >> 16) & 0xffff,
        umd & 0xffff
    )
}

/// Extracts NVIDIA marketing driver version (e.g. `57628` for `576.28`) from UMD.
pub fn nvidia_driver_from_umd(umd: u64) -> Option<u32> {
    if umd == 0 {
        return None;
    }
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    Some((c % 10) * 10_000 + d)
}

/// Probes the primary high-performance GPU adapter for `D3D12_OPTIONS22`
/// (`CreateByteOffsetViewsSupported`) and UMD driver version.
#[cfg(windows)]
pub fn probe_adapter_driver() -> Option<GpuDriverProbe> {
    use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
    use windows::Win32::Graphics::Direct3D12::{D3D12_FEATURE, D3D12CreateDevice, ID3D12Device};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_REMOTE, DXGI_ADAPTER_FLAG_SOFTWARE,
        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1,
        IDXGIFactory6,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{Interface, w};

    let on_wine = unsafe {
        GetModuleHandleW(w!("ntdll.dll"))
            .ok()
            .and_then(|nt| GetProcAddress(nt, windows::core::s!("wine_get_version")))
            .is_some()
    };

    let mut chosen: Option<IDXGIAdapter1> = None;
    // SAFETY: standard DXGI factory enumeration over hardware adapters.
    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory6>() {
            let mut i = 0u32;
            while let Ok(adapter) =
                factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
            {
                i += 1;
                if let Ok(desc) = adapter.GetDesc1() {
                    let sw = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32) != 0;
                    if !sw && desc.VendorId != 0 && desc.DeviceId != 0 {
                        chosen = Some(adapter);
                        break;
                    }
                }
            }
        }
        if chosen.is_none()
            && let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>()
        {
            let mut i = 0u32;
            while let Ok(adapter) = factory.EnumAdapters1(i) {
                i += 1;
                if let Ok(desc) = adapter.GetDesc1() {
                    let sw = (desc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 | DXGI_ADAPTER_FLAG_REMOTE.0) as u32) != 0;
                    if !sw && desc.VendorId != 0 && desc.DeviceId != 0 {
                        chosen = Some(adapter);
                        break;
                    }
                }
            }
        }
    }
    let adapter = chosen?;
    // SAFETY: valid adapter object from DXGI enumeration.
    let desc = unsafe { adapter.GetDesc1() }.ok()?;
    let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
    let adapter_name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_owned();
    // SAFETY: CheckInterfaceSupport queries UMD package version for IDXGIDevice.
    let umd_version = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok().unwrap_or(0) as u64;

    let mut device: Option<ID3D12Device> = None;
    // SAFETY: temporary D3D12 device query for D3D12_OPTIONS22 only.
    let byte_offset_views = if unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_ok()
        && let Some(dev) = device
    {
        let mut options = [0i32; 4];
        // `D3D12_FEATURE_D3D12_OPTIONS22` = 65; `options[1]` is `CreateByteOffsetViewsSupported`.
        unsafe { dev.CheckFeatureSupport(D3D12_FEATURE(65), options.as_mut_ptr().cast(), size_of_val(&options) as u32) }
            .is_ok()
            && options[1] != 0
    } else {
        true
    };

    Some(GpuDriverProbe {
        adapter_name,
        vendor_id: desc.VendorId,
        device_id: desc.DeviceId,
        umd_version,
        byte_offset_views,
        on_wine,
    })
}

#[cfg(not(windows))]
pub fn probe_adapter_driver() -> Option<GpuDriverProbe> {
    None
}

/// Evaluates whether the probed GPU driver is outdated, missing
/// `D3D12_OPTIONS22`, or on a known crash-prone version.
pub fn evaluate_gpu_driver(probe: &GpuDriverProbe) -> Option<PreflightWarning> {
    if probe.on_wine {
        return None;
    }
    match probe.vendor_id {
        0x10DE => evaluate_nvidia_driver(probe),
        0x1002 => evaluate_amd_driver(probe),
        0x8086 if !probe.byte_offset_views => Some(PreflightWarning::new(
            PreflightCode::GpuDriverOutdated,
            PreflightSeverity::Critical,
            "Intel GPU driver lacks D3D12_OPTIONS22",
            "Update Intel Arc / Graphics driver to latest WHQL release",
        )),
        _ => None,
    }
}

fn evaluate_nvidia_driver(probe: &GpuDriverProbe) -> Option<PreflightWarning> {
    let ver = nvidia_driver_from_umd(probe.umd_version);
    if let Some(v) = ver {
        if v < NVIDIA_MIN_DRIVER_VERSION {
            return Some(PreflightWarning::new(
                PreflightCode::GpuDriverOutdated,
                PreflightSeverity::Critical,
                format!("Outdated NVIDIA driver {}.{:02} (< 570.00)", v / 100, v % 100),
                "Update to NVIDIA GeForce driver 576+ for D3D12 stability",
            ));
        }
        if (NVIDIA_CRASH_BRANCH_RANGE.0..NVIDIA_CRASH_BRANCH_RANGE.1).contains(&v) {
            return Some(PreflightWarning::new(
                PreflightCode::GpuDriverOutdated,
                PreflightSeverity::Critical,
                format!("Crash-prone NVIDIA driver {}.{:02} (572.xx)", v / 100, v % 100),
                "Update NVIDIA driver off 572.xx (576+ recommended)",
            ));
        }
    }
    if !probe.byte_offset_views {
        return Some(PreflightWarning::new(
            PreflightCode::GpuDriverOutdated,
            PreflightSeverity::Critical,
            "NVIDIA driver lacks D3D12_OPTIONS22 support",
            "Update GeForce driver + keep D3D12\\D3D12Core.dll intact",
        ));
    }
    None
}

fn evaluate_amd_driver(probe: &GpuDriverProbe) -> Option<PreflightWarning> {
    let umd = probe.umd_version;
    let ver_str = if umd != 0 {
        format_umd_version(umd)
    } else {
        "unknown".to_owned()
    };
    if umd == AMD_CRASH_UMD_VERSION {
        return Some(PreflightWarning::new(
            PreflightCode::GpuDriverOutdated,
            PreflightSeverity::Critical,
            format!("Crash-prone AMD driver ({ver_str})"),
            "Update AMD Adrenalin driver to fix 0x887A0006 GPU hangs",
        ));
    }
    let generation = crate::amdgen::generation(probe.device_id);
    if crate::amdgen::driver_too_old(generation, probe.byte_offset_views) {
        return Some(PreflightWarning::new(
            PreflightCode::GpuDriverOutdated,
            PreflightSeverity::Critical,
            format!("AMD driver {ver_str} lacks D3D12_OPTIONS22"),
            "Update AMD Adrenalin past 26.3.1 for byte-offset views",
        ));
    }
    let major = (umd >> 48) as u32;
    if umd != 0 && major < 31 {
        return Some(PreflightWarning::new(
            PreflightCode::GpuDriverOutdated,
            PreflightSeverity::Critical,
            format!("Outdated AMD driver ({ver_str})"),
            "Update AMD Adrenalin driver to a current WDDM 3.2 build",
        ));
    }
    None
}

// --- Translucent Vice-Violet Preflight Banner Painter ---

const MAX_DISPLAYED_WARNINGS: usize = 5;

/// Paints the faint, non-intrusive top-right preflight warning banner.
pub(super) fn paint_preflight(
    warnings: &[PreflightWarning],
    out_w: u32,
    out_h: u32,
) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if warnings.is_empty() || out_w < 480 || out_h < 280 {
        return None;
    }
    let s = (out_h as f32 / 1080.0).clamp(0.65, 2.5);
    let chinese = mivc_core::i18n::language().starts_with("zh");

    let shown = warnings.len().min(MAX_DISPLAYED_WARNINGS);
    let hidden = warnings.len().saturating_sub(shown);

    let card_w = (388.0 * s).round().clamp(240.0, out_w as f32 - 32.0) as u32;
    let cw = card_w as f32;
    let pad_x = 14.0 * s;
    let pad_top = 10.0 * s;
    let pad_bot = 10.0 * s;
    let hdr_h = 20.0 * s;
    let rule_gap = 7.0 * s;
    let item_h = 34.0 * s;
    let item_gap = 6.0 * s;
    let more_h = if hidden > 0 { 16.0 * s } else { 0.0 };

    let total_h = (pad_top
        + hdr_h
        + rule_gap
        + (shown as f32) * item_h
        + (shown.saturating_sub(1) as f32) * item_gap
        + more_h
        + pad_bot)
        .round()
        .clamp(64.0, out_h as f32 - 32.0) as u32;
    let ch = total_h as f32;

    let mut c = Canvas::new(card_w, total_h, chinese)?;
    let radius = 8.0 * s;
    c.rounded_rect(0.0, 0.0, cw, ch, radius, palette::HUD_BG, 0.72);
    c.rounded_outline(0.5, 0.5, cw - 0.5, ch - 0.5, radius, (1.0 * s).max(1.0), palette::BORDER, 0.26);

    let px = |v: f32| (v * s).round().clamp(9.0, 40.0) as u32;
    let hdr_font = (TITLE_FACE, px(12.0), 700);
    let dismiss_font = (BODY_FACE, px(10.5), 400);
    let title_font = (BODY_FACE, px(12.0), 600);
    let hint_font = (BODY_FACE, px(10.5), 400);

    let x_left = pad_x;
    let x_right = cw - pad_x;
    let mut y = pad_top;

    // Header row: status dot + PREFLIGHT count + [F9] Dismiss
    let has_critical = warnings.iter().any(|w| w.severity == PreflightSeverity::Critical);
    let dot_rgb = if has_critical { palette::CORAL } else { palette::PEACH };
    let hdr_mid = y + hdr_h * 0.5;
    c.disc(x_left + 3.5 * s, hdr_mid, 3.2 * s, dot_rgb, 0.90);
    let hdr_text = format!("PREFLIGHT ({})", warnings.len());
    c.text(x_left + 11.0 * s, hdr_mid, &hdr_text, hdr_font, palette::TEXT_MUTED);
    let dismiss_col = canvas::mix_rgb(palette::TEXT_MUTED, palette::BG_BASE, 0.25);
    c.text_right(x_right, hdr_mid, "[F9] Dismiss", dismiss_font, dismiss_col);
    y += hdr_h;

    let rule_y = y + 2.0 * s;
    c.line((x_left, rule_y), (x_right, rule_y), (1.0 * s).max(1.0), palette::BORDER, 0.22);
    y += rule_gap;

    let bar_w = (2.5 * s).max(2.0);
    let text_x = x_left + bar_w + 8.0 * s;
    let text_room = (x_right - text_x).max(40.0);

    for (idx, w) in warnings.iter().take(shown).enumerate() {
        let accent = match w.severity {
            PreflightSeverity::Critical => palette::CORAL,
            PreflightSeverity::Warn => palette::PEACH,
        };
        c.rounded_rect(x_left, y + 3.0 * s, x_left + bar_w, y + item_h - 3.0 * s, 1.2 * s, accent, 0.85);
        let title = c.fitted(&w.title, title_font, text_room);
        let hint = c.fitted(&w.hint, hint_font, text_room);
        c.text(text_x, y + 9.0 * s, &title, title_font, palette::TEXT);
        c.text(text_x, y + 24.0 * s, &hint, hint_font, palette::TEXT_MUTED);
        y += item_h;
        if idx + 1 < shown {
            y += item_gap;
        }
    }

    if hidden > 0 {
        let more = format!("+{hidden} more — see Launcher Home or console log");
        let more = c.fitted(&more, hint_font, x_right - x_left);
        c.text(x_left, y + 10.0 * s, &more, hint_font, dismiss_col);
    }

    Some((card_w, total_h, c.finish()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(vendor_id: u32, device_id: u32, umd_version: u64, byte_offset_views: bool) -> GpuDriverProbe {
        GpuDriverProbe {
            adapter_name: "Test GPU".to_owned(),
            vendor_id,
            device_id,
            umd_version,
            byte_offset_views,
            on_wine: false,
        }
    }

    fn umd(a: u64, b: u64, c: u64, d: u64) -> u64 {
        (a << 48) | (b << 32) | (c << 16) | d
    }

    #[test]
    fn nvidia_driver_checks_version_crash_branch_and_options22() {
        // Current 576.28 with OPTIONS22 -> ok
        let ok = probe(0x10DE, 0x2206, umd(32, 0, 15, 7628), true);
        assert_eq!(evaluate_gpu_driver(&ok), None);

        // Old < 570.00 -> outdated
        let old = probe(0x10DE, 0x2206, umd(32, 0, 15, 6636), true);
        let w = evaluate_gpu_driver(&old).expect("old driver warned");
        assert_eq!(w.code, PreflightCode::GpuDriverOutdated);
        assert!(w.title.contains("566.36"), "{}", w.title);

        // Crash-prone 572.xx -> warned
        let crash = probe(0x10DE, 0x2206, umd(32, 0, 15, 7283), true);
        let w = evaluate_gpu_driver(&crash).expect("572.xx warned");
        assert!(w.title.contains("572.83"), "{}", w.title);

        // Missing D3D12_OPTIONS22 -> warned
        let no_opts = probe(0x10DE, 0x2206, umd(32, 0, 15, 7628), false);
        let w = evaluate_gpu_driver(&no_opts).expect("missing OPTIONS22 warned");
        assert!(w.title.contains("D3D12_OPTIONS22"), "{}", w.title);
    }

    #[test]
    fn amd_driver_checks_rdna34_options22_and_known_bad_umd() {
        // RX 9070 XT with Adrenalin 26.3.1 (no byte_offset_views) -> warned
        let old_9070 = probe(0x1002, 0x7550, umd(32, 0, 23033, 1002), false);
        let w = evaluate_gpu_driver(&old_9070).expect("26.3.1 warned");
        assert_eq!(w.code, PreflightCode::GpuDriverOutdated);
        assert!(w.title.contains("D3D12_OPTIONS22"), "{}", w.title);

        // RX 9070 XT with current driver (byte_offset_views = true) -> ok
        let good_9070 = probe(0x1002, 0x7550, umd(32, 0, 32029, 2010), true);
        assert_eq!(evaluate_gpu_driver(&good_9070), None);

        // RX 6700 XT (RDNA 2) without byte_offset_views -> ok (hardware/driver rule)
        let rdna2 = probe(0x1002, 0x73DF, umd(32, 0, 23033, 1002), false);
        assert_eq!(evaluate_gpu_driver(&rdna2), None);

        // Known crash-prone 32.0.21045.29003 -> warned
        let bad_umd = probe(0x1002, 0x73DF, AMD_CRASH_UMD_VERSION, true);
        let w = evaluate_gpu_driver(&bad_umd).expect("21045.29003 warned");
        assert!(w.title.contains("32.0.21045.29003"), "{}", w.title);
    }

    #[test]
    fn intel_and_wine_driver_rules_behave_cleanly() {
        let intel_no_opts = probe(0x8086, 0x56A0, umd(32, 0, 101, 6647), false);
        assert!(evaluate_gpu_driver(&intel_no_opts).is_some());

        let intel_ok = probe(0x8086, 0x56A0, umd(32, 0, 101, 6647), true);
        assert_eq!(evaluate_gpu_driver(&intel_ok), None);

        let mut wine = probe(0x10DE, 0x2206, umd(32, 0, 15, 5000), false);
        wine.on_wine = true;
        assert_eq!(evaluate_gpu_driver(&wine), None);
    }

    #[test]
    fn paint_preflight_renders_valid_rgba_surface_or_skips_tiny_outputs() {
        let items = vec![
            PreflightWarning::new(
                PreflightCode::NvidiaShaderHeapLow,
                PreflightSeverity::Warn,
                "NVIDIA shader heap is 512 MiB (< 2048 MiB)",
                "Run Admin: MiamiViceRuntime.exe nv-profile --mb 2048",
            ),
            PreflightWarning::new(
                PreflightCode::PageFileSmall,
                PreflightSeverity::Critical,
                "Windows page file is 4.0 GB (need >= 12 GB)",
                "Set System managed or >=16 GB page file on SSD",
            ),
        ];
        assert!(paint_preflight(&[], 1920, 1080).is_none());
        assert!(paint_preflight(&items, 320, 200).is_none());
        let (w, h, rgba) = paint_preflight(&items, 1920, 1080).expect("painted banner");
        assert!(w > 200 && h > 80);
        assert_eq!(rgba.len(), (w * h) as usize);
    }
}
