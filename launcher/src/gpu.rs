// --- Hardware Telemetry & Drive Detection ---
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_RAYTRACING_TIER_NOT_SUPPORTED, D3D12CreateDevice,
    ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1,
    IDXGIFactory6,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDiskFreeSpaceExW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty, StorageDeviceTrimProperty,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

/// Enumerates active GPU vendor identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Unknown,
}

impl GpuVendor {
    pub fn label(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Unknown => "Auto",
        }
    }

    pub fn cache_subdir(self) -> &'static str {
        match self {
            Self::Amd => "amd",
            _ => "nvidia",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GpuTier {
    Entry,
    Mid,
    High,
}

#[derive(Debug, Clone)]
pub struct GameValidation {
    pub exe_found: bool,
    pub shaders_rpf_found: bool,
    pub rpf_count: usize,
}

#[derive(Debug, Clone)]
pub struct HardwareInfo {
    pub gpu_name: String,
    pub vendor: GpuVendor,
    pub vram_mb: u64,
    pub dxr_supported: bool,
    pub avx2_supported: bool,
    pub total_ram_mb: u64,
    /// Windows commit limit (RAM plus page file) in MiB, 0 when unknown.
    pub commit_limit_mb: u64,
    pub logical_cpus: usize,
    pub game_is_hdd: bool,
    pub game_drive_label: String,
    pub gpu_tier: GpuTier,
    pub available_resolutions: Vec<(u32, u32)>,
    pub native_resolution: (u32, u32),
    /// The main display's refresh rate in Hz (60 when unknown).
    pub refresh_hz: u32,
    pub fastest_ssd: Option<char>,
}

impl Default for HardwareInfo {
    fn default() -> Self {
        Self {
            gpu_name: "Unknown GPU".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 8192,
            dxr_supported: false,
            avx2_supported: detect_avx2(),
            total_ram_mb: 16384,
            commit_limit_mb: 0,
            logical_cpus: 12,
            game_is_hdd: false,
            game_drive_label: "Not Selected".into(),
            gpu_tier: GpuTier::Mid,
            available_resolutions: vec![
                (640, 480),
                (854, 480),
                (1280, 720),
                (1600, 900),
                (1920, 1080),
                (2560, 1440),
                (3840, 2160),
            ],
            native_resolution: (1920, 1080),
            refresh_hz: 60,
            fastest_ssd: Some('C'),
        }
    }
}

impl HardwareInfo {
    pub fn detect(game_path_hint: Option<&str>) -> Self {
        let total_ram_mb = detect_ram_mb();
        let commit_limit_mb = detect_commit_limit_mb();
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8);

        // --- Adapter choice: the card the runtime will use ---
        // The runtime makes its device on the first hardware adapter in Windows' high-performance
        // order (mivc-gpu `create_host_device`); reading the same one keeps an integrated AMD or
        // Intel GPU from being taken for the discrete card (MiniXS #531).
        let mut best: Option<(String, GpuVendor, u64, bool)> = None;
        unsafe {
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory6>() {
                let mut i = 0u32;
                while let Ok(adapter) =
                    factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(i, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)
                {
                    i += 1;
                    if let Some(found) = describe_adapter(&adapter) {
                        best = Some(found);
                        break;
                    }
                }
            }
            // Without IDXGIFactory6 (Windows 10 before 1803): NVIDIA or AMD first, then the most video memory.
            let score = |vendor: GpuVendor, vram_mb: u64| {
                (if vendor == GpuVendor::Nvidia || vendor == GpuVendor::Amd { 100_000 } else { 0 }) + vram_mb
            };
            let fallback = if best.is_none() { CreateDXGIFactory1::<IDXGIFactory1>().ok() } else { None };
            if let Some(factory) = fallback {
                let mut i = 0u32;
                while let Ok(adapter) = factory.EnumAdapters1(i) {
                    i += 1;
                    let Some(found) = describe_adapter(&adapter) else {
                        continue;
                    };
                    if best.as_ref().is_none_or(|b| score(found.1, found.2) > score(b.1, b.2)) {
                        best = Some(found);
                    }
                }
            }
        }

        let (game_is_hdd, game_drive_label) = match game_path_hint.map(str::trim).filter(|s| !s.is_empty()) {
            Some(hint) => detect_storage_type(hint),
            None => (false, "Not Selected".into()),
        };
        let avx2_supported = detect_avx2();
        let (available_resolutions, native_resolution) = enumerate_display_resolutions();
        let refresh_hz = detect_refresh_hz();
        let fastest_ssd = detect_fastest_ssd();

        match best {
            Some((gpu_name, vendor, vram_mb, dxr_supported)) => {
                let gpu_tier = classify_gpu(&gpu_name, vram_mb);
                Self {
                    gpu_name,
                    vendor,
                    vram_mb,
                    dxr_supported,
                    avx2_supported,
                    total_ram_mb,
                    commit_limit_mb,
                    logical_cpus,
                    game_is_hdd,
                    game_drive_label,
                    gpu_tier,
                    available_resolutions,
                    native_resolution,
                    refresh_hz,
                    fastest_ssd,
                }
            }
            None => Self {
                avx2_supported,
                total_ram_mb,
                commit_limit_mb,
                logical_cpus,
                game_is_hdd,
                game_drive_label,
                available_resolutions,
                native_resolution,
                refresh_hz,
                fastest_ssd,
                ..Self::default()
            },
        }
    }

    pub fn refresh_drive(&mut self, game_path: &str) {
        let (is_hdd, label) = detect_storage_type(game_path);
        self.game_is_hdd = is_hdd;
        self.game_drive_label = label;
    }

    /// The page file size implied by the commit limit, in MiB (0 when the
    /// commit limit is unknown).
    pub fn page_file_mb(&self) -> u64 {
        if self.commit_limit_mb == 0 {
            return 0;
        }
        self.commit_limit_mb.saturating_sub(self.total_ram_mb)
    }

    /// Whether the page file is below the 8 GB the runtime needs: with
    /// less, Windows commit headroom runs out in long sessions and the
    /// runtime pauses pipeline and quad mask variant retention.
    pub fn page_file_short(&self) -> bool {
        self.commit_limit_mb != 0 && self.page_file_mb() < PAGE_FILE_MIN_MB
    }

    pub fn is_8gb_tier(&self) -> bool {
        self.total_ram_mb <= 10 * 1024
    }

    pub fn is_16gb_or_less(&self) -> bool {
        self.total_ram_mb <= 20 * 1024
    }

    /// An NVIDIA RTX 20 or 30 card (Turing, Ampere), where DLSS frame
    /// generation needs dlssg_sm86 (`crate::sm86`).
    pub fn is_rtx_20_30(&self) -> bool {
        if self.vendor != GpuVendor::Nvidia {
            return false;
        }
        let u = self.gpu_name.to_ascii_uppercase();
        if u.contains("ADA") || u.contains("BLACKWELL") {
            return false;
        }
        u.contains("RTX 20") || u.contains("RTX 30") || u.contains("TITAN RTX") || u.contains("QUADRO RTX") || u.contains("RTX A")
    }

    pub fn supports_dlss_fg(&self) -> bool {
        if self.vendor != GpuVendor::Nvidia {
            return false;
        }
        let u = self.gpu_name.to_ascii_uppercase();
        u.contains("RTX 40") || u.contains("RTX 50")
    }
}

