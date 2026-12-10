//! The corner performance HUD ([`super::show_in_corner_painted`]):
//! a rounded translucent MangoHud-style card in the top-left corner with
//! GPU/CPU/VRAM/RAM/FPS telemetry and a green frametime line graph.
//!
//! Cycled `Hidden -> Compact -> Detailed -> Hidden` via F3/F9 (or selectable
//! from the settings HUD tab) and initialized from `MIVC_PERF_OVERLAY`.
//! Hidden, a present reads one relaxed/acquire atomic and returns at once.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::canvas::{self, BODY_FACE, Canvas, TITLE_FACE, palette};
use crate::hostmem::{Place, Pool};

/// Corner HUD visibility and detail level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Mode {
    Hidden = 0,
    Compact = 1,
    Detailed = 2,
}

impl Mode {
    fn from_u32(v: u32) -> Self {
        match v {
            1 => Self::Compact,
            2 => Self::Detailed,
            _ => Self::Hidden,
        }
    }

    fn from_env(raw: &str) -> Self {
        let t = raw.trim().to_ascii_lowercase();
        match t.as_str() {
            "" | "0" | "off" | "false" | "hidden" => Self::Hidden,
            "2" | "detailed" | "full" => Self::Detailed,
            _ => Self::Compact,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Hidden => Self::Compact,
            Self::Compact => Self::Detailed,
            Self::Detailed => Self::Hidden,
        }
    }
}

/// Live hardware snapshot shared with the F1/F10 settings menu bottom-right card.
#[derive(Debug, Clone, Copy, Default)]
pub struct HardwareSnapshot {
    pub vram_used_mb: u64,
    pub vram_budget_mb: u64,
    pub cpu_percent: f32,
    pub gpu_percent: f32,
    pub gpu_temp_c: Option<u32>,
}

const UNREAD: u32 = u32::MAX;
static MODE: AtomicU32 = AtomicU32::new(UNREAD);
static GENERATION: AtomicU32 = AtomicU32::new(0);

/// Reads `MODE`, initializing it once from `MIVC_PERF_OVERLAY`.
pub fn mode() -> Mode {
    let m = MODE.load(Ordering::Acquire);
    if m != UNREAD {
        return Mode::from_u32(m);
    }
    let init = mivc_core::env("MIVC_PERF_OVERLAY")
        .map(|v| Mode::from_env(&v))
        .unwrap_or(Mode::Hidden);
    let _ = MODE.compare_exchange(UNREAD, init as u32, Ordering::AcqRel, Ordering::Acquire);
    Mode::from_u32(MODE.load(Ordering::Acquire))
}

pub fn is_shown() -> bool {
    mode() != Mode::Hidden
}

/// Sets the HUD mode directly (takes effect immediately).
pub fn set_mode(new_mode: Mode) {
    mode();
    let snapshot = {
        let mut held = sampler::lock();
        MODE.store(new_mode as u32, Ordering::Release);
        let _generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(s) = held.as_mut() {
            s.refreshed = None;
        }
        if new_mode == Mode::Hidden {
            super::hide_corner();
            None
        } else {
            held.as_ref().map(|s| s.build_snapshot(new_mode))
        }
    };
    if let Some(snapshot) = snapshot {
        super::show_in_corner_painted(Arc::new(move |w, h| paint_perf(&snapshot, w, h)));
    }
}

/// Cycles `Hidden -> Compact -> Detailed -> Hidden`.
pub fn toggle() {
    let current = mode();
    set_mode(current.next());
}

