//! The corner performance HUD ([`super::show_in_corner_painted`]):
//! a rounded translucent MangoHud-style card in the top-left corner with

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
    pub ram_used_mb: u64,
    pub cpu_percent: f32,
    pub gpu_percent: f32,
    pub gpu_temp_c: Option<u32>,
    pub cpu_temp_c: Option<u32>,
    pub fps: Option<f32>,
    pub shown_fps: Option<f32>,
}

/// Active upscaler, DLSS FX (RR/NR), FG, and Reflex/FW summary for the F1/F10 menu and HUD.
#[derive(Debug, Clone, Default)]
pub struct PipelineSummary {
    pub upscaler: String,
    pub dlss_fx: String,
    pub fg: String,
    pub reflex_fw: String,
}

fn streamline_fg_tag(sm86: bool, ext: bool) -> &'static str {
    if sm86 {
        "SL·sm86"
    } else if ext {
        "SL·ext"
    } else {
        "SL"
    }
}

fn active_fg_info(
    xefg_status: Option<(String, u32)>,
    xefg_presents: bool,
    slfg_live: bool,
    slfg_shown: u32,
    slfg_tag: &str,
    dlssfg_running: Option<crate::dlssfg::Generator>,
    dlssfg_each: u32,
    dlssfg_tag: &str,
) -> (u32, Option<String>) {
    if let Some((version, shown)) = xefg_status {
        return (shown.saturating_sub(1), Some(format!("XeSS {version} {shown}x")));
    }
    if xefg_presents {
        return (0, Some("XeSS (waiting)".to_owned()));
    }
    if slfg_live && slfg_shown > 1 {
        let lbl = if slfg_tag.is_empty() {
            format!("DLSS {slfg_shown}x")
        } else {
            format!("DLSS {slfg_shown}x {slfg_tag}")
        };
        return (slfg_shown - 1, Some(lbl));
    }
    if let Some(fg_gen) = dlssfg_running
        && dlssfg_each > 0
    {
        let lbl = if dlssfg_tag.is_empty() {
            format!("{} {}x", fg_gen.name(), dlssfg_each + 1)
        } else {
            format!("{} {}x {dlssfg_tag}", fg_gen.name(), dlssfg_each + 1)
        };
        return (dlssfg_each, Some(lbl));
    }
    (0, None)
}

fn current_active_fg() -> (u32, Option<String>, bool, bool) {
    let slfg_live = crate::slfg::live();
    let slfg_shown = crate::slfg::shown_per_frame();
    let slfg_tag = streamline_fg_tag(crate::mfg::sm86_loaded(), crate::mfg::external_loaded());
    let dlssfg_running = crate::dlssfg::running();
    let dlssfg_each = crate::dlssfg::generated_each();
    let dlssfg_tag = crate::dlssfg::backend_tag();
    let (each, label) = active_fg_info(
        crate::xefg::status(),
        crate::xefg::presents(),
        slfg_live,
        slfg_shown,
        slfg_tag,
        dlssfg_running,
        dlssfg_each,
        dlssfg_tag,
    );
    let amd = crate::fsrfg::proxy() && dlssfg_running == Some(crate::dlssfg::Generator::Fsr);
    (each, label, slfg_live, amd)
}

pub fn pipeline_summary() -> PipelineSummary {
    let upscaler = crate::dlss::hud_line();
    let rr_on = crate::rr::is_active();
    let rr_asked = crate::rr::asked();
    let nr_on = crate::dlss::nr::is_active();
    let nr_asked = crate::dlss::nr::asked();
    let rr_part = if rr_on {
        "RR On"
    } else if rr_asked {
        "RR Wait"
    } else {
        "RR Off"
    };
    let nr_part = if nr_on || nr_asked {
        let s_pct = (crate::dlss::nr::scale() * 100.0).round() as u32;
        let i_pct = (crate::dlss::nr::intensity() * 100.0).round() as u32;
        let st = if nr_on { "NR" } else { "NR Wait" };
        format!("{st} {s_pct}%/{i_pct}%")
    } else {
        "NR Off".to_owned()
    };
    let dlss_fx = format!("{rr_part} · {nr_part}");

    let (_, fg_opt, _, _) = current_active_fg();
    let fg = fg_opt.unwrap_or_else(|| "Off".to_owned());

    let rfx = crate::reflex::hud_label();
    let fw_part = crate::framewarp::overlay_stats().map(|fw| {
        use crate::framewarp::WarpState;
        match fw.state {
            WarpState::Active => format!("FW {:.1}ms {:.1}°", fw.age_ms, fw.warp_deg),
            WarpState::Ready => "FW Ready".into(),
            WarpState::MissingDll => "FW no DLL".into(),
            WarpState::NgxFailed => "FW err".into(),
            WarpState::BlockedByFg => "FW off (FG)".into(),
            WarpState::FieldRefused => "FW refused".into(),
            WarpState::Stretched => "FW stretched".into(),
            WarpState::CalibratingMouse => "FW calib".into(),
        }
    });
    let reflex_fw = match fw_part {
        Some(fw) => format!("{rfx} · {fw}"),
        None => rfx,
    };
    PipelineSummary { upscaler, dlss_fx, fg, reflex_fw }
}