/// Name, vendor, dedicated video memory (MiB) and ray tracing support of a hardware adapter;
/// None for a software one (Microsoft Basic Render Driver).
fn describe_adapter(adapter: &IDXGIAdapter1) -> Option<(String, GpuVendor, u64, bool)> {
    let desc = unsafe { adapter.GetDesc1() }.ok()?;
    if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
        return None;
    }
    let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..end]).trim().to_string();
    let vendor = match desc.VendorId {
        0x10DE => GpuVendor::Nvidia,
        0x1002 => GpuVendor::Amd,
        0x8086 => GpuVendor::Intel,
        _ => GpuVendor::Unknown,
    };
    let vram_mb = (desc.DedicatedVideoMemory as u64) >> 20;
    #[allow(unused_unsafe)]
    let dxr = unsafe { check_dxr(adapter, &name) };
    Some((name, vendor, vram_mb, dxr))
}

// --- GPU Tier Classification ---
/// Classifies adapter compute tier using architecture family and VRAM capacity.
fn classify_gpu(name: &str, vram_mb: u64) -> GpuTier {
    let u = name.to_ascii_uppercase();
    if u.contains("GTX ")
        || u.contains("RX 570")
        || u.contains("RX 580")
        || u.contains("RX 590")
        || u.contains("RX 6400")
        || u.contains("RX 6500")
        || u.contains("RTX 2060")
        || u.contains("RTX 3050")
        || u.contains("RTX 5050")
        || u.contains("ARC A380")
        || vram_mb <= 6500
    {
        return GpuTier::Entry;
    }
    if u.contains("3080")
        || u.contains("3090")
        || u.contains("4070")
        || u.contains("4080")
        || u.contains("4090")
        || u.contains("5070")
        || u.contains("5080")
        || u.contains("5090")
        || u.contains("6800")
        || u.contains("6900")
        || u.contains("7800")
        || u.contains("7900")
        || u.contains("9070")
        || (!u.contains("9060") && !u.contains("B570") && vram_mb >= 14_000)
    {
        return GpuTier::High;
    }
    if u.contains("3060")
        || u.contains("3070")
        || u.contains("4060")
        || u.contains("5060")
        || u.contains("6600")
        || u.contains("6700")
        || u.contains("7600")
        || u.contains("7700")
        || u.contains("9060")
        || u.contains("ARC A580")
        || u.contains("ARC A750")
        || u.contains("ARC A770")
        || u.contains("ARC B570")
        || u.contains("ARC B580")
    {
        return GpuTier::Mid;
    }
    if vram_mb >= 11_000 { GpuTier::High } else { GpuTier::Mid }
}