/// Estimated output rectangle `(x, y, w, h)` for the active corner HUD mode so
/// the settings menu avoids overlapping it even before the first HUD frame draws.
pub fn estimated_corner_rect(output_w: u32, output_h: u32) -> Option<(u32, u32, u32, u32)> {
    let m = mode();
    if m == Mode::Hidden || output_w == 0 || output_h == 0 {
        return None;
    }
    let s = hud_scale(output_h);
    let inset = ((16.0 * (output_h as f32 / 1080.0)).round().clamp(8.0, 48.0)) as u32;
    let (base_w, base_h) = match m {
        Mode::Hidden => return None,
        Mode::Compact => (296.0, 254.0),
        Mode::Detailed => (324.0, 566.0),
    };
    Some((inset, inset, (base_w * s).ceil() as u32, (base_h * s).ceil() as u32))
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent, and the megabytes of title
/// memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: f64, copied_mb: f64) {
    BUSY.store((busy_percent as f32).to_bits(), Ordering::Relaxed);
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

pub(crate) use sampler::frame;

// ------------------------------------------------------------ CPU & GPU temp telemetry

struct CpuState {
    prev: Option<[u64; 3]>,
    last_at: Option<Instant>,
    last_pct: f32,
}

static CPU_STATE: Mutex<CpuState> = Mutex::new(CpuState {
    prev: None,
    last_at: None,
    last_pct: 0.0,
});

#[inline]
fn filetime_u64(ft: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

#[inline]
fn cpu_percent_from_times(prev: [u64; 3], cur: [u64; 3]) -> f32 {
    let idle = cur[0].saturating_sub(prev[0]);
    let kernel = cur[1].saturating_sub(prev[1]);
    let user = cur[2].saturating_sub(prev[2]);
    let total = kernel.saturating_add(user);
    if total == 0 {
        return 0.0;
    }
    let busy = total.saturating_sub(idle);
    ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
}

fn sample_cpu_percent() -> f32 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    let mut st = CPU_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(last) = st.last_at
        && now.duration_since(last) < Duration::from_millis(200)
    {
        return st.last_pct;
    }
    let mut idle = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut kernel = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let mut user = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: stack-allocated out parameters matching `GetSystemTimes`.
    let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    if ok == 0 {
        return st.last_pct;
    }
    let cur = [filetime_u64(idle), filetime_u64(kernel), filetime_u64(user)];
    if let Some(prev) = st.prev {
        let pct = cpu_percent_from_times(prev, cur);
        st.last_pct = pct;
    }
    st.prev = Some(cur);
    st.last_at = Some(now);
    st.last_pct
}

struct Nvml {
    device: *mut c_void,
    get_temp: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32,
}
// SAFETY: NVML device handles are process-wide thread-safe handles.
unsafe impl Send for Nvml {}
// SAFETY: same as above.
unsafe impl Sync for Nvml {}

fn nvml() -> Option<&'static Nvml> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    static NVML: OnceLock<Option<Nvml>> = OnceLock::new();
    NVML.get_or_init(|| {
        // SAFETY: loads optional NVIDIA NVML library; missing library returns null cleanly.
        unsafe {
            let lib = LoadLibraryA(c"nvml.dll".as_ptr().cast());
            if lib.is_null() {
                return None;
            }
            let init_p = GetProcAddress(lib, c"nvmlInit_v2".as_ptr().cast())?;
            let handle_p = GetProcAddress(lib, c"nvmlDeviceGetHandleByIndex_v2".as_ptr().cast())?;
            let temp_p = GetProcAddress(lib, c"nvmlDeviceGetTemperature".as_ptr().cast())?;

            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init_p);
            let get_handle: unsafe extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(handle_p);
            let get_temp: unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32 = std::mem::transmute(temp_p);

            if init() != 0 {
                return None;
            }
            let mut device = std::ptr::null_mut();
            if get_handle(0, &mut device) != 0 || device.is_null() {
                return None;
            }
            Some(Nvml { device, get_temp })
        }
    })
    .as_ref()
}

static TEMP_CACHE: Mutex<(Option<Instant>, Option<u32>)> = Mutex::new((None, None));

fn sample_gpu_temp() -> Option<u32> {
    let nv = nvml()?;
    let mut cache = TEMP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(at) = cache.0
        && now.duration_since(at) < Duration::from_millis(240)
    {
        return cache.1;
    }
    let mut temp = 0u32;
    // SAFETY: valid device handle obtained from `nvmlDeviceGetHandleByIndex_v2`.
    let rc = unsafe { (nv.get_temp)(nv.device, 0, &mut temp) };
    let val = (rc == 0 && temp > 0 && temp < 150).then_some(temp);
    *cache = (Some(now), val);
    val
}

/// Returns current VRAM, CPU%, GPU%, and optional GPU temperature without locking GPU submission.
pub fn hardware_snapshot() -> HardwareSnapshot {
    let busy = f32::from_bits(BUSY.load(Ordering::Relaxed));
    let gpu_percent = if busy.is_nan() { 0.0 } else { busy.clamp(0.0, 100.0) };
    let cpu_percent = sample_cpu_percent();
    let gpu_temp_c = sample_gpu_temp();
    let (vram_used_mb, vram_budget_mb) = crate::host::host()
        .and_then(|h| h.video_memory_groups())
        .map_or((0, 0), |g| (g[0][1] >> 20, g[0][0] >> 20));
    HardwareSnapshot {
        vram_used_mb,
        vram_budget_mb,
        cpu_percent,
        gpu_percent,
        gpu_temp_c,
    }
}