fn shown_output_fps(
    raw_fps: Option<f32>,
    present_rate: Option<f64>,
    each: u32,
    slfg_live: bool,
    fsr_proxy: bool,
    xefg_mult: Option<u32>,
) -> Option<f32> {
    if let Some(mult) = xefg_mult.filter(|&m| m > 1) {
        return raw_fps.map(|f| f * mult as f32);
    }
    if each == 0 {
        return None;
    }
    let mult = f64::from(each + 1);
    if slfg_live || fsr_proxy {
        if let Some(f) = raw_fps {
            return Some((f64::from(f) * mult) as f32);
        }
        return present_rate.map(|r| (r * mult) as f32);
    }
    match (present_rate, raw_fps) {
        (Some(rate), Some(raw)) if rate > f64::from(raw) * 1.15 => Some(rate as f32),
        (Some(rate), None) => Some(rate as f32),
        (_, Some(raw)) => Some((f64::from(raw) * mult) as f32),
        _ => None,
    }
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
/// When the client-preflight banner is visible and `F9` triggered this toggle,
/// it dismisses the banner cleanly instead of opening the performance HUD.
pub fn toggle() {
    if super::preflight::handle_perf_toggle_if_f9() {
        return;
    }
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
        Mode::Compact => (248.0, 266.0),
        Mode::Detailed => (272.0, 510.0),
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
static LAST_FPS: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST_SHOWN_FPS: AtomicU32 = AtomicU32::new(u32::MAX);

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

// ------------------------------------------------------------ CPU temperature, GPU/CPU names

/// One reading of HWiNFO's shared memory.
#[derive(Debug, Clone, PartialEq)]
struct Reading {
    kind: u32,
    label: String,
    unit: String,
    value: f64,
}

/// `HWiS`: HWiNFO's shared memory is live (`DEAD` once it stops).
const HWINFO_SIGNATURE: u32 = 0x5369_5748;
/// HWiNFO's reading type for a temperature.
const READING_TEMP: u32 = 1;
/// Bytes of a reading up to and including its value.
const READING_LEAST: usize = 292;

/// The readings in a copy of HWiNFO's shared memory (`HWiNFO_SENS_SM2`,
/// its public layout: a packed header, then the reading elements).
fn parse_hwinfo(b: &[u8]) -> Option<Vec<Reading>> {
    let u32_at = |at: usize| b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_le_bytes);
    if u32_at(0)? != HWINFO_SIGNATURE {
        return None;
    }
    let (off, size, num) = (u32_at(32)? as usize, u32_at(36)? as usize, u32_at(40)? as usize);
    if size < READING_LEAST || num > 100_000 {
        return None;
    }
    let text = |s: &[u8]| {
        let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
        String::from_utf8_lossy(&s[..end]).trim().to_owned()
    };
    let mut out = Vec::with_capacity(num.min(4096));
    for i in 0..num {
        let at = off.checked_add(i.checked_mul(size)?)?;
        let Some(e) = b.get(at..at + READING_LEAST) else { break };
        out.push(Reading {
            kind: u32::from_le_bytes(e[0..4].try_into().ok()?),
            label: text(&e[12..140]),
            unit: text(&e[268..284]),
            value: f64::from_le_bytes(e[284..292].try_into().ok()?),
        });
    }
    Some(out)
}

/// The CPU's temperature among HWiNFO's readings, in °C.
fn pick_cpu_temp(readings: &[Reading]) -> Option<u32> {
    const PREFERRED: [&str; 6] =
        ["CPU Package", "CPU (Tctl/Tdie)", "CPU (Tdie)", "CPU Die (average)", "CPU (Tctl)", "Core Max"];
    let temps = || readings.iter().filter(|r| r.kind == READING_TEMP);
    let found = PREFERRED
        .iter()
        .find_map(|p| temps().find(|r| r.label.eq_ignore_ascii_case(p)))
        .or_else(|| temps().find(|r| r.label.to_ascii_uppercase().starts_with("CPU")))?;
    let c = if found.unit.ends_with('F') { (found.value - 32.0) * 5.0 / 9.0 } else { found.value };
    (c > 0.0 && c < 150.0).then(|| c.round() as u32)
}

/// HWiNFO's readings, while it runs with Shared Memory Support on.
fn read_hwinfo() -> Option<Vec<Reading>> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        FILE_MAP_READ, MEMORY_BASIC_INFORMATION, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery,
    };

    let name: Vec<u16> = "Global\\HWiNFO_SENS_SM2\0".encode_utf16().collect();
    // SAFETY: NUL-terminated name; a missing mapping returns null.
    let map = unsafe { OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr()) };
    if map.is_null() {
        return None;
    }
    // SAFETY: a read-only view of the whole mapping just opened.
    let view = unsafe { MapViewOfFile(map, FILE_MAP_READ, 0, 0, 0) };
    let out = if view.Value.is_null() {
        None
    } else {
        // SAFETY: zeroed plain struct filled by VirtualQuery.
        let mut info: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: queries the view's own region.
        let got = unsafe { VirtualQuery(view.Value, &mut info, size_of::<MEMORY_BASIC_INFORMATION>()) };
        let len = if got == 0 { 0 } else { info.RegionSize };
        // SAFETY: the view's committed region, `len` bytes from its start.
        let bytes = unsafe { std::slice::from_raw_parts(view.Value as *const u8, len) };
        let r = parse_hwinfo(bytes);
        // SAFETY: the view mapped above.
        unsafe { UnmapViewOfFile(view) };
        r
    };
    // SAFETY: the handle opened above.
    unsafe { CloseHandle(map) };
    out
}

static CPU_TEMP_CACHE: Mutex<(Option<Instant>, Option<u32>)> = Mutex::new((None, None));

/// A thermal zone reading (`High Precision Temperature`, tenths of a kelvin) in °C, if plausible.
fn zone_celsius(tenths_kelvin: f64) -> Option<u32> {
    let c = tenths_kelvin / 10.0 - 273.15;
    (1.0..=125.0).contains(&c).then(|| c.round() as u32)
}