/// The drive letter of `path`: `E:\..`, `e:/..`, `\\?\E:\..`, or a relative path made absolute.
fn drive_letter_of(path: &str) -> Option<char> {
    let parse = |p: &str| {
        let p = p.trim().trim_start_matches(r"\\?\").trim_start_matches("//?/");
        let mut c = p.chars();
        let letter = c.next()?;
        (letter.is_ascii_alphabetic() && c.next() == Some(':')).then(|| letter.to_ascii_uppercase())
    };
    parse(path).or_else(|| std::path::absolute(Path::new(path.trim())).ok().and_then(|p| parse(&p.to_string_lossy())))
}

/// HDD (`Some(true)`), SSD (`Some(false)`) or not known, from the volume's answers: the seek penalty first,
/// TRIM where the seek penalty query is not answered (an SSD has TRIM on, a hard drive does not).
fn drive_is_hdd(seek_penalty: Option<bool>, trim: Option<bool>) -> Option<bool> {
    match (seek_penalty, trim) {
        (Some(penalty), _) => Some(penalty),
        (None, Some(trim_on)) => Some(!trim_on),
        (None, None) => None,
    }
}

/// Queries Win32 storage properties to tell HDDs from SSD/NVMe drives. A drive whose type cannot be read
/// counts as an SSD: the HDD options (sequential reader, elevator, catch-up) slow an SSD down, and a real HDD
/// can turn them on in the Performance tab.
pub fn detect_storage_type(path: &str) -> (bool, String) {
    if path.trim().is_empty() {
        return (false, "Not Selected".into());
    }
    let Some(letter) = drive_letter_of(path) else {
        return (false, "Unknown (SSD assumed)".into());
    };

    let vol = format!(r"\\.\{letter}:");
    let wide: Vec<u16> = OsStr::new(&vol).encode_wide().chain(Some(0)).collect();
    let (seek_penalty, trim) = unsafe {
        let Ok(handle) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return (false, format!("{letter}: Unknown (SSD assumed)"));
        };
        let seek_penalty = query_storage::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(handle, StorageDeviceSeekPenaltyProperty)
            .map(|d| d.IncursSeekPenalty);
        let trim = query_storage::<DEVICE_TRIM_DESCRIPTOR>(handle, StorageDeviceTrimProperty).map(|d| d.TrimEnabled);
        let _ = CloseHandle(handle);
        (seek_penalty, trim)
    };
    match drive_is_hdd(seek_penalty, trim) {
        Some(true) => (true, format!("{letter}: HDD")),
        Some(false) => (false, format!("{letter}: SSD/NVMe")),
        None => (false, format!("{letter}: Unknown (SSD assumed)")),
    }
}

