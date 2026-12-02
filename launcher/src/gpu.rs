// Upstream attribution: Built for MiamiVice Launcher v1.0.4
// (Marvisak/VIctory & trustno1-coder/VIctory-NVIDIA hardware tiering; GPL-3.0).
//! Smart DXGI GPU, VRAM, DXR, host RAM, logical CPU, and Win32 game-drive
//! HDD vs SSD detection for Auto-Optimize and NVIDIA/AMD cache routing.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_RAYTRACING_TIER_NOT_SUPPORTED, D3D12CreateDevice,
    ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIAdapter1, IDXGIFactory1,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDiskFreeSpaceExW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecTier {
    BelowMinimum,
    Min720p30,
    Mid720p60,
    High1080p30,
    Rec1080p60,
}

impl SpecTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::BelowMinimum => "Below 720p30 Minimum",
            Self::Min720p30 => "720p30 (Minimum Tier)",
            Self::Mid720p60 => "720p60 Tier",
            Self::High1080p30 => "1080p30 Tier",
            Self::Rec1080p60 => "1080p60 (Recommended Tier)",
        }
    }

    pub fn summary(self) -> &'static str {
        match self {
            Self::BelowMinimum => "Missing AVX2, <16 GB RAM, or <8 GB VRAM — expect reduced stability.",
            Self::Min720p30 => "Matches i5-9400 / R3 3100 + 16 GB RAM + 8 GB GPU baseline (720p 30 FPS).",
            Self::Mid720p60 => "Matches i5-10600K / R5 3600X + 16 GB RAM + 10-12 GB GPU (720p 60 FPS / 1080p 30 FPS).",
            Self::High1080p30 => "Matches i5-10400 / R5 3600 + 16 GB RAM + 10-12 GB GPU (1080p 30 FPS; Frame Gen -> 60).",
            Self::Rec1080p60 => "Matches i5-12600K / R5 5600X + 32 GB RAM + RTX 3080 / RX 6800 XT (1080p 60 FPS).",
        }
    }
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
    pub logical_cpus: usize,
    pub game_is_hdd: bool,
    pub game_drive_label: String,
    pub gpu_tier: GpuTier,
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
            logical_cpus: 12,
            game_is_hdd: true,
            game_drive_label: "HDD".into(),
            gpu_tier: GpuTier::Mid,
        }
    }
}

impl HardwareInfo {
    pub fn detect(game_path_hint: Option<&str>) -> Self {
        let total_ram_mb = detect_ram_mb();
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8);