// ------------------------------------------------------------ Snapshot & Painting

#[derive(Clone)]
struct PoolBar {
    name: String,
    bytes: u64,
    colour: [u8; 3],
}

#[derive(Clone)]
pub(super) struct PerfSnapshot {
    mode: Mode,
    fps: Option<f32>,
    shown_fps: Option<f32>,
    frame_ms: Option<f32>,
    times: Vec<f32>,
    gpu_pct: Option<f32>,
    gpu_temp_c: Option<u32>,
    cpu_pct: f32,
    vram_used_bytes: u64,
    vram_target_bytes: u64,
    vram_budget_bytes: u64,
    ram_bytes: u64,
    shared_used_bytes: u64,
    shared_budget_bytes: u64,
    fg_label: Option<String>,
    pipelines_total: u64,
    shaders_making: u64,
    shaders_waiting: u64,
    low_1pct_ms: Option<f32>,
    low_01pct_ms: Option<f32>,
    longest_ms: Option<f32>,
    pools: Vec<PoolBar>,
    unnamed_vram: u64,
    smaller_pools: u64,
}

fn hud_scale(out_h: u32) -> f32 {
    (out_h as f32 / 1080.0).clamp(0.65, 2.5)
}

fn gb_f64(bytes: u64) -> f64 {
    bytes as f64 / f64::from(1u32 << 30)
}

fn format_size_short(bytes: u64) -> String {
    if bytes >= 1 << 30 {
        format!("{:.2} GB", gb_f64(bytes))
    } else {
        format!("{} MB", bytes >> 20)
    }
}

fn format_rate_and_ms(ms: f32) -> String {
    let fps = 1000.0 / ms.max(0.001);
    let t = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
    format!("{fps:.0} FPS  {t} ms")
}

/// Draws a bold tabular number followed immediately by a smaller raised unit suffix.
fn draw_value_with_unit(
    c: &mut Canvas,
    right_x: f32,
    mid_y: f32,
    value: &str,
    unit: &str,
    val_font: canvas::Font,
    unit_font: canvas::Font,
    rgb: canvas::Rgb,
    s: f32,
) {
    let uw = c.width(unit, unit_font);
    let vw = c.width(value, val_font);
    let gap = 2.0 * s;
    let total = vw + if unit.is_empty() { 0.0 } else { gap + uw };
    let vx = right_x - total;
    c.text(vx, mid_y, value, val_font, rgb);
    if !unit.is_empty() {
        c.text(vx + vw + gap, mid_y - 4.5 * s, unit, unit_font, rgb);
    }
}