/// The warmest ACPI thermal zone from Windows' performance counters, used
/// when HWiNFO is not running. Many desktop boards have none; the first
/// failure turns this off for the run.
fn thermal_zone_temp() -> Option<u32> {
    use std::sync::atomic::AtomicBool;
    use windows_sys::Win32::System::Performance::{
        PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery,
        PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    };

    static OFF: AtomicBool = AtomicBool::new(false);
    if OFF.load(Ordering::Relaxed) {
        return None;
    }
    let path: Vec<u16> = "\\Thermal Zone Information(*)\\High Precision Temperature\0".encode_utf16().collect();
    let mut query = std::ptr::null_mut();
    // SAFETY: an out pointer for the query handle; closed below.
    if unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut query) } != 0 {
        OFF.store(true, Ordering::Relaxed);
        return None;
    }
    let read = || -> Option<u32> {
        let mut counter = std::ptr::null_mut();
        // SAFETY: the open query, a NUL-terminated path and an out pointer.
        if unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) } != 0 {
            return None;
        }
        // SAFETY: the open query.
        if unsafe { PdhCollectQueryData(query) } != 0 {
            return None;
        }
        let (mut size, mut count) = (0u32, 0u32);
        // SAFETY: a size query with no buffer.
        let rc = unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut()) };
        if rc != PDH_MORE_DATA || size == 0 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8)];
        let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        // SAFETY: a buffer of `size` bytes, 8-byte aligned.
        if unsafe { PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, items) } != 0 {
            return None;
        }
        (0..count as usize)
            .filter_map(|i| {
                // SAFETY: `count` items were written at the start of the buffer.
                let item = unsafe { &*items.add(i) };
                // SAFETY: PDH_FMT_DOUBLE fills the double.
                (item.FmtValue.CStatus == 0).then(|| unsafe { item.FmtValue.Anonymous.doubleValue })
            })
            .filter_map(zone_celsius)
            .max()
    };
    let val = read();
    // SAFETY: the query opened above.
    unsafe { PdhCloseQuery(query) };
    if val.is_none() {
        OFF.store(true, Ordering::Relaxed);
        tracing::info!("mivc: no Windows thermal zone for the CPU temperature; HWiNFO gives it when running");
    }
    val
}

/// The CPU's temperature from HWiNFO, read at most once a second. Windows
/// itself gives no CPU temperature to a program without a driver.
fn sample_cpu_temp() -> Option<u32> {
    let mut cache = CPU_TEMP_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    if let Some(at) = cache.0
        && now.duration_since(at) < Duration::from_millis(1000)
    {
        return cache.1;
    }
    let val = read_hwinfo().and_then(|r| pick_cpu_temp(&r)).or_else(thermal_zone_temp);
    *cache = (Some(now), val);
    val
}

fn short_name(raw: &str, drop: impl Fn(&str) -> bool) -> String {
    let cleaned = raw.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let cleaned = cleaned.split(" @ ").next().unwrap_or(&cleaned).to_owned();
    cleaned.split_whitespace().filter(|w| !drop(w)).collect::<Vec<_>>().join(" ")
}

/// `AMD Ryzen 5 3600X 6-Core Processor` -> `Ryzen 5 3600X`,
/// `13th Gen Intel(R) Core(TM) i9-13900K` -> `Core i9-13900K`.
fn short_cpu_name(raw: &str) -> String {
    short_name(raw, |w| {
        let l = w.to_ascii_lowercase();
        matches!(l.as_str(), "amd" | "intel" | "processor" | "cpu" | "gen")
            || l.ends_with("-core")
            || (l.starts_with(|c: char| c.is_ascii_digit())
                && ["st", "nd", "rd", "th"].iter().any(|s| l.ends_with(s)))
    })
}

/// `NVIDIA GeForce RTX 4070` -> `RTX 4070`, `AMD Radeon RX 6700 XT` ->
/// `Radeon RX 6700 XT`.
fn short_gpu_name(raw: &str) -> String {
    short_name(raw, |w| matches!(w.to_ascii_lowercase().as_str(), "nvidia" | "geforce" | "amd" | "intel"))
}

/// The card's model, once the host device is made.
fn gpu_name() -> Option<String> {
    static NAME: OnceLock<String> = OnceLock::new();
    if let Some(n) = NAME.get() {
        return Some(n.clone());
    }
    let n = crate::host::host().and_then(|h| h.adapter_name()).map(|n| short_gpu_name(&n))?;
    Some(NAME.get_or_init(|| n).clone())
}

/// The CPU's model (`ProcessorNameString` of the first processor).
fn cpu_name() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    static NAME: OnceLock<Option<String>> = OnceLock::new();
    NAME.get_or_init(|| {
        let key: Vec<u16> = "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0\0".encode_utf16().collect();
        let value: Vec<u16> = "ProcessorNameString\0".encode_utf16().collect();
        let mut buf = [0u16; 256];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: NUL-terminated names, our buffer and its size in bytes.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if rc != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let name = short_cpu_name(&String::from_utf16_lossy(&buf[..end]));
        (!name.is_empty()).then_some(name)
    })
    .clone()
}

/// `text`, cut with `...` to fit in `max_w`.
fn fit(c: &mut Canvas, text: &str, font: canvas::Font, max_w: f32) -> String {
    if c.width(text, font) <= max_w {
        return text.to_owned();
    }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.pop().is_some() {
        let t = format!("{}...", chars.iter().collect::<String>().trim_end());
        if c.width(&t, font) <= max_w {
            return t;
        }
    }
    String::new()
}

/// Returns current VRAM, CPU%, GPU% and the GPU and CPU temperatures when known, without locking GPU submission.
pub fn hardware_snapshot() -> HardwareSnapshot {
    let busy = f32::from_bits(BUSY.load(Ordering::Relaxed));
    let gpu_percent = if busy.is_nan() { 0.0 } else { busy.clamp(0.0, 100.0) };
    let cpu_percent = sample_cpu_percent();
    let gpu_temp_c = sample_gpu_temp();
    let cpu_temp_c = sample_cpu_temp();
    let ram_used_mb = crate::host::private_resident() >> 20;
    let raw_f = f32::from_bits(LAST_FPS.load(Ordering::Relaxed));
    let shown_f = f32::from_bits(LAST_SHOWN_FPS.load(Ordering::Relaxed));
    let fps = (!raw_f.is_nan() && raw_f > 0.0).then_some(raw_f);
    let shown_fps = (!shown_f.is_nan() && shown_f > 0.0).then_some(shown_f);
    let (vram_used_mb, vram_budget_mb) = crate::host::host()
        .and_then(|h| h.video_memory_groups())
        .map_or((0, 0), |g| (g[0][1] >> 20, g[0][0] >> 20));
    HardwareSnapshot {
        vram_used_mb,
        vram_budget_mb,
        ram_used_mb,
        cpu_percent,
        gpu_percent,
        gpu_temp_c,
        cpu_temp_c,
        fps,
        shown_fps,
    }
}