        let mut best: Option<(String, GpuVendor, u64, bool)> = None;
        unsafe {
            if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
                let mut i = 0u32;
                while let Ok(adapter) = factory.EnumAdapters1(i) {
                    i += 1;
                    let Ok(desc) = adapter.GetDesc1() else {
                        continue;
                    };
                    if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 {
                        continue;
                    }
                    let end = desc
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(desc.Description.len());
                    let name = String::from_utf16_lossy(&desc.Description[..end])
                        .trim()
                        .to_string();
                    let vendor = match desc.VendorId {
                        0x10DE => GpuVendor::Nvidia,
                        0x1002 => GpuVendor::Amd,
                        0x8086 => GpuVendor::Intel,
                        _ => GpuVendor::Unknown,
                    };
                    let vram_mb = (desc.DedicatedVideoMemory as u64) >> 20;
                    let dxr = check_dxr(&adapter, &name);
                    let score = (if vendor == GpuVendor::Nvidia || vendor == GpuVendor::Amd {
                        100_000
                    } else {
                        0
                    }) + vram_mb;
                    let replace = best.as_ref().is_none_or(|(_, bv, bvram, _)| {
                        let bscore = (if *bv == GpuVendor::Nvidia || *bv == GpuVendor::Amd {
                            100_000
                        } else {
                            0
                        }) + *bvram;
                        score > bscore
                    });
                    if replace {
                        best = Some((name, vendor, vram_mb, dxr));
                    }
                }
            }
        }

        let (game_is_hdd, game_drive_label) = detect_storage_type(game_path_hint.unwrap_or(r"F:\ggs\videogame2"));
        let avx2_supported = detect_avx2();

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
                    logical_cpus,
                    game_is_hdd,
                    game_drive_label,
                    gpu_tier,
                }
            }
            None => Self {
                avx2_supported,
                total_ram_mb,
                logical_cpus,
                game_is_hdd,
                game_drive_label,
                ..Self::default()
            },
        }
    }

    pub fn matched_spec_tier(&self) -> SpecTier {
        if !self.avx2_supported || self.total_ram_mb < 14_000 || self.vram_mb < 7_200 || self.logical_cpus < 6 {
            return SpecTier::BelowMinimum;
        }
        // 1080p60 (Recommended): 12T+ CPU, 32 GB RAM, High GPU (RTX 3080 / RX 6800 XT / 10+ GB), SSD
        if self.logical_cpus >= 12
            && self.total_ram_mb >= 28_000
            && self.gpu_tier == GpuTier::High
            && self.vram_mb >= 9_500
            && !self.game_is_hdd
        {
            return SpecTier::Rec1080p60;
        }
        // 1080p30 / 720p60: 12T+ CPU, 16+ GB RAM, 10+ GB GPU
        if self.logical_cpus >= 12 && self.vram_mb >= 9_500 {
            if self.gpu_tier == GpuTier::High {
                return SpecTier::High1080p30;
            }
            return SpecTier::Mid720p60;
        }
        SpecTier::Min720p30
    }

    pub fn refresh_drive(&mut self, game_path: &str) {
        let (is_hdd, label) = detect_storage_type(game_path);
        self.game_is_hdd = is_hdd;
        self.game_drive_label = label;
    }

    pub fn is_8gb_tier(&self) -> bool {
        self.total_ram_mb <= 10 * 1024
    }

    pub fn is_16gb_or_less(&self) -> bool {
        self.total_ram_mb <= 20 * 1024
    }

    pub fn supports_dlss_fg(&self) -> bool {
        if self.vendor != GpuVendor::Nvidia {
            return false;
        }
        let u = self.gpu_name.to_ascii_uppercase();
        u.contains("RTX 40") || u.contains("RTX 50")
    }
}

fn classify_gpu(name: &str, vram_mb: u64) -> GpuTier {
    let u = name.to_ascii_uppercase();
    if u.contains("GTX ")
        || u.contains("RX 570")
        || u.contains("RX 580")
        || u.contains("RX 590")
        || u.contains("RTX 3050")
        || u.contains("RTX 2060")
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
        || vram_mb >= 10000
    {
        return GpuTier::High;
    }
    GpuTier::Mid
}

/// Uses Win32 `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceSeekPenaltyProperty`)
/// on the game's volume root (e.g. `\\.\F:`) to determine HDD vs SSD without spawning shells.
fn detect_storage_type(path: &str) -> (bool, String) {
    let drive_letter = Path::new(path)
        .to_string_lossy()
        .chars()
        .next()
        .filter(|c| c.is_ascii_alphabetic())
        .map(|c| c.to_ascii_uppercase());

    let Some(letter) = drive_letter else {
        return (true, "Unknown (HDD Safe)".into());
    };

    let vol = format!(r"\\.\{letter}:");
    let wide: Vec<u16> = OsStr::new(&vol).encode_wide().chain(Some(0)).collect();
    unsafe {
        let Ok(handle) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return (true, format!("{letter}: HDD Safe"));
        };

        let mut query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut out = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut bytes_returned = 0u32;
        let ok = DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw mut query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&raw mut out).cast()),
            size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&raw mut bytes_returned),
            None,
        );
        let _ = CloseHandle(handle);

        if ok.is_ok() {
            if out.IncursSeekPenalty {
                return (true, format!("{letter}: HDD"));
            }
            return (false, format!("{letter}: SSD/NVMe"));
        }
    }
    (true, format!("{letter}: HDD Safe"))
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

/// Validates a game executable or game folder, auto-locating `game_scarlett_master.exe`
/// and checking for core archive files (`shaders.rpf` / `.rpf` packs).
pub fn validate_game_path(exe_or_dir: &str) -> GameValidation {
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

pub fn locate_game_exe_in_dir(dir: &Path) -> Option<std::path::PathBuf> {
    let direct = dir.join("game_scarlett_master.exe");
    if direct.is_file() {
        return Some(direct);
    }
    // Check 1 level deep (e.g. user picked outer folder containing `Content/game_scarlett_master.exe`)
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