/// Paints the MangoHud-style performance HUD into a straight-alpha RGBA image.
pub(super) fn paint_perf(snap: &PerfSnapshot, out_w: u32, out_h: u32) -> Option<(u32, u32, Vec<[u8; 4]>)> {
    if out_w < 320 || out_h < 200 || snap.mode == Mode::Hidden {
        return None;
    }
    let s = hud_scale(out_h);
    let detailed = snap.mode == Mode::Detailed;
    let chinese = mivc_core::i18n::language().starts_with("zh");

    let base_w: f32 = if detailed { 324.0 } else { 296.0 };
    let pad_x = 15.0 * s;
    let pad_top = 12.0 * s;
    let pad_bot = 12.0 * s;
    let row_h = 24.0 * s;
    let shaders_extra = if snap.shaders_waiting > 0 { 22.0 * s } else { 0.0 };
    let graph_hdr_h = 18.0 * s;
    let graph_h = 38.0 * s;

    let mut detail_h = 0.0;
    if detailed {
        detail_h += 14.0 * s; // divider
        detail_h += 3.0 * (20.0 * s); // 1% low, 0.1% low, longest
        detail_h += 24.0 * s; // VRAM pool bar + header
        detail_h += snap.pools.len() as f32 * (23.0 * s);
        if snap.smaller_pools > 0 {
            detail_h += 20.0 * s;
        }
        if snap.shared_used_bytes >= (1 << 29) {
            detail_h += 20.0 * s;
        }
        if snap.fg_label.is_some() {
            detail_h += 20.0 * s;
        }
        detail_h += 20.0 * s; // pipelines
    }

    // 5 primary rows (GPU, CPU, VRAM, RAM, MIVC + subtitle)
    let compact_rows_h = 5.0 * row_h + 15.0 * s;
    let card_w = (base_w * s).round().clamp(180.0, out_w as f32 - 32.0) as u32;
    let total_h = (pad_top + compact_rows_h + shaders_extra + graph_hdr_h + graph_h + detail_h + pad_bot)
        .round()
        .clamp(120.0, out_h as f32 - 32.0) as u32;
    let cw = card_w as f32;
    let ch = total_h as f32;

    let mut c = Canvas::new(card_w, total_h, chinese)?;
    let radius = 8.0 * s;
    c.rounded_rect(0.0, 0.0, cw, ch, radius, palette::HUD_BG, 0.82);
    c.rounded_outline(0.5, 0.5, cw - 0.5, ch - 0.5, radius, (1.0 * s).max(1.0), palette::BORDER, 0.35);

    let px = |v: f32| (v * s).round().clamp(9.0, 48.0) as u32;
    let metric_font = (TITLE_FACE, px(21.0), 700);
    let unit_font = (TITLE_FACE, px(11.0), 700);
    let sub_font = (BODY_FACE, px(11.0), 400);
    let small_font = (BODY_FACE, px(13.0), 600);
    let detail_label = (BODY_FACE, px(13.0), 400);
    let detail_val = (TITLE_FACE, px(13.5), 600);

    let x_left = pad_x;
    let col1_right = cw * 0.62;
    let col2_right = cw - pad_x;

    let mut y = pad_top;

    // 1. GPU
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "GPU", metric_font, palette::MANGO_GREEN);
        let pct = snap.gpu_pct.map_or_else(|| "--%".to_owned(), |v| format!("{v:.0}%"));
        c.text_right(col1_right, mid, &pct, metric_font, palette::TEXT);
        if let Some(temp) = snap.gpu_temp_c {
            draw_value_with_unit(&mut c, col2_right, mid, &temp.to_string(), "°C", metric_font, unit_font, palette::TEXT, s);
        }
        y += row_h;
    }

    // 2. CPU
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "CPU", metric_font, palette::MANGO_BLUE);
        let pct = format!("{:.0}%", snap.cpu_pct);
        c.text_right(col1_right, mid, &pct, metric_font, palette::TEXT);
        y += row_h;
    }

    // 3. VRAM
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "VRAM", metric_font, palette::PURPLE);
        let vram_str = format!("{:.2}", gb_f64(snap.vram_used_bytes));
        draw_value_with_unit(&mut c, col1_right + 18.0 * s, mid, &vram_str, "GB", metric_font, unit_font, palette::TEXT, s);
        y += row_h;
    }

    // 4. RAM
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "RAM", metric_font, palette::PINK);
        let ram_str = format!("{:.2}", gb_f64(snap.ram_bytes));
        draw_value_with_unit(&mut c, col1_right + 18.0 * s, mid, &ram_str, "GB", metric_font, unit_font, palette::TEXT, s);
        y += row_h;
    }

    // 5. MIVC (API/Engine row + FPS + ms)
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "MIVC", metric_font, palette::CORAL);
        c.text(x_left, mid + 17.5 * s, "1.1.1", sub_font, palette::TEXT_MUTED);
        let fps_str = match (snap.fps, snap.shown_fps) {
            (Some(fps), Some(shown)) => format!("{fps:.0} ({shown:.0})"),
            (Some(fps), None) => format!("{fps:.0}"),
            _ => "--".to_owned(),
        };
        draw_value_with_unit(&mut c, col1_right + 18.0 * s, mid, &fps_str, "FPS", metric_font, unit_font, palette::TEXT, s);
        let ms_str = snap.frame_ms.map_or_else(|| "--".to_owned(), |ms| format!("{ms:.1}"));
        draw_value_with_unit(&mut c, col2_right, mid, &ms_str, "ms", metric_font, unit_font, palette::TEXT, s);
        y += row_h + 15.0 * s;
    }

    // Optional live shader compiling indicator (hidden at 0).
    if snap.shaders_waiting > 0 {
        let mid = y + 9.0 * s;
        let msg = if snap.shaders_making > 0 {
            format!("Shaders: {} compiling ({} queued)", snap.shaders_making, snap.shaders_waiting.saturating_sub(snap.shaders_making))
        } else {
            format!("Shaders: {} queued", snap.shaders_waiting)
        };
        c.text(x_left, mid, &msg, sub_font, palette::PEACH);
        y += 22.0 * s;
    }

    // 6. Frametime header + green line graph
    {
        let mid = y + graph_hdr_h * 0.5;
        c.text(x_left, mid, "Frametime", small_font, palette::CORAL);
        let right_ms = snap.frame_ms.map_or_else(|| "-- ms".to_owned(), |ms| format!("{ms:.1} ms"));
        c.text_right(col2_right, mid, &right_ms, (TITLE_FACE, px(13.5), 700), palette::TEXT);
        y += graph_hdr_h;

        let gx0 = x_left;
        let gx1 = col2_right;
        let gy0 = y + 3.0 * s;
        let gy1 = y + graph_h - 3.0 * s;
        let g_mid = (gy0 + gy1) * 0.5;
        let grid_t = (1.0 * s).max(1.0);
        c.line((gx0, g_mid), (gx1, g_mid), grid_t, palette::BORDER, 0.22);
        c.line((gx0, gy1), (gx1, gy1), grid_t, palette::BORDER, 0.35);

        if snap.times.len() >= 2 {
            let max_sample = snap.times.iter().copied().fold(0.0f32, f32::max);
            let scale_max = (max_sample * 1.15).max(33.3);
            let count = snap.times.len();
            let span_x = (gx1 - gx0).max(1.0);
            let step_x = span_x / (119.0f32).max((count - 1) as f32);
            let start_x = gx1 - step_x * (count - 1) as f32;
            let pts: Vec<(f32, f32)> = snap
                .times
                .iter()
                .enumerate()
                .map(|(i, &ms)| {
                    let px_x = start_x + i as f32 * step_x;
                    let norm = (ms / scale_max).clamp(0.0, 1.0);
                    let px_y = gy1 - norm * (gy1 - gy0);
                    (px_x, px_y)
                })
                .collect();
            c.polyline(&pts, (1.6 * s).max(1.2), palette::MANGO_GREEN, 0.96);
        } else {
            c.line((gx0, gy1 - (gy1 - gy0) * 0.25), (gx1, gy1 - (gy1 - gy0) * 0.25), (1.4 * s).max(1.0), palette::MANGO_GREEN, 0.6);
        }
        y += graph_h;
    }

    // 7. Detailed breakdown section
    if detailed {
        y += 6.0 * s;
        c.line((x_left, y), (col2_right, y), (1.0 * s).max(1.0), palette::BORDER, 0.45);
        y += 8.0 * s;

        let detail_rows = [
            (mivc_core::i18n::text("perf.1pct_low"), snap.low_1pct_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::CYAN),
            (mivc_core::i18n::text("perf.01pct_low"), snap.low_01pct_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::CYAN),
            (mivc_core::i18n::text("perf.longest"), snap.longest_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::TEXT_MUTED),
        ];
        for (lbl, val, tone) in detail_rows {
            let mid = y + 10.0 * s;
            c.text(x_left, mid, lbl, detail_label, palette::TEXT_MUTED);
            c.text_right(col2_right, mid, &val, detail_val, tone);
            y += 20.0 * s;
        }

        // Stacked VRAM budget bar
        let vram_scale = snap.vram_budget_bytes.max(snap.vram_used_bytes).max(1);
        let mid = y + 9.0 * s;
        let vram_hdr = format!(
            "{:.1} / {:.1} / {:.1} GB",
            gb_f64(snap.vram_used_bytes),
            gb_f64(snap.vram_target_bytes),
            gb_f64(snap.vram_budget_bytes)
        );
        c.text(x_left, mid, "VRAM Budget", detail_label, palette::PURPLE);
        c.text_right(
            col2_right,
            mid,
            &vram_hdr,
            detail_val,
            if snap.vram_used_bytes > snap.vram_budget_bytes { palette::PEACH } else { palette::TEXT },
        );
        y += 18.0 * s;

        let bar_w = (col2_right - x_left).max(20.0);
        let bar_h = 4.0 * s;
        c.rounded_rect(x_left, y, col2_right, y + bar_h, bar_h * 0.5, palette::BG_SIDEBAR, 0.9);
        let mut cursor_x = x_left;
        for pool in &snap.pools {
            let w_part = ((pool.bytes as f64 / vram_scale as f64) as f32 * bar_w).min(col2_right - cursor_x);
            if w_part >= 1.0 {
                c.rect(cursor_x, y, cursor_x + w_part, y + bar_h, (pool.colour[0], pool.colour[1], pool.colour[2]), 0.95);
                cursor_x += w_part;
            }
        }
        if snap.unnamed_vram > 0 {
            let w_part = ((snap.unnamed_vram as f64 / vram_scale as f64) as f32 * bar_w).min(col2_right - cursor_x);
            if w_part >= 1.0 {
                c.rect(cursor_x, y, cursor_x + w_part, y + bar_h, (94, 98, 120), 0.9);
            }
        }
        y += 8.0 * s;

        for pool in &snap.pools {
            let mid = y + 9.0 * s;
            let rgb = (pool.colour[0], pool.colour[1], pool.colour[2]);
            let name = c.fitted(&pool.name, detail_label, bar_w * 0.62);
            c.text(x_left, mid, &name, detail_label, rgb);
            c.text_right(col2_right, mid, &format_size_short(pool.bytes), detail_val, palette::TEXT);
            let pw = ((pool.bytes as f64 / vram_scale as f64) as f32 * bar_w).clamp(2.0, bar_w);
            c.rect(x_left, y + 18.0 * s, x_left + pw, y + 20.0 * s, rgb, 0.85);
            y += 23.0 * s;
        }
        if snap.smaller_pools > 0 {
            let mid = y + 9.0 * s;
            c.text(x_left, mid, mivc_core::i18n::text("perf.smaller_pools"), detail_label, palette::TEXT_MUTED);
            c.text_right(col2_right, mid, &format_size_short(snap.smaller_pools), detail_val, palette::TEXT_MUTED);
            y += 20.0 * s;
        }
        if snap.shared_used_bytes >= (1 << 29) {
            let mid = y + 9.0 * s;
            c.text(x_left, mid, mivc_core::i18n::text("perf.shared"), detail_label, palette::TEXT_MUTED);
            c.text_right(
                col2_right,
                mid,
                &format!("{:.1} / {:.1} GB", gb_f64(snap.shared_used_bytes), gb_f64(snap.shared_budget_bytes)),
                detail_val,
                palette::TEXT,
            );
            y += 20.0 * s;
        }
        if let Some(fg) = &snap.fg_label {
            let mid = y + 9.0 * s;
            c.text(x_left, mid, "FG", detail_label, palette::MANGO_GREEN);
            c.text_right(col2_right, mid, fg, detail_val, palette::MANGO_GREEN);
            y += 20.0 * s;
        }
        let mid = y + 9.0 * s;
        c.text(x_left, mid, mivc_core::i18n::text("perf.pipelines"), detail_label, palette::TEXT_MUTED);
        c.text_right(col2_right, mid, &snap.pipelines_total.to_string(), detail_val, palette::CYAN);
    }

    Some((card_w, total_h, c.finish()))
}