// ------------------------------------------------------------ Pad line (F10 > Controls watch)

/// The pad and its battery for the PAD row (`mivc_hle`'s F10 > Controls watch, every few seconds): `MAX` for no pad;
/// else the percent in the low byte (255: the pad does not say), the power above it (1 battery, 2 charging,
/// 3 full, 4 wired), the kind above that (1 Xbox, 2 PlayStation, 3 other) and 1 << 16 for a level XInput guesses.
static PAD_STATE: AtomicU32 = AtomicU32::new(u32::MAX);

/// Stores the pad state the PAD row shows.
pub fn set_pad(value: u32) {
    PAD_STATE.store(value, Ordering::Relaxed);
}

/// How the PAD row is tinted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PadTone {
    Normal,
    Low,
    Powered,
}

/// The PAD row's text and tint (`XBOX 85% CHG`); `None` with no pad.
fn pad_line(v: u32) -> Option<(String, PadTone)> {
    if v == u32::MAX {
        return None;
    }
    let kind = match (v >> 12) & 0xF {
        1 => "XBOX",
        2 => "PS",
        _ => "PAD",
    };
    let percent = v & 0xFF;
    let power = (v >> 8) & 0xF;
    let mut text = kind.to_owned();
    if percent <= 100 {
        text.push_str(&format!(" {}{percent}%", if v & 1 << 16 != 0 { "~" } else { "" }));
    }
    match power {
        2 => text.push_str(" CHG"),
        3 => text.push_str(" FULL"),
        4 => text.push_str(" WIRED"),
        _ => {}
    }
    let tone = match (percent, power) {
        (0..=30, 1) => PadTone::Low,
        (_, 2..=4) => PadTone::Powered,
        _ => PadTone::Normal,
    };
    Some((text, tone))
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
    gpu_name: Option<String>,
    cpu_name: Option<String>,
    cpu_temp_c: Option<u32>,
    cpu_pct: f32,
    vram_used_bytes: u64,
    vram_target_bytes: u64,
    vram_budget_bytes: u64,
    ram_bytes: u64,
    shared_used_bytes: u64,
    shared_budget_bytes: u64,
    upscaler_line: String,
    dlss_fx_line: String,
    dlss_fx_active: bool,
    fg_label: Option<String>,
    fw_label: Option<String>,
    reflex_line: String,
    fg_gen_fps: Option<f32>,
    pipelines_total: u64,
    shaders_making: u64,
    shaders_waiting: u64,
    low_1pct_ms: Option<f32>,
    low_01pct_ms: Option<f32>,
    longest_ms: Option<f32>,
    pools: Vec<PoolBar>,
    unnamed_vram: u64,
    smaller_pools: u64,
    /// [`PAD_STATE`] when the snapshot was taken.
    pad_state: u32,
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
        c.text(vx + vw + gap, mid_y - 3.2 * s, unit, unit_font, rgb);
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

    let base_w: f32 = if detailed { 272.0 } else { 248.0 };
    let pad_x = 10.0 * s;
    let pad_top = 8.0 * s;
    let pad_bot = 8.0 * s;
    let row_h = 18.0 * s;
    let shaders_extra = if snap.shaders_waiting > 0 { 16.0 * s } else { 0.0 };
    let graph_hdr_h = 14.0 * s;
    let graph_h = 26.0 * s;

    let show_fx = detailed || snap.dlss_fx_active;
    let show_fg = detailed || snap.fg_label.is_some();
    let status_rows = 2 + usize::from(show_fx) + usize::from(show_fg);
    let status_h = 4.0 * s + status_rows as f32 * (13.5 * s) + 3.0 * s;

    let mut detail_h = 0.0;
    if detailed {
        detail_h += 10.0 * s;
        detail_h += 3.0 * (15.5 * s);
        detail_h += 23.0 * s;
        detail_h += snap.pools.len() as f32 * (17.5 * s);
        if snap.smaller_pools > 0 {
            detail_h += 15.5 * s;
        }
        if snap.shared_used_bytes >= (1 << 29) {
            detail_h += 15.5 * s;
        }
        if snap.fg_label.is_some() {
            detail_h += 15.5 * s;
        }
        if snap.fw_label.is_some() {
            detail_h += 15.5 * s;
        }
        if pad_line(snap.pad_state).is_some() {
            detail_h += 15.5 * s;
        }
        detail_h += 15.5 * s;
    }

    let names = usize::from(snap.gpu_name.is_some()) + usize::from(snap.cpu_name.is_some());
    let compact_rows_h = 5.0 * row_h + 11.5 * s + names as f32 * 11.5 * s;
    let card_w = (base_w * s).round().clamp(160.0, out_w as f32 - 24.0) as u32;
    let total_h = (pad_top + compact_rows_h + status_h + shaders_extra + graph_hdr_h + graph_h + detail_h + pad_bot)
        .round()
        .clamp(100.0, out_h as f32 - 24.0) as u32;
    let cw = card_w as f32;
    let ch = total_h as f32;

    let mut c = Canvas::new(card_w, total_h, chinese)?;
    let radius = 6.0 * s;
    c.rounded_rect(0.0, 0.0, cw, ch, radius, palette::HUD_BG, 0.78);
    c.rounded_outline(0.5, 0.5, cw - 0.5, ch - 0.5, radius, (1.0 * s).max(1.0), palette::BORDER, 0.35);

    let px = |v: f32| (v * s).round().clamp(8.0, 40.0) as u32;
    let metric_font = (TITLE_FACE, px(15.5), 700);
    let unit_font = (TITLE_FACE, px(9.5), 700);
    let sub_font = (BODY_FACE, px(9.5), 400);
    let small_font = (BODY_FACE, px(10.5), 600);
    let detail_label = (BODY_FACE, px(10.5), 400);
    let detail_val = (TITLE_FACE, px(11.0), 600);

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
        if let Some(name) = &snap.gpu_name {
            let shown = fit(&mut c, name, sub_font, cw - 2.0 * pad_x);
            c.text(x_left, mid + 13.0 * s, &shown, sub_font, palette::TEXT_MUTED);
            y += row_h + 11.5 * s;
        } else {
            y += row_h;
        }
    }

    // 2. CPU
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "CPU", metric_font, palette::MANGO_BLUE);
        let pct = format!("{:.0}%", snap.cpu_pct);
        c.text_right(col1_right, mid, &pct, metric_font, palette::TEXT);
        if let Some(temp) = snap.cpu_temp_c {
            draw_value_with_unit(&mut c, col2_right, mid, &temp.to_string(), "°C", metric_font, unit_font, palette::TEXT, s);
        }
        if let Some(name) = &snap.cpu_name {
            let shown = fit(&mut c, name, sub_font, cw - 2.0 * pad_x);
            c.text(x_left, mid + 13.0 * s, &shown, sub_font, palette::TEXT_MUTED);
            y += row_h + 11.5 * s;
        } else {
            y += row_h;
        }
    }

    // 3. VRAM
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "VRAM", metric_font, palette::PURPLE);
        let vram_str = format!("{:.2}", gb_f64(snap.vram_used_bytes));
        draw_value_with_unit(&mut c, col1_right + 14.0 * s, mid, &vram_str, "GB", metric_font, unit_font, palette::TEXT, s);
        y += row_h;
    }

    // 4. RAM
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "RAM", metric_font, palette::PINK);
        let ram_str = format!("{:.2}", gb_f64(snap.ram_bytes));
        draw_value_with_unit(&mut c, col1_right + 14.0 * s, mid, &ram_str, "GB", metric_font, unit_font, palette::TEXT, s);
        y += row_h;
    }

    // 5. MIVC (API/Engine row + Real/Gen FPS + ms)
    {
        let mid = y + row_h * 0.5;
        c.text(x_left, mid, "MIVC", metric_font, palette::CORAL);
        c.text(x_left, mid + 13.0 * s, "1.2.0", sub_font, palette::TEXT_MUTED);
        let fps_str = match (snap.fps, snap.shown_fps, snap.fg_gen_fps) {
            (Some(fps), Some(_shown), Some(gen_fps)) if gen_fps >= 0.5 => {
                format!("{fps:.0} (+{gen_fps:.0})")
            }
            (Some(fps), Some(shown), _) if (shown - fps).abs() >= 1.0 => {
                format!("{fps:.0} ({shown:.0})")
            }
            (Some(fps), _, _) => format!("{fps:.0}"),
            _ => "--".to_owned(),
        };
        draw_value_with_unit(&mut c, col1_right + 22.0 * s, mid, &fps_str, "FPS", metric_font, unit_font, palette::TEXT, s);
        let ms_str = snap.frame_ms.map_or_else(|| "--".to_owned(), |ms| format!("{ms:.1}"));
        draw_value_with_unit(&mut c, col2_right, mid, &ms_str, "ms", metric_font, unit_font, palette::TEXT, s);
        y += row_h + 11.5 * s;
    }

    // 5b. Active pipeline settings rows (shown in both Compact and Detailed).
    {
        let pill_f = (BODY_FACE, px(9.8), 600);
        let val_f = (TITLE_FACE, px(9.8), 600);
        c.line((x_left, y + 1.0 * s), (col2_right, y + 1.0 * s), (1.0 * s).max(1.0), palette::BORDER, 0.35);
        y += 4.0 * s;
        let max_vw = (col2_right - x_left - 34.0 * s).max(60.0);

        let mid = y + 6.5 * s;
        c.text(x_left, mid, "UPS", pill_f, palette::CYAN);
        let up_fit = fit(&mut c, &snap.upscaler_line, val_f, max_vw);
        c.text_right(col2_right, mid, &up_fit, val_f, palette::TEXT);
        y += 13.5 * s;

        if show_fx {
            let mid = y + 6.5 * s;
            c.text(x_left, mid, "DLSS", pill_f, palette::PURPLE);
            let fx_fit = fit(&mut c, &snap.dlss_fx_line, val_f, max_vw);
            c.text_right(col2_right, mid, &fx_fit, val_f, if snap.dlss_fx_active { palette::TEXT } else { palette::TEXT_MUTED });
            y += 13.5 * s;
        }

        if show_fg {
            let mid = y + 6.5 * s;
            c.text(x_left, mid, "FG", pill_f, palette::MANGO_GREEN);
            let fg_text = match (&snap.fg_label, snap.fps, snap.shown_fps, snap.fg_gen_fps) {
                (Some(lbl), Some(raw), Some(shown), Some(gen_fps)) if gen_fps >= 0.5 => {
                    format!("{lbl} · {raw:.0}+{gen_fps:.0}={shown:.0}")
                }
                (Some(lbl), _, _, _) => lbl.clone(),
                (None, _, _, _) => "Off".to_owned(),
            };
            let fg_fit = fit(&mut c, &fg_text, val_f, max_vw);
            c.text_right(col2_right, mid, &fg_fit, val_f, if snap.fg_label.is_some() { palette::MANGO_GREEN } else { palette::TEXT_MUTED });
            y += 13.5 * s;
        }

        let mid = y + 6.5 * s;
        c.text(x_left, mid, "RFX", pill_f, palette::PEACH);
        let rfx_fit = fit(&mut c, &snap.reflex_line, val_f, max_vw);
        c.text_right(col2_right, mid, &rfx_fit, val_f, palette::TEXT);
        y += 13.5 * s + 3.0 * s;
    }

    // Optional live shader compiling indicator (hidden at 0).
    if snap.shaders_waiting > 0 {
        let mid = y + 7.0 * s;
        let msg = if snap.shaders_making > 0 {
            mivc_core::i18n::format("overlay.shaders_compiling", &[&snap.shaders_making, &snap.shaders_waiting.saturating_sub(snap.shaders_making)])
        } else {
            mivc_core::i18n::format("overlay.shaders_queued", &[&snap.shaders_waiting])
        };
        c.text(x_left, mid, &msg, sub_font, palette::PEACH);
        y += 16.0 * s;
    }

    // 6. Frametime header + green line graph
    {
        let mid = y + graph_hdr_h * 0.5;
        c.text(x_left, mid, mivc_core::i18n::text("overlay.frametime"), small_font, palette::CORAL);
        let right_ms = snap.frame_ms.map_or_else(|| "-- ms".to_owned(), |ms| format!("{ms:.1} ms"));
        c.text_right(col2_right, mid, &right_ms, (TITLE_FACE, px(11.0), 700), palette::TEXT);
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
        y += 4.0 * s;
        c.line((x_left, y), (col2_right, y), (1.0 * s).max(1.0), palette::BORDER, 0.45);
        y += 6.0 * s;

        let detail_rows = [
            (mivc_core::i18n::text("perf.1pct_low"), snap.low_1pct_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::CYAN),
            (mivc_core::i18n::text("perf.01pct_low"), snap.low_01pct_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::CYAN),
            (mivc_core::i18n::text("perf.longest"), snap.longest_ms.map_or_else(|| "-".into(), format_rate_and_ms), palette::TEXT_MUTED),
        ];
        for (lbl, val, tone) in detail_rows {
            let mid = y + 7.5 * s;
            c.text(x_left, mid, lbl, detail_label, palette::TEXT_MUTED);
            c.text_right(col2_right, mid, &val, detail_val, tone);
            y += 15.5 * s;
        }

        let vram_scale = snap.vram_budget_bytes.max(snap.vram_used_bytes).max(1);
        let mid = y + 7.0 * s;
        let vram_hdr = format!(
            "{:.1} / {:.1} / {:.1} GB",
            gb_f64(snap.vram_used_bytes),
            gb_f64(snap.vram_target_bytes),
            gb_f64(snap.vram_budget_bytes)
        );
        c.text(x_left, mid, mivc_core::i18n::text("overlay.vram_budget"), detail_label, palette::PURPLE);
        c.text_right(
            col2_right,
            mid,
            &vram_hdr,
            detail_val,
            if snap.vram_used_bytes > snap.vram_budget_bytes { palette::PEACH } else { palette::TEXT },
        );
        y += 14.0 * s;

        let bar_w = (col2_right - x_left).max(20.0);
        let bar_h = 3.0 * s;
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
        y += 6.0 * s;

        for pool in &snap.pools {
            let mid = y + 7.0 * s;
            let rgb = (pool.colour[0], pool.colour[1], pool.colour[2]);
            let name = c.fitted(&pool.name, detail_label, bar_w * 0.62);
            c.text(x_left, mid, &name, detail_label, rgb);
            c.text_right(col2_right, mid, &format_size_short(pool.bytes), detail_val, palette::TEXT);
            let pw = ((pool.bytes as f64 / vram_scale as f64) as f32 * bar_w).clamp(2.0, bar_w);
            c.rect(x_left, y + 13.5 * s, x_left + pw, y + 15.5 * s, rgb, 0.85);
            y += 17.5 * s;
        }
        if snap.smaller_pools > 0 {
            let mid = y + 7.0 * s;
            c.text(x_left, mid, mivc_core::i18n::text("perf.smaller_pools"), detail_label, palette::TEXT_MUTED);
            c.text_right(col2_right, mid, &format_size_short(snap.smaller_pools), detail_val, palette::TEXT_MUTED);
            y += 15.5 * s;
        }
        if snap.shared_used_bytes >= (1 << 29) {
            let mid = y + 7.0 * s;
            c.text(x_left, mid, mivc_core::i18n::text("perf.shared"), detail_label, palette::TEXT_MUTED);
            c.text_right(
                col2_right,
                mid,
                &format!("{:.1} / {:.1} GB", gb_f64(snap.shared_used_bytes), gb_f64(snap.shared_budget_bytes)),
                detail_val,
                palette::TEXT,
            );
            y += 15.5 * s;
        }
        if let Some(fg) = &snap.fg_label {
            let mid = y + 7.0 * s;
            c.text(x_left, mid, "FG", detail_label, palette::MANGO_GREEN);
            c.text_right(col2_right, mid, fg, detail_val, palette::MANGO_GREEN);
            y += 15.5 * s;
        }
        if let Some(fw) = &snap.fw_label {
            let mid = y + 7.0 * s;
            c.text(x_left, mid, "Frame Warp", detail_label, palette::CYAN);
            c.text_right(col2_right, mid, fw, detail_val, palette::TEXT);
            y += 15.5 * s;
        }
        if let Some((text, tone)) = pad_line(snap.pad_state) {
            let mid = y + 7.0 * s;
            let rgb = match tone {
                PadTone::Low => palette::PEACH,
                PadTone::Powered => palette::MANGO_GREEN,
                PadTone::Normal => palette::TEXT,
            };
            c.text(x_left, mid, "PAD", detail_label, palette::TEXT_MUTED);
            c.text_right(col2_right, mid, &text, detail_val, rgb);
            y += 15.5 * s;
        }
        let mid = y + 7.0 * s;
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
            Pool::RayReconstruction => [120, 198, 255],
            Pool::Upload => [168, 196, 92],
            Pool::ReadBack => [204, 164, 126],
            Pool::Diagnostics => [164, 164, 196],
            Pool::AliasPool => [226, 232, 120],
        }
    }

    impl Sampler {
        pub(super) fn build_snapshot(&self, mode: Mode) -> PerfSnapshot {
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

            let (each, fg_label, slfg_live, amd) = current_active_fg();
            let present_rate = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if t1 > t0 => {
                    Some((c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64())
                }
                _ => None,
            };
            let xefg_mult = crate::xefg::status().map(|(_, shown)| shown);
            let shown_fps = shown_output_fps(fps, present_rate, each, slfg_live, amd, xefg_mult);
            let fg_gen_fps = match (fps, shown_fps) {
                (Some(raw), Some(shown)) if shown > raw + 0.5 => Some(shown - raw),
                _ => None,
            };
            LAST_FPS.store(fps.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);
            LAST_SHOWN_FPS.store(shown_fps.unwrap_or(f32::NAN).to_bits(), Ordering::Relaxed);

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
            let cpu_temp_c = sample_cpu_temp();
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
            let summary = pipeline_summary();
            let dlss_fx_active = crate::rr::is_active() || crate::rr::asked() || crate::dlss::nr::is_active() || crate::dlss::nr::asked();
            let fw_label = crate::framewarp::overlay_stats().map(|fw| {
                use crate::framewarp::WarpState;
                match fw.state {
                    WarpState::Active => format!("Reflex 2 ({:.1}ms {:.1}°)", fw.age_ms, fw.warp_deg),
                    WarpState::Ready => "Reflex 2 ready".into(),
                    WarpState::MissingDll => "no latewarp DLL".into(),
                    WarpState::NgxFailed => "NGX failed".into(),
                    WarpState::BlockedByFg => "off with FG".into(),
                    WarpState::FieldRefused => "field refused".into(),
                    WarpState::Stretched => "off: stretched".into(),
                    WarpState::CalibratingMouse => "calibrating mouse".into(),
                }
            });

            PerfSnapshot {
                mode,
                fps,
                shown_fps,
                frame_ms,
                times: self.times.iter().copied().collect(),
                gpu_pct,
                gpu_temp_c,
                gpu_name: gpu_name(),
                cpu_name: cpu_name(),
                cpu_temp_c,
                cpu_pct,
                vram_used_bytes,
                vram_target_bytes,
                vram_budget_bytes,
                ram_bytes,
                shared_used_bytes,
                shared_budget_bytes,
                upscaler_line: summary.upscaler,
                dlss_fx_line: summary.dlss_fx,
                dlss_fx_active,
                fg_label,
                fw_label,
                reflex_line: summary.reflex_fw,
                fg_gen_fps,
                pipelines_total: made + loaded,
                shaders_making: making,
                shaders_waiting: waiting,
                low_1pct_ms,
                low_01pct_ms,
                longest_ms,
                pools,
                unnamed_vram,
                smaller_pools,
                pad_state: PAD_STATE.load(Ordering::Relaxed),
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

    fn hwinfo_buffer(signature: u32, readings: &[(u32, &str, &str, f64)]) -> Vec<u8> {
        let (header, size) = (44usize, 316usize);
        let mut b = vec![0u8; header + size * readings.len()];
        b[0..4].copy_from_slice(&signature.to_le_bytes());
        b[32..36].copy_from_slice(&(header as u32).to_le_bytes());
        b[36..40].copy_from_slice(&(size as u32).to_le_bytes());
        b[40..44].copy_from_slice(&(readings.len() as u32).to_le_bytes());
        for (i, (kind, label, unit, value)) in readings.iter().enumerate() {
            let at = header + i * size;
            b[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            b[at + 12..at + 12 + label.len()].copy_from_slice(label.as_bytes());
            b[at + 268..at + 268 + unit.len()].copy_from_slice(unit.as_bytes());
            b[at + 284..at + 292].copy_from_slice(&value.to_le_bytes());
        }
        b
    }

    #[test]
    fn thermal_zone_readings_are_converted_from_tenths_of_a_kelvin() {
        assert_eq!(zone_celsius(3231.5), Some(50));
        assert_eq!(zone_celsius(0.0), None);
        assert_eq!(zone_celsius(4500.0), None);
    }

    #[test]
    fn cpu_temperature_is_read_from_hwinfo_readings() {
        let b = hwinfo_buffer(
            HWINFO_SIGNATURE,
            &[
                (5, "CPU Package", "W", 88.0),
                (1, "Motherboard", "°C", 40.0),
                (1, "CPU (Tctl/Tdie)", "°C", 67.4),
                (7, "CPU Total", "%", 30.0),
            ],
        );
        let r = parse_hwinfo(&b).expect("parsed");
        assert_eq!(r.len(), 4);
        assert_eq!(r[2].label, "CPU (Tctl/Tdie)");
        assert_eq!(pick_cpu_temp(&r), Some(67));

        let f = parse_hwinfo(&hwinfo_buffer(HWINFO_SIGNATURE, &[(1, "CPU Package", "°F", 149.0)])).unwrap();
        assert_eq!(pick_cpu_temp(&f), Some(65));
        let other = parse_hwinfo(&hwinfo_buffer(HWINFO_SIGNATURE, &[(1, "CPU IA Cores", "°C", 52.0)])).unwrap();
        assert_eq!(pick_cpu_temp(&other), Some(52));
        let none = parse_hwinfo(&hwinfo_buffer(HWINFO_SIGNATURE, &[(1, "GPU Temperature", "°C", 60.0)])).unwrap();
        assert_eq!(pick_cpu_temp(&none), None);
        assert_eq!(parse_hwinfo(&hwinfo_buffer(0x4441_4544, &[(1, "CPU Package", "°C", 50.0)])), None);
        assert_eq!(parse_hwinfo(&[0u8; 8]), None);
        let mut cut = hwinfo_buffer(HWINFO_SIGNATURE, &[(1, "CPU Package", "°C", 50.0), (1, "x", "°C", 1.0)]);
        cut.truncate(44 + 316 + 100);
        assert_eq!(parse_hwinfo(&cut).map(|r| r.len()), Some(1));
    }

    #[test]
    fn model_names_are_shortened() {
        assert_eq!(short_cpu_name("AMD Ryzen 5 3600X 6-Core Processor             "), "Ryzen 5 3600X");
        assert_eq!(short_cpu_name("AMD Ryzen 7 7800X3D 8-Core Processor"), "Ryzen 7 7800X3D");
        assert_eq!(short_cpu_name("Intel(R) Core(TM) i7-9700K CPU @ 3.60GHz"), "Core i7-9700K");
        assert_eq!(short_cpu_name("13th Gen Intel(R) Core(TM) i9-13900K"), "Core i9-13900K");
        assert_eq!(short_cpu_name("Intel(R) Core(TM) Ultra 7 155H"), "Core Ultra 7 155H");
        assert_eq!(short_gpu_name("NVIDIA GeForce RTX 4070"), "RTX 4070");
        assert_eq!(short_gpu_name("AMD Radeon RX 6700 XT"), "Radeon RX 6700 XT");
        assert_eq!(short_gpu_name("NVIDIA GeForce RTX 3060 Laptop GPU"), "RTX 3060 Laptop GPU");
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
            gpu_name: Some("RTX 4070 Ti SUPER with a very long name that does not fit the card".into()),
            cpu_name: Some("Ryzen 5 3600X".into()),
            cpu_temp_c: Some(55),
            cpu_pct: 34.0,
            vram_used_bytes: 4_800_000_000,
            vram_target_bytes: 8_500_000_000,
            vram_budget_bytes: 9_100_000_000,
            ram_bytes: 7_730_000_000,
            shared_used_bytes: 900_000_000,
            shared_budget_bytes: 7_300_000_000,
            upscaler_line: "DLSS Quality (0.67) · PK".into(),
            dlss_fx_line: "RR On · NR 50%/100%".into(),
            dlss_fx_active: true,
            fg_label: Some("DLSS 4x SL·sm86".into()),
            fw_label: Some("Reflex 2 (1.2ms 1.9°)".into()),
            reflex_line: "On (SL·noslp) · FW 1.2ms 1.9°".into(),
            fg_gen_fps: Some(168.0),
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
            pad_state: 85 | 2 << 8 | 1 << 12,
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
    fn pad_line_names_kind_battery_and_power() {
        assert_eq!(pad_line(u32::MAX), None);
        assert_eq!(pad_line(85 | 2 << 8 | 1 << 12), Some(("XBOX 85% CHG".to_owned(), PadTone::Powered)));
        assert_eq!(pad_line(20 | 1 << 8 | 2 << 12), Some(("PS 20%".to_owned(), PadTone::Low)));
        assert_eq!(pad_line(255 | 4 << 8 | 3 << 12), Some(("PAD WIRED".to_owned(), PadTone::Powered)));
        assert_eq!(pad_line(75 | 1 << 8 | 1 << 12 | 1 << 16), Some(("XBOX ~75%".to_owned(), PadTone::Normal)));
    }

    #[test]
    fn shown_output_fps_accounts_for_streamline_fsr_ngx_and_xefg() {
        // FG off -> None.
        assert_eq!(shown_output_fps(Some(30.0), Some(30.0), 0, true, false, None), None);
        // Streamline 4x (each=3) multiplies raw FPS even when PRESENTS only counts title frames.
        assert_eq!(shown_output_fps(Some(11.0), Some(11.0), 3, true, false, None), Some(44.0));
        // FSR proxy 2x (each=1).
        assert_eq!(shown_output_fps(Some(30.0), Some(30.0), 1, false, true, None), Some(60.0));
        // NGX path with measured multi-present rate keeps measured rate.
        assert_eq!(shown_output_fps(Some(30.0), Some(58.5), 1, false, false, None), Some(58.5));
        // NGX path where presents haven't reflected generated frames yet falls back to multiplier.
        assert_eq!(shown_output_fps(Some(30.0), Some(30.0), 2, false, false, None), Some(90.0));
        // XeSS FG 2x.
        assert_eq!(shown_output_fps(Some(25.0), None, 0, false, false, Some(2)), Some(50.0));
    }

    #[test]
    fn active_fg_info_reports_streamline_when_dlssfg_running_is_none() {
        let (each, lbl) = active_fg_info(None, false, true, 4, "SL·sm86", None, 0, "");
        assert_eq!(each, 3);
        assert_eq!(lbl.as_deref(), Some("DLSS 4x SL·sm86"));
        assert_eq!(shown_output_fps(Some(11.0), Some(11.0), each, true, false, None), Some(44.0));

        // When Streamline is live at 1x (inactive), fall back to Off.
        assert_eq!(active_fg_info(None, false, true, 1, "SL·sm86", None, 0, ""), (0, None));
        // XeSS FG wins when active.
        assert_eq!(
            active_fg_info(Some(("3.0".into(), 2)), true, true, 4, "SL·sm86", None, 0, ""),
            (1, Some("XeSS 3.0 2x".to_owned()))
        );
        // NGX fallback works when Streamline is inactive.
        assert_eq!(
            active_fg_info(None, false, false, 1, "SL", Some(crate::dlssfg::Generator::Dlss), 1, "NGX"),
            (1, Some("DLSS 2x NGX".to_owned()))
        );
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