/// One storage property of an open volume, `None` where the driver does not answer.
///
/// # Safety
/// `handle` is an open volume handle.
unsafe fn query_storage<T: Default>(handle: HANDLE, id: STORAGE_PROPERTY_ID) -> Option<T> {
    let mut query = STORAGE_PROPERTY_QUERY { PropertyId: id, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut out = T::default();
    let mut bytes_returned = 0u32;
    // SAFETY: both buffers are local and sized as given.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw mut query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&raw mut out).cast()),
            size_of::<T>() as u32,
            Some(&raw mut bytes_returned),
            None,
        )
    };
    (ok.is_ok() && bytes_returned as usize >= size_of::<T>()).then_some(out)
}

#[cfg(test)]
mod drive_tests {
    use super::{drive_is_hdd, drive_letter_of};

    #[test]
    fn drive_letters_from_every_path_form() {
        assert_eq!(drive_letter_of(r"E:\Games\x.exe"), Some('E'));
        assert_eq!(drive_letter_of("f:/ggs/videogame2"), Some('F'));
        assert_eq!(drive_letter_of(r"\\?\D:\Games"), Some('D'));
    }

    #[test]
    fn an_unanswered_drive_is_not_taken_for_an_hdd() {
        assert_eq!(drive_is_hdd(Some(true), None), Some(true));
        assert_eq!(drive_is_hdd(Some(false), Some(false)), Some(false));
        assert_eq!(drive_is_hdd(None, Some(true)), Some(false));
        assert_eq!(drive_is_hdd(None, Some(false)), Some(true));
        assert_eq!(drive_is_hdd(None, None), None);
    }
}

fn detect_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}

/// Returns `(free_gb, total_gb)` for the volume containing `path`.
pub fn drive_space_gb(path: &str) -> Option<(f64, f64)> {
    let p = Path::new(path);
    let root = p
        .to_string_lossy()
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| format!(r"{}:\", c.to_ascii_uppercase()))?;
    let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut avail),
            Some(&mut total),
            Some(&mut free),
        )
    };
    if ok.is_ok() && total > 0 {
        let div = 1024.0 * 1024.0 * 1024.0;
        Some((avail as f64 / div, total as f64 / div))
    } else {
        None
    }
}

/// Validates a game folder or executable and counts RPF archives.
pub fn validate_game_path(exe_or_dir: &str) -> GameValidation {
    if exe_or_dir.trim().is_empty() {
        return GameValidation {
            exe_found: false,
            shaders_rpf_found: false,
            rpf_count: 0,
        };
    }
    let p = Path::new(exe_or_dir);
    let (dir, resolved_exe) = if p.is_file() {
        let d = p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        (d, Some(p.to_string_lossy().into_owned()))
    } else if p.is_dir() {
        let candidate = locate_game_exe_in_dir(p);
        (
            candidate
                .as_ref()
                .and_then(|c| c.parent())
                .unwrap_or(p)
                .to_path_buf(),
            candidate.map(|c| c.to_string_lossy().into_owned()),
        )
    } else {
        let d = p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        let cand = if d.is_dir() {
            locate_game_exe_in_dir(&d)
        } else {
            None
        };
        (d, cand.map(|c| c.to_string_lossy().into_owned()))
    };

    let exe_found = resolved_exe
        .as_ref()
        .is_some_and(|e| Path::new(e).is_file());
    let shaders_rpf_found = dir.join("shaders.rpf").is_file();
    let mut rpf_count = 0usize;
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("rpf"))
            {
                rpf_count += 1;
            }
        }
    }

    GameValidation {
        exe_found,
        shaders_rpf_found,
        rpf_count,
    }
}

/// Searches a folder and one nested subdirectory for game_scarlett_master.exe.
pub fn locate_game_exe_in_dir(dir: &Path) -> Option<std::path::PathBuf> {
    let direct = dir.join("game_scarlett_master.exe");
    if direct.is_file() {
        return Some(direct);
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                let nested = p.join("game_scarlett_master.exe");
                if nested.is_file() {
                    return Some(nested);
                }
            }
        }
    }
    None
}

/// The smallest page file the launcher does not warn about.
pub const PAGE_FILE_MIN_MB: u64 = 8 * 1024;

fn detect_commit_limit_mb() -> u64 {
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            // ullTotalPageFile is the system commit limit: RAM plus page files.
            status.ullTotalPageFile >> 20
        } else {
            0
        }
    }
}

fn detect_ram_mb() -> u64 {
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            (status.ullTotalPhys >> 20) as u64
        } else {
            16384
        }
    }
}