mod sampler {
    use super::*;

    const GRAPH_FRAMES: usize = 120;
    const REFRESH: Duration = Duration::from_millis(250);
    const RATE_OVER_MS: f32 = 1000.0;
    const LOWS_OVER_MS: f32 = 60_000.0;
    const LOWS_LEAST: usize = 100;
    const PRESENT_SAMPLES: usize = 5;
    const ROW_LEAST: u64 = 64 << 20;
    const FREE: [u8; 3] = [112, 132, 162];

    pub(super) struct Sampler {
        generation: u32,
        last: Instant,
        times: VecDeque<f32>,
        minute: VecDeque<f32>,
        minute_ms: f32,
        pub(super) refreshed: Option<Instant>,
        presents: VecDeque<(Instant, u64)>,
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One of the title's frames reached the host's present (on either path).
    pub(crate) fn frame() {
        let m = mode();
        if m == Mode::Hidden {
            return;
        }
        let mut held = lock();
        let m = mode();
        if m == Mode::Hidden {
            return;
        }
        let generation = GENERATION.load(Ordering::Acquire);
        let now = Instant::now();
        if held.as_ref().is_none_or(|s| s.generation != generation) {
            *held = Some(Sampler {
                generation,
                last: now,
                times: VecDeque::with_capacity(GRAPH_FRAMES + 1),
                minute: VecDeque::new(),
                minute_ms: 0.0,
                refreshed: None,
                presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
            });
        }
        let s = held.as_mut().expect("made above");
        if s.refreshed.is_some() {
            let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
            s.times.push_back(ms);
            while s.times.len() > GRAPH_FRAMES {
                s.times.pop_front();
            }
            s.minute.push_back(ms);
            s.minute_ms += ms;
            while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
            }
        }
        s.last = now;
        if s.refreshed.is_some_and(|at| now.duration_since(at) < REFRESH) {
            return;
        }
        s.refreshed = Some(now);
        s.presents.push_back((now, PRESENTS.load(Ordering::Relaxed)));
        if s.presents.len() > PRESENT_SAMPLES {
            s.presents.pop_front();
        }
        let snapshot = s.build_snapshot(m);
        drop(held);
        super::super::show_in_corner_painted(Arc::new(move |w, h| paint_perf(&snapshot, w, h)));
    }