unsafe fn check_dxr(adapter: &IDXGIAdapter1, name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    if upper.contains("GTX ")
        || upper.contains("RX 580")
        || upper.contains("RX 570")
        || upper.contains("RX 480")
    {
        return false;
    }
    let mut device: Option<ID3D12Device> = None;
    let res = unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) };
    if res.is_err() {
        return false;
    }
    let Some(dev) = device else {
        return false;
    };
    let mut opts = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    let ok = unsafe {
        dev.CheckFeatureSupport(
            windows::Win32::Graphics::Direct3D12::D3D12_FEATURE_D3D12_OPTIONS5,
            (&raw mut opts).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
        )
    };
    ok.is_ok() && opts.RaytracingTier != D3D12_RAYTRACING_TIER_NOT_SUPPORTED
}

/// Enumerates hardware display resolutions supported by the primary monitor output.
/// The main display's refresh rate in Hz from its current mode.
pub fn detect_refresh_hz() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};

    let mut cur: DEVMODEW = unsafe { std::mem::zeroed() };
    cur.dmSize = size_of::<DEVMODEW>() as u16;
    let hz = if unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut cur) } != 0 {
        cur.dmDisplayFrequency
    } else {
        0
    };
    normalize_refresh_hz(hz)
}

/// `hz` as a refresh rate to plan for: 60 when Windows reports none (0 and 1
/// mean the hardware default), else at most 500.
pub fn normalize_refresh_hz(hz: u32) -> u32 {
    if hz < 24 { 60 } else { hz.min(500) }
}

pub fn enumerate_display_resolutions() -> (Vec<(u32, u32)>, (u32, u32)) {
    use std::collections::BTreeSet;
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };

    let mut set = BTreeSet::<(u32, u32)>::new();
    let mut native = (1920u32, 1080u32);
    let mut max_w = 1920u32;
    let mut max_h = 1080u32;

    unsafe {
        let mut cur: DEVMODEW = std::mem::zeroed();
        cur.dmSize = size_of::<DEVMODEW>() as u16;
        if EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut cur) != 0
            && cur.dmPelsWidth >= 640
            && cur.dmPelsHeight >= 480
        {
            native = (cur.dmPelsWidth, cur.dmPelsHeight);
            max_w = max_w.max(cur.dmPelsWidth);
            max_h = max_h.max(cur.dmPelsHeight);
            set.insert(native);
        }

        let mut idx = 0u32;
        loop {
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = size_of::<DEVMODEW>() as u16;
            if EnumDisplaySettingsW(std::ptr::null(), idx, &mut dm) == 0 {
                break;
            }
            idx += 1;
            let w = dm.dmPelsWidth;
            let h = dm.dmPelsHeight;
            if w >= 640 && h >= 480 {
                max_w = max_w.max(w);
                max_h = max_h.max(h);
                set.insert((w, h));
            }
        }
    }

    for (w, h) in [
        (640, 480),
        (854, 480),
        (1280, 720),
        (1600, 900),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
    ] {
        if w <= max_w && h <= max_h {
            set.insert((w, h));
        }
    }
    if set.is_empty() {
        set.insert((1280, 720));
        set.insert((1920, 1080));
    }

    let mut list: Vec<(u32, u32)> = set.into_iter().collect();
    list.sort_by_key(|&(w, h)| (w as u64 * h as u64, w));
    (list, native)
}

/// The runtime stops writing the texture store while the cache drive has less
/// free space than this (`MIN_FREE_BYTES` in the dstorage store).
pub const CACHE_FREE_FLOOR_GB: f64 = 6.0;
/// Free space on the cache drive under this is reported as close to the floor.
pub const CACHE_FREE_LOW_GB: f64 = 15.0;
/// Texture store cap choices in GB (0: the runtime's default).
pub const STORE_CAP_STEPS_GB: [u32; 8] = [0, 2, 4, 8, 16, 32, 64, 128];

/// A fixed drive with its storage kind and space.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveInfo {
    pub letter: char,
    pub is_hdd: bool,
    pub label: String,
    pub free_gb: f64,
    pub total_gb: f64,
}

/// How the free space on a cache drive stands against the store's floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheFree {
    Ok,
    Low,
    Paused,
}

pub fn cache_free_status(free_gb: f64) -> CacheFree {
    if free_gb < CACHE_FREE_FLOOR_GB {
        CacheFree::Paused
    } else if free_gb < CACHE_FREE_LOW_GB {
        CacheFree::Low
    } else {
        CacheFree::Ok
    }
}

/// Texture store cap to suggest for a cache drive: 2 GB on a hard drive,
/// otherwise the largest step within half the space above the floor.
pub fn recommended_store_cap_gb(is_hdd: bool, free_gb: f64) -> u32 {
    if is_hdd {
        return 2;
    }
    let half = (free_gb - CACHE_FREE_FLOOR_GB).max(0.0) / 2.0;
    STORE_CAP_STEPS_GB
        .iter()
        .copied()
        .filter(|s| *s > 0 && f64::from(*s) <= half)
        .max()
        .unwrap_or(2)
}

/// Lists the fixed drives C: to Z: with their storage kind and space.
pub fn scan_fixed_drives() -> Vec<DriveInfo> {
    use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    const DRIVE_FIXED: u32 = 3;

    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    for bit in 2..26u32 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit as u8) as char;
        let root = format!(r"{letter}:\");
        let wide: Vec<u16> = OsStr::new(&root).encode_wide().chain(Some(0)).collect();
        let dtype = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        if dtype != DRIVE_FIXED {
            continue;
        }
        let (is_hdd, label) = detect_storage_type(&root);
        let (free_gb, total_gb) = drive_space_gb(&root).unwrap_or((0.0, 0.0));
        drives.push(DriveInfo { letter, is_hdd, label, free_gb, total_gb });
    }
    drives
}

/// Selects the fixed SSD volume with the largest free space for caches and saves.
pub fn detect_fastest_ssd() -> Option<char> {
    scan_fixed_drives()
        .into_iter()
        .filter(|d| !d.is_hdd)
        .fold(None::<DriveInfo>, |best, d| match best {
            Some(b) if b.free_gb >= d.free_gb => Some(b),
            _ => Some(d),
        })
        .map(|d| d.letter)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(ram_mb: u64, commit_limit_mb: u64) -> HardwareInfo {
        HardwareInfo { total_ram_mb: ram_mb, commit_limit_mb, ..HardwareInfo::default() }
    }

    #[test]
    fn store_cap_suggestion_leaves_room_above_the_floor() {
        assert_eq!(recommended_store_cap_gb(false, 100.0), 32);
        assert_eq!(recommended_store_cap_gb(false, 500.0), 128);
        assert_eq!(recommended_store_cap_gb(false, 40.0), 16);
        assert_eq!(recommended_store_cap_gb(false, 8.0), 2);
        assert_eq!(recommended_store_cap_gb(true, 900.0), 2);
    }

    #[test]
    fn cache_free_status_follows_the_store_floor() {
        assert_eq!(cache_free_status(5.9), CacheFree::Paused);
        assert_eq!(cache_free_status(6.0), CacheFree::Low);
        assert_eq!(cache_free_status(14.9), CacheFree::Low);
        assert_eq!(cache_free_status(15.0), CacheFree::Ok);
    }

    #[test]
    fn page_file_is_the_commit_limit_past_ram() {
        // The 6 GB laptop profile: 24 GB RAM, commit limit 25,819 MiB.
        let laptop = with(24_284, 25_819);
        assert_eq!(laptop.page_file_mb(), 1_535);
        assert!(laptop.page_file_short());
        // 16 GB RAM with a 16 GB page file is fine.
        let ok = with(16_384, 32_768);
        assert_eq!(ok.page_file_mb(), 16_384);
        assert!(!ok.page_file_short());
        // Exactly 8 GB is enough.
        assert!(!with(16_384, 16_384 + PAGE_FILE_MIN_MB).page_file_short());
    }

    #[test]
    fn an_unknown_commit_limit_never_warns() {
        let unknown = with(16_384, 0);
        assert_eq!(unknown.page_file_mb(), 0);
        assert!(!unknown.page_file_short());
    }

    #[test]
    fn classify_gpu_covers_modern_mid_and_entry_cards() {
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5050", 8_192), GpuTier::Entry);
        assert_eq!(classify_gpu("AMD Radeon RX 9060 XT", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 9060 XT", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("Intel(R) Arc(TM) B570 Graphics", 10_240), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 9070 XT", 16_384), GpuTier::High);
    }
}