    fn pool_colour(pool: Pool) -> [u8; 3] {
        match pool {
            Pool::Streamed => [86, 156, 255],
            Pool::Textures => [255, 146, 72],
            Pool::Copies => [96, 206, 124],
            Pool::FedHeap => [236, 206, 76],
            Pool::Geometry => [189, 108, 255],
            Pool::RayTracing => [243, 90, 120],
            Pool::Bind => [0, 240, 255],
            Pool::FrameGen => [255, 92, 168],
            Pool::Sharpen => [140, 232, 176],
            Pool::Upload => [168, 196, 92],
            Pool::ReadBack => [204, 164, 126],
            Pool::Diagnostics => [164, 164, 196],
            Pool::AliasPool => [226, 232, 120],
        }
    }

    impl Sampler {
        pub(super) fn build_snapshot(&self, mode: Mode) -> PerfSnapshot {
            let each = crate::dlssfg::generated_each();
            let shown_fps = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if each > 0 && t1 > t0 => {
                    let rate = (c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64();
                    // Under AMD's swap chain only the title's own pictures
                    // are presented by the layer; the swap chain shows the
                    // generated ones besides (`crate::fsrfg::proxy`).
                    let amd = crate::fsrfg::proxy() && crate::dlssfg::running() == Some(crate::dlssfg::Generator::Fsr);
                    Some((if amd { rate * f64::from(each + 1) } else { rate }) as f32)
                }
                _ => None,
            };
            let (mut n, mut sum) = (0u32, 0.0f32);
            for &ms in self.times.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let (fps, frame_ms) = if n > 0 && sum > 0.0 {
                (Some(n as f32 * 1000.0 / sum), Some(sum / n as f32))
            } else {
                (None, None)
            };

            let mut slowest: Vec<f32> = self.minute.iter().copied().collect();
            slowest.sort_by(|a, b| b.total_cmp(a));
            let low = |share: f32| {
                let k = ((slowest.len() as f32 * share).ceil() as usize).max(1);
                slowest[..k].iter().sum::<f32>() / k as f32
            };
            let (low_1pct_ms, low_01pct_ms, longest_ms) = if slowest.len() >= LOWS_LEAST {
                (Some(low(0.01)), Some(low(0.001)), Some(slowest[0]))
            } else {
                (None, None, None)
            };

            let busy = f32::from_bits(BUSY.load(Ordering::Relaxed));
            let gpu_pct = (!busy.is_nan()).then(|| busy.clamp(0.0, 100.0));
            let cpu_pct = sample_cpu_percent();
            let gpu_temp_c = sample_gpu_temp();
            let ram_bytes = crate::host::private_resident();

            let (vram_budget_bytes, vram_used_bytes, shared_budget_bytes, shared_used_bytes) =
                match crate::host::host().and_then(|h| h.video_memory_groups()) {
                    Some(g) => (g[0][0], g[0][1], g[1][0], g[1][1]),
                    None => (0, 0, 0, 0),
                };
            let vram_target_bytes = crate::cardmem::figures().map_or(vram_budget_bytes, |f| f.target());

            let (pools, unnamed_vram, smaller_pools) = if mode == Mode::Detailed {
                let a = crate::hostmem::now();
                let mut list: Vec<PoolBar> = a
                    .largest(Place::Card)
                    .into_iter()
                    .map(|(p, bytes)| PoolBar {
                        name: p.name().to_owned(),
                        bytes,
                        colour: pool_colour(p),
                    })
                    .collect();
                if a.free[Place::Card as usize] > 0 {
                    list.push(PoolBar {
                        name: mivc_core::i18n::text("perf.heaps_free").to_owned(),
                        bytes: a.free[Place::Card as usize],
                        colour: FREE,
                    });
                }
                list.sort_by_key(|p| std::cmp::Reverse(p.bytes));
                let named = a.total(Place::Card);
                let unnamed = vram_used_bytes.saturating_sub(named);
                let small: u64 = list.iter().filter(|p| p.bytes < ROW_LEAST).map(|p| p.bytes).sum();
                list.retain(|p| p.bytes >= ROW_LEAST);
                (list, unnamed, small)
            } else {
                (Vec::new(), 0, 0)
            };

            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            let fg_label = crate::dlssfg::running()
                .filter(|_| each > 0)
                .map(|fg_gen| format!("{} {}x", fg_gen.name(), each + 1));

            PerfSnapshot {
                mode,
                fps,
                shown_fps,
                frame_ms,
                times: self.times.iter().copied().collect(),
                gpu_pct,
                gpu_temp_c,
                cpu_pct,
                vram_used_bytes,
                vram_target_bytes,
                vram_budget_bytes,
                ram_bytes,
                shared_used_bytes,
                shared_budget_bytes,
                fg_label,
                pipelines_total: made + loaded,
                shaders_making: making,
                shaders_waiting: waiting,
                low_1pct_ms,
                low_01pct_ms,
                longest_ms,
                pools,
                unnamed_vram,
                smaller_pools,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_cycles_hidden_compact_detailed_hidden() {
        assert_eq!(Mode::Hidden.next(), Mode::Compact);
        assert_eq!(Mode::Compact.next(), Mode::Detailed);
        assert_eq!(Mode::Detailed.next(), Mode::Hidden);
        assert_eq!(Mode::from_env("0"), Mode::Hidden);
        assert_eq!(Mode::from_env("1"), Mode::Compact);
        assert_eq!(Mode::from_env("detailed"), Mode::Detailed);
    }

    #[test]
    fn cpu_percent_delta_handles_normal_and_zero_elapsed() {
        assert_eq!(cpu_percent_from_times([100, 200, 300], [100, 200, 300]), 0.0);
        // kernel delta = 100 (includes idle = 50), user delta = 100 -> total = 200, busy = 150 -> 75%
        let pct = cpu_percent_from_times([0, 0, 0], [50, 100, 100]);
        assert!((pct - 75.0).abs() < 0.01, "pct={pct}");
    }

    #[test]
    fn paint_compact_and_detailed_produce_translucent_rounded_card_with_green_graph() {
        let mut snap = PerfSnapshot {
            mode: Mode::Compact,
            fps: Some(56.0),
            shown_fps: None,
            frame_ms: Some(17.8),
            times: (0..120).map(|i| if i % 25 == 0 { 32.0 } else { 17.8 }).collect(),
            gpu_pct: Some(54.0),
            gpu_temp_c: Some(60),
            cpu_pct: 34.0,
            vram_used_bytes: 4_800_000_000,
            vram_target_bytes: 8_500_000_000,
            vram_budget_bytes: 9_100_000_000,
            ram_bytes: 7_730_000_000,
            shared_used_bytes: 900_000_000,
            shared_budget_bytes: 7_300_000_000,
            fg_label: None,
            pipelines_total: 3267,
            shaders_making: 0,
            shaders_waiting: 0,
            low_1pct_ms: Some(25.0),
            low_01pct_ms: Some(33.0),
            longest_ms: Some(41.0),
            pools: vec![PoolBar {
                name: "streamed textures".into(),
                bytes: 1_300_000_000,
                colour: [86, 156, 255],
            }],
            unnamed_vram: 400_000_000,
            smaller_pools: 50_000_000,
        };
        let (cw, ch, cpx) = paint_perf(&snap, 1920, 1080).expect("compact painted");
        assert_eq!(cpx.len(), (cw * ch) as usize);
        assert_eq!(cpx[0][3], 0, "rounded corner must be transparent");
        assert!(cpx.iter().any(|p| p[1] > 170 && p[0] < 90 && p[2] < 130), "green GPU/graph pixels expected");

        snap.mode = Mode::Detailed;
        let (dw, dh, dpx) = paint_perf(&snap, 1920, 1080).expect("detailed painted");
        assert_eq!(dpx.len(), (dw * dh) as usize);
        assert!(dw >= cw && dh > ch, "detailed card ({dw}x{dh}) should exceed compact ({cw}x{ch})");
    }

    #[test]
    fn set_mode_and_toggle_do_not_deadlock() {
        set_mode(Mode::Hidden);
        assert_eq!(mode(), Mode::Hidden);
        toggle();
        assert_eq!(mode(), Mode::Compact);
        toggle();
        assert_eq!(mode(), Mode::Detailed);
        toggle();
        assert_eq!(mode(), Mode::Hidden);
        set_mode(Mode::Compact);
        assert_eq!(mode(), Mode::Compact);
        set_mode(Mode::Hidden);
        assert_eq!(mode(), Mode::Hidden);
    }
}
