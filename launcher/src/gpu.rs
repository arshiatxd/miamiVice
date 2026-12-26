// --- Hardware Telemetry & Drive Detection ---
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_FEATURE, D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_RAYTRACING_TIER_NOT_SUPPORTED,
    D3D12CreateDevice, ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
    IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIFactory6,
};
use windows::Win32::Storage::FileSystem::{
    BusTypeNvme, CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetDiskFreeSpaceExW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY,
    PropertyStandardQuery, STORAGE_ADAPTER_DESCRIPTOR, STORAGE_DEVICE_DESCRIPTOR,
    STORAGE_PROPERTY_ID, STORAGE_PROPERTY_QUERY, StorageAdapterProperty,
    StorageDeviceProperty, StorageDeviceSeekPenaltyProperty, StorageDeviceTrimProperty,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{
    GetLogicalProcessorInformationEx, GlobalMemoryStatusEx, MEMORYSTATUSEX, RelationProcessorCore,
};
use windows::core::{Interface, PCSTR, PCWSTR};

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

/// Video memory capacity buckets matching desktop/laptop GPU SKUs (6/8/10/12/16/24+ GB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VramTier {
    Under6Gb,
    Gb6,
    Gb8,
    Gb10,
    Gb12,
    Gb16,
    Gb24Plus,
}

/// Classifies dedicated VRAM (MiB, accounting for DXGI reporting slightly under nominal GB).
pub fn classify_vram(vram_mb: u64) -> VramTier {
    if vram_mb < 5_500 {
        VramTier::Under6Gb
    } else if vram_mb <= 7_000 {
        VramTier::Gb6
    } else if vram_mb <= 9_500 {
        VramTier::Gb8
    } else if vram_mb <= 11_200 {
        VramTier::Gb10
    } else if vram_mb <= 14_500 {
        VramTier::Gb12
    } else if vram_mb <= 21_000 {
        VramTier::Gb16
    } else {
        VramTier::Gb24Plus
    }
}

/// CPU thread/architecture tier for crowd, LOD, and frame-pacing scaling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CpuTier {
    Legacy,
    Budget4C8T,
    Mid6C12T,
    High8C16T,
    Ultra12CPlus,
}

impl CpuTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Legacy => "Low CPU",
            Self::Budget4C8T => "Budget CPU",
            Self::Mid6C12T => "Mid CPU",
            Self::High8C16T => "High CPU",
            Self::Ultra12CPlus => "Ultra CPU",
        }
    }
}

/// Physical/logical P-core vs E-core CPU topology for hybrid scheduler alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTopology {
    pub physical_cores: usize,
    pub logical_cpus: usize,
    pub p_cores: usize,
    pub p_logical_cpus: usize,
    pub e_cores: usize,
    pub is_hybrid: bool,
}

impl Default for CpuTopology {
    fn default() -> Self {
        Self::uniform(12)
    }
}

impl CpuTopology {
    pub fn uniform(logical_cpus: usize) -> Self {
        let logical = logical_cpus.max(1);
        let physical = (logical / 2).max(1);
        Self {
            physical_cores: physical,
            logical_cpus: logical,
            p_cores: physical,
            p_logical_cpus: logical,
            e_cores: 0,
            is_hybrid: false,
        }
    }

    pub fn summary_label(self) -> String {
        if self.is_hybrid {
            format!("{}P+{}E ({}T)", self.p_cores, self.e_cores, self.logical_cpus)
        } else {
            format!("{}C/{}T", self.physical_cores, self.logical_cpus)
        }
    }
}

/// Classifies CPU compute tier from logical thread count, AVX2, and X3D cache model hint.
pub fn classify_cpu(logical_cpus: usize, avx2_supported: bool, cpu_name: &str) -> CpuTier {
    if logical_cpus <= 6 || !avx2_supported {
        CpuTier::Legacy
    } else if logical_cpus <= 8 {
        CpuTier::Budget4C8T
    } else if logical_cpus <= 12 {
        CpuTier::Mid6C12T
    } else if logical_cpus <= 16 {
        if cpu_name.to_ascii_uppercase().contains("X3D") {
            CpuTier::Ultra12CPlus
        } else {
            CpuTier::High8C16T
        }
    } else {
        CpuTier::Ultra12CPlus
    }
}

/// Classifies hybrid CPUs by P-core logical threads since title/frame threads bind to P-cores.
pub fn classify_cpu_topology(topo: CpuTopology, avx2_supported: bool, cpu_name: &str) -> CpuTier {
    let frame_threads = if topo.is_hybrid && topo.p_logical_cpus > 0 {
        topo.p_logical_cpus
    } else {
        topo.logical_cpus
    };
    classify_cpu(frame_threads, avx2_supported, cpu_name)
}

/// Detected storage medium class for Game and Cache volumes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StorageKind {
    NvmeSsd,
    #[default]
    SataSsd,
    Hdd7200,
    Hdd5400,
    HddUnknownRpm,
    Unknown,
}

impl StorageKind {
    pub fn is_hdd(self) -> bool {
        matches!(self, Self::Hdd7200 | Self::Hdd5400 | Self::HddUnknownRpm)
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::NvmeSsd => "NVMe SSD",
            Self::SataSsd => "SATA SSD",
            Self::Hdd7200 => "HDD (7200 RPM)",
            Self::Hdd5400 => "HDD (5400 RPM)",
            Self::HddUnknownRpm => "HDD",
            Self::Unknown => "Unknown (SSD assumed)",
        }
    }

    /// Infers a storage tier from a legacy `(is_hdd, label)` hint for deterministic tests.
    pub fn from_label_hint(is_hdd: bool, label: &str) -> Self {
        let u = label.to_ascii_uppercase();
        if is_hdd {
            if u.contains("5400") || u.contains("5900") {
                Self::Hdd5400
            } else if u.contains("7200") {
                Self::Hdd7200
            } else {
                Self::HddUnknownRpm
            }
        } else if u.contains("SATA") {
            Self::SataSsd
        } else if u.contains("NVME") || u.contains("SSD") {
            Self::NvmeSsd
        } else {
            Self::SataSsd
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
    pub device_id: u32,
    pub vram_mb: u64,
    pub dxr_supported: bool,
    pub driver_umd_version: Option<u64>,
    pub d3d12_options22_byte_offset_views: Option<bool>,
    pub on_wine: bool,
    pub cpu_name: String,
    pub avx2_supported: bool,
    pub total_ram_mb: u64,
    /// Windows commit limit (RAM plus page file) in MiB, 0 when unknown.
    pub commit_limit_mb: u64,
    pub logical_cpus: usize,
    pub cpu_topology: CpuTopology,
    pub game_is_hdd: bool,
    pub game_storage_kind: StorageKind,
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
            device_id: 0,
            vram_mb: 8192,
            dxr_supported: false,
            driver_umd_version: None,
            d3d12_options22_byte_offset_views: None,
            on_wine: false,
            cpu_name: String::new(),
            avx2_supported: detect_avx2(),
            total_ram_mb: 16384,
            commit_limit_mb: 0,
            logical_cpus: 12,
            cpu_topology: CpuTopology::uniform(12),
            game_is_hdd: false,
            game_storage_kind: StorageKind::NvmeSsd,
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

struct AdapterProbe {
    name: String,
    vendor: GpuVendor,
    device_id: u32,
    vram_mb: u64,
    dxr_supported: bool,
    driver_umd_version: Option<u64>,
    options22_byte_offset_views: Option<bool>,
}

impl HardwareInfo {
    pub fn detect(game_path_hint: Option<&str>) -> Self {
        let total_ram_mb = detect_ram_mb();
        let commit_limit_mb = detect_commit_limit_mb();
        let logical_cpus = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8);
        let cpu_topology = detect_cpu_topology(logical_cpus);
        let cpu_name = detect_cpu_name();
        let on_wine = detect_on_wine();

        // --- Adapter Selection ---
        // Match runtime's high-performance DXGI adapter order so iGPUs are not picked over discrete GPUs.
        let mut best: Option<AdapterProbe> = None;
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
                    if best.as_ref().is_none_or(|b| score(found.vendor, found.vram_mb) > score(b.vendor, b.vram_mb)) {
                        best = Some(found);
                    }
                }
            }
        }

        let (game_storage_kind, game_drive_label) = match game_path_hint.map(str::trim).filter(|s| !s.is_empty()) {
            Some(hint) => detect_storage_kind(hint),
            None => (StorageKind::NvmeSsd, "Not Selected".into()),
        };
        let game_is_hdd = game_storage_kind.is_hdd();
        let avx2_supported = detect_avx2();
        let (available_resolutions, native_resolution) = enumerate_display_resolutions();
        let refresh_hz = detect_refresh_hz();
        let fastest_ssd = detect_fastest_ssd();

        match best {
            Some(probe) => {
                let gpu_tier = classify_gpu(&probe.name, probe.vram_mb);
                Self {
                    gpu_name: probe.name,
                    vendor: probe.vendor,
                    device_id: probe.device_id,
                    vram_mb: probe.vram_mb,
                    dxr_supported: probe.dxr_supported,
                    driver_umd_version: probe.driver_umd_version,
                    d3d12_options22_byte_offset_views: probe.options22_byte_offset_views,
                    on_wine,
                    cpu_name,
                    avx2_supported,
                    total_ram_mb,
                    commit_limit_mb,
                    logical_cpus,
                    cpu_topology,
                    game_is_hdd,
                    game_storage_kind,
                    game_drive_label,
                    gpu_tier,
                    available_resolutions,
                    native_resolution,
                    refresh_hz,
                    fastest_ssd,
                }
            }
            None => Self {
                on_wine,
                cpu_name,
                avx2_supported,
                total_ram_mb,
                commit_limit_mb,
                logical_cpus,
                cpu_topology,
                game_is_hdd,
                game_storage_kind,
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
        let (kind, label) = detect_storage_kind(game_path);
        self.game_storage_kind = kind;
        self.game_is_hdd = kind.is_hdd();
        self.game_drive_label = label;
    }

    pub fn vram_tier(&self) -> VramTier {
        classify_vram(self.vram_mb)
    }

    pub fn cpu_tier(&self) -> CpuTier {
        if self.cpu_topology.is_hybrid {
            classify_cpu_topology(self.cpu_topology, self.avx2_supported, &self.cpu_name)
        } else {
            classify_cpu(self.logical_cpus, self.avx2_supported, &self.cpu_name)
        }
    }

    pub fn is_laptop(&self) -> bool {
        let u = self.gpu_name.to_ascii_uppercase();
        u.contains("LAPTOP") || u.contains("MOBILE") || u.contains("MAX-Q")
    }

    pub fn effective_frame_threads(&self) -> usize {
        if self.cpu_topology.is_hybrid && self.cpu_topology.p_logical_cpus > 0 {
            self.cpu_topology.p_logical_cpus
        } else {
            self.logical_cpus
        }
    }

    pub fn effective_game_storage_kind(&self) -> StorageKind {
        if self.game_is_hdd && !self.game_storage_kind.is_hdd() {
            StorageKind::from_label_hint(true, &self.game_drive_label)
        } else if !self.game_is_hdd && self.game_storage_kind.is_hdd() {
            StorageKind::from_label_hint(false, &self.game_drive_label)
        } else {
            self.game_storage_kind
        }
    }

    /// The page file size implied by the commit limit, in MiB (0 when the
    /// commit limit is unknown).
    pub fn page_file_mb(&self) -> u64 {
        if self.commit_limit_mb == 0 {
            return 0;
        }
        self.commit_limit_mb.saturating_sub(self.total_ram_mb)
    }

    /// Whether the page file is below the 8 GB floor.
    pub fn page_file_short(&self) -> bool {
        self.commit_limit_mb != 0 && self.page_file_mb() < PAGE_FILE_MIN_MB
    }

    /// Contract-aligned page-file & commit headroom check matching `@preflight-overlay`:
    /// warns when page file < 8 GiB, or when <= 16 GiB RAM / Series X profile has commit < 24 GiB.
    pub fn page_file_small(&self, series_x: bool) -> bool {
        self.commit_limit_mb != 0
            && (self.page_file_mb() < PAGE_FILE_MIN_MB
                || ((self.total_ram_mb <= 16_896 || series_x) && self.commit_limit_mb < 24_576))
    }

    /// Returns a concise reason when the GPU driver is outdated or lacks `D3D12_OPTIONS22` byte-offset views.
    pub fn driver_outdated_reason(&self) -> Option<String> {
        evaluate_driver_outdated(
            self.vendor,
            self.device_id,
            self.driver_umd_version,
            self.d3d12_options22_byte_offset_views,
            self.on_wine,
        )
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

    /// True on discrete AMD RDNA 2 (RX 6000) GPUs matching `amdgen.rs`.
    pub fn is_rdna2(&self) -> bool {
        self.vendor == GpuVendor::Amd && matches!(self.device_id, 0x73A0..=0x73FF | 0x7420..=0x743F)
    }

    /// True on discrete AMD RDNA 4 (RX 9000) GPUs matching `amdgen.rs`.
    pub fn is_rdna4(&self) -> bool {
        self.vendor == GpuVendor::Amd && (0x7500..=0x75FF).contains(&self.device_id)
    }

    /// Human-readable AMD RDNA generation label from PCI device ID.
    pub fn amd_generation_label(&self) -> Option<&'static str> {
        amd_generation_label(self.vendor, self.device_id)
    }

    pub fn supports_dlss_fg(&self) -> bool {
        if self.vendor != GpuVendor::Nvidia {
            return false;
        }
        let u = self.gpu_name.to_ascii_uppercase();
        u.contains("RTX 40") || u.contains("RTX 50")
    }
}

/// Human-readable AMD RDNA generation label matching `crates/mivc-gpu/src/amdgen.rs`.
pub fn amd_generation_label(vendor: GpuVendor, device_id: u32) -> Option<&'static str> {
    if vendor != GpuVendor::Amd {
        return None;
    }
    match device_id {
        0x7310..=0x737F => Some("RDNA 1 (RX 5000)"),
        0x73A0..=0x73FF | 0x7420..=0x743F => Some("RDNA 2 (RX 6000)"),
        0x7440..=0x749F => Some("RDNA 3 (RX 7000)"),
        0x7500..=0x75FF => Some("RDNA 4 (RX 9000)"),
        _ => None,
    }
}

/// Evaluates driver freshness and `D3D12_OPTIONS22` support per `@preflight-overlay` contract.
pub fn evaluate_driver_outdated(
    vendor: GpuVendor,
    device_id: u32,
    umd_version: Option<u64>,
    options22_byte_offset_views: Option<bool>,
    on_wine: bool,
) -> Option<String> {
    if on_wine {
        return None;
    }
    let is_amd_rdna3_or_4 = vendor == GpuVendor::Amd && (0x7440..=0x75FF).contains(&device_id);
    if options22_byte_offset_views == Some(false)
        && (matches!(vendor, GpuVendor::Nvidia | GpuVendor::Intel) || is_amd_rdna3_or_4)
    {
        return Some("GPU driver lacks D3D12_OPTIONS22 byte-offset buffer views".into());
    }
    let umd = umd_version?;
    let a = ((umd >> 48) & 0xFFFF) as u32;
    let b = ((umd >> 32) & 0xFFFF) as u32;
    let c = ((umd >> 16) & 0xFFFF) as u32;
    let d = (umd & 0xFFFF) as u32;

    match vendor {
        GpuVendor::Nvidia => {
            let nv_ver = (c % 10) * 10_000 + d;
            if nv_ver < 570_00 || (572_00..573_00).contains(&nv_ver) {
                return Some(format!(
                    "NVIDIA driver {}.{:02} is outdated or unstable (570+ and non-572.x recommended)",
                    nv_ver / 100,
                    nv_ver % 100
                ));
            }
        }
        GpuVendor::Amd => {
            if a < 31 || (a == 32 && b == 0 && c == 21045 && d == 29003) {
                return Some(format!("AMD driver {a}.{b}.{c}.{d} is outdated or crash-prone"));
            }
        }
        _ => {}
    }
    None
}

/// Name, vendor, PCI ID, dedicated VRAM (MiB), DXR, UMD driver version, and `D3D12_OPTIONS22` support.
fn describe_adapter(adapter: &IDXGIAdapter1) -> Option<AdapterProbe> {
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
    let driver_umd_version = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
        .ok()
        .map(|v| v as u64);
    let (dxr_supported, options22_byte_offset_views) = unsafe { check_d3d12_caps(adapter, &name) };
    Some(AdapterProbe {
        name,
        vendor,
        device_id: desc.DeviceId,
        vram_mb,
        dxr_supported,
        driver_umd_version,
        options22_byte_offset_views,
    })
}

// --- GPU Tier Classification ---
/// Checks token boundary so `"RX 570"` never matches `"RX 5700 XT"`.
fn has_model_token(haystack: &str, token: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(token) {
        let abs = start + pos;
        let before_ok = abs == 0 || !haystack[..abs].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
        let after = abs + token.len();
        let after_ok = after == haystack.len() || !haystack[after..].chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = abs + token.len();
    }
    false
}

/// Classifies adapter compute tier across desktop & laptop RTX 20/30/40/50, RX 5000/6000/7000/9000, and Intel Arc A/B.
pub fn classify_gpu(name: &str, vram_mb: u64) -> GpuTier {
    let u = name.to_ascii_uppercase();
    let is_laptop = u.contains("LAPTOP") || u.contains("MOBILE") || u.contains("MAX-Q");

    // Integrated & legacy GPUs always stay Entry.
    if u.contains("GTX ")
        || u.contains("UHD GRAPHICS")
        || u.contains("IRIS")
        || u.contains("HD GRAPHICS")
        || u.contains("RADEON(TM) GRAPHICS")
        || u.contains("RADEON GRAPHICS")
        || u.contains("VEGA ")
        || has_model_token(&u, "610M")
        || has_model_token(&u, "660M")
        || has_model_token(&u, "680M")
        || has_model_token(&u, "740M")
        || has_model_token(&u, "760M")
        || has_model_token(&u, "780M")
        || has_model_token(&u, "860M")
        || has_model_token(&u, "880M")
        || has_model_token(&u, "890M")
    {
        return GpuTier::Entry;
    }

    let is_arc = u.contains("ARC");
    // Explicit Entry desktop & laptop models.
    if has_model_token(&u, "RX 470")
        || has_model_token(&u, "RX 480")
        || has_model_token(&u, "RX 570")
        || has_model_token(&u, "RX 580")
        || has_model_token(&u, "RX 590")
        || has_model_token(&u, "RX 5300")
        || has_model_token(&u, "RX 5500")
        || has_model_token(&u, "RX 5600")
        || has_model_token(&u, "RX 6300")
        || has_model_token(&u, "RX 6400")
        || has_model_token(&u, "RX 6500")
        || has_model_token(&u, "RX 7300")
        || has_model_token(&u, "RX 7400")
        || has_model_token(&u, "RX 9050")
        || has_model_token(&u, "RTX 2050")
        || (has_model_token(&u, "RTX 2060") && !u.contains("SUPER"))
        || has_model_token(&u, "RTX 3050")
        || (has_model_token(&u, "RTX 3060") && is_laptop && vram_mb <= 6_500)
        || has_model_token(&u, "RTX 4050")
        || has_model_token(&u, "RTX 5050")
        || (is_arc
            && (has_model_token(&u, "A310")
                || has_model_token(&u, "A350M")
                || has_model_token(&u, "A370M")
                || has_model_token(&u, "A380")))
        || vram_mb <= 6_500
    {
        return GpuTier::Entry;
    }

    // Mid-tier guards: keep RX 9060 XT (8/16 GB), RX 7600 XT (16 GB), RTX 4060 Ti (16 GB),
    // RTX 5060 Ti (16 GB), Intel Arc A770 (16 GB), Arc B570/B580, and 8 GB laptop 70-class cards Mid.
    if has_model_token(&u, "RX 5700")
        || has_model_token(&u, "RX 6600")
        || has_model_token(&u, "RX 6650")
        || has_model_token(&u, "RX 6700")
        || has_model_token(&u, "RX 6750")
        || has_model_token(&u, "RX 6800M")
        || has_model_token(&u, "RX 6850M")
        || has_model_token(&u, "RX 7600")
        || has_model_token(&u, "RX 7600S")
        || has_model_token(&u, "RX 7650")
        || has_model_token(&u, "RX 7700")
        || has_model_token(&u, "RX 7700S")
        || has_model_token(&u, "RX 9060")
        || has_model_token(&u, "RTX 2060")
        || has_model_token(&u, "RTX 2070")
        || (has_model_token(&u, "RTX 2080") && !u.contains("TI"))
        || has_model_token(&u, "RTX 3060")
        || has_model_token(&u, "RTX 3070")
        || (has_model_token(&u, "RTX 3080") && is_laptop && vram_mb < 14_000)
        || has_model_token(&u, "RTX 4060")
        || (has_model_token(&u, "RTX 4070") && is_laptop && vram_mb <= 9_500)
        || has_model_token(&u, "RTX 5060")
        || (has_model_token(&u, "RTX 5070") && is_laptop && !u.contains("TI") && vram_mb <= 9_500)
        || (is_arc
            && (has_model_token(&u, "A550M")
                || has_model_token(&u, "A580")
                || has_model_token(&u, "A730M")
                || has_model_token(&u, "A750")
                || has_model_token(&u, "A770")
                || has_model_token(&u, "B570")
                || has_model_token(&u, "B580")))
    {
        return GpuTier::Mid;
    }

    // High-tier desktop & high-VRAM flagship laptop GPUs.
    if has_model_token(&u, "RTX 2080 TI")
        || has_model_token(&u, "TITAN RTX")
        || has_model_token(&u, "RTX 3080")
        || has_model_token(&u, "RTX 3090")
        || has_model_token(&u, "RTX 4070")
        || has_model_token(&u, "RTX 4080")
        || has_model_token(&u, "RTX 4090")
        || has_model_token(&u, "RTX 5070")
        || has_model_token(&u, "RTX 5080")
        || has_model_token(&u, "RTX 5090")
        || has_model_token(&u, "RX 6800")
        || has_model_token(&u, "RX 6900")
        || has_model_token(&u, "RX 6950")
        || has_model_token(&u, "RX 7800")
        || has_model_token(&u, "RX 7900")
        || has_model_token(&u, "RX 9070")
        || vram_mb >= 14_000
    {
        return GpuTier::High;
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

/// Classifies storage medium into NVMe SSD, SATA SSD, 7200/5400 RPM HDD, or Unknown.
pub fn classify_storage(
    seek_penalty: Option<bool>,
    trim: Option<bool>,
    bus_type: Option<u8>,
    product_id: Option<&str>,
) -> StorageKind {
    let nvme_bus = BusTypeNvme.0 as u8;
    match drive_is_hdd(seek_penalty, trim) {
        Some(true) => classify_hdd_rpm(product_id),
        Some(false) => {
            if bus_type == Some(nvme_bus) {
                StorageKind::NvmeSsd
            } else {
                StorageKind::SataSsd
            }
        }
        None => {
            if bus_type == Some(nvme_bus) {
                StorageKind::NvmeSsd
            } else {
                StorageKind::Unknown
            }
        }
    }
}

fn classify_hdd_rpm(product_id: Option<&str>) -> StorageKind {
    let Some(id) = product_id else {
        return StorageKind::HddUnknownRpm;
    };
    let u = id.to_ascii_uppercase();
    if u.contains("5400")
        || u.contains("5900")
        || u.contains("INTELLIPOWER")
        || u.contains("WD20EZAZ")
        || u.contains("WD40EZAZ")
        || u.contains("ST2000DM005")
        || u.contains("WD10SPZX")
        || u.contains("ST1000LM")
        || u.contains("ST2000LM")
    {
        StorageKind::Hdd5400
    } else if u.contains("7200")
        || u.contains("WD10EZEX")
        || u.contains("WD20EZBX")
        || u.contains("ST1000DM010")
        || u.contains("ST2000DM008")
        || u.contains("BARRACUDA PRO")
        || u.contains("BLACK")
        || u.contains("EXOS")
        || u.contains("P300")
        || u.contains("X300")
    {
        StorageKind::Hdd7200
    } else {
        StorageKind::HddUnknownRpm
    }
}

/// Queries Win32 storage properties to distinguish NVMe SSD, SATA SSD, and 7200/5400 RPM HDDs.
pub fn detect_storage_kind(path: &str) -> (StorageKind, String) {
    if path.trim().is_empty() {
        return (StorageKind::NvmeSsd, "Not Selected".into());
    }
    let Some(letter) = drive_letter_of(path) else {
        return (StorageKind::Unknown, "Unknown (SSD assumed)".into());
    };

    let vol = format!(r"\\.\{letter}:");
    let wide: Vec<u16> = OsStr::new(&vol).encode_wide().chain(Some(0)).collect();
    let (seek_penalty, trim, bus_type, product_id) = unsafe {
        let Ok(handle) = CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        ) else {
            return (StorageKind::Unknown, format!("{letter}: Unknown (SSD assumed)"));
        };
        let seek_penalty = query_storage::<DEVICE_SEEK_PENALTY_DESCRIPTOR>(handle, StorageDeviceSeekPenaltyProperty)
            .map(|d| d.IncursSeekPenalty);
        let trim = query_storage::<DEVICE_TRIM_DESCRIPTOR>(handle, StorageDeviceTrimProperty).map(|d| d.TrimEnabled);
        let adapter_bus = query_storage::<STORAGE_ADAPTER_DESCRIPTOR>(handle, StorageAdapterProperty)
            .map(|d| d.BusType);
        let (dev_bus, product_id) = query_device_product_id(handle);
        let _ = CloseHandle(handle);
        (seek_penalty, trim, adapter_bus.or(dev_bus), product_id)
    };
    let kind = classify_storage(seek_penalty, trim, bus_type, product_id.as_deref());
    (kind, format!("{letter}: {}", kind.short_label()))
}

/// Classifies HDD vs SSD from seek penalty first, then TRIM; unknown defaults to SSD.
pub fn detect_storage_type(path: &str) -> (bool, String) {
    let (kind, label) = detect_storage_kind(path);
    (kind.is_hdd(), label)
}

/// Reads `STORAGE_DEVICE_DESCRIPTOR` bus type and product ID string from an open volume handle.
unsafe fn query_device_product_id(handle: HANDLE) -> (Option<u8>, Option<String>) {
    let mut query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut buf = [0u8; 512];
    let mut bytes_returned = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw mut query).cast()),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some(buf.as_mut_ptr().cast()),
            buf.len() as u32,
            Some(&raw mut bytes_returned),
            None,
        )
    };
    let len = bytes_returned as usize;
    if ok.is_err() || len < size_of::<STORAGE_DEVICE_DESCRIPTOR>() || len > buf.len() {
        return (None, None);
    }
    let desc = unsafe { &*(buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>()) };
    let bus = u8::try_from(desc.BusType.0).ok();
    let offset = desc.ProductIdOffset as usize;
    let product = if offset > 0 && offset < len {
        let slice = &buf[offset..len];
        let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
        let s = String::from_utf8_lossy(&slice[..end]).trim().to_string();
        (!s.is_empty()).then_some(s)
    } else {
        None
    };
    (bus, product)
}

/// Reads one storage property (`None` if driver refuses). Caller guarantees `handle` is valid.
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

fn detect_on_wine() -> bool {
    unsafe {
        let Ok(ntdll) = GetModuleHandleA(PCSTR(c"ntdll.dll".as_ptr().cast())) else {
            return false;
        };
        !ntdll.is_invalid() && GetProcAddress(ntdll, PCSTR(c"wine_get_version".as_ptr().cast())).is_some()
    }
}

/// Parses `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` (`RelationProcessorCore`) records.
pub fn parse_processor_cores_ex(bytes: &[u8]) -> Option<CpuTopology> {
    let read_u16 = |off: usize| -> Option<u16> {
        let s: [u8; 2] = bytes.get(off..off + 2)?.try_into().ok()?;
        Some(u16::from_le_bytes(s))
    };
    let read_u32 = |off: usize| -> Option<u32> {
        let s: [u8; 4] = bytes.get(off..off + 4)?.try_into().ok()?;
        Some(u32::from_le_bytes(s))
    };
    let read_u64 = |off: usize| -> Option<u64> {
        let s: [u8; 8] = bytes.get(off..off + 8)?.try_into().ok()?;
        Some(u64::from_le_bytes(s))
    };

    let mut cores: Vec<(u8, usize)> = Vec::new();
    let mut at = 0usize;
    while at + 8 <= bytes.len() {
        let rel = read_u32(at)?;
        let size = read_u32(at + 4)? as usize;
        if size < 48 || at + size > bytes.len() {
            return None;
        }
        if rel == RelationProcessorCore.0 as u32 {
            let eff = bytes[at + 9];
            let groups = read_u16(at + 30)? as usize;
            let mut threads = 0usize;
            for g in 0..groups {
                let mask_off = at + 32 + g * 16;
                if mask_off + 8 > at + size {
                    break;
                }
                threads += read_u64(mask_off)?.count_ones() as usize;
            }
            if threads > 0 {
                cores.push((eff, threads));
            }
        }
        at += size;
    }
    if cores.is_empty() {
        return None;
    }

    let physical_cores = cores.len();
    let logical_cpus: usize = cores.iter().map(|&(_, t)| t).sum();
    let max_eff = cores.iter().map(|&(e, _)| e).max().unwrap_or(0);
    let min_eff = cores.iter().map(|&(e, _)| e).min().unwrap_or(0);
    let is_hybrid = max_eff > min_eff;
    let (p_cores, p_logical_cpus, e_cores) = if is_hybrid {
        let p_c = cores.iter().filter(|&&(e, _)| e == max_eff).count();
        let p_t: usize = cores.iter().filter(|&&(e, _)| e == max_eff).map(|&(_, t)| t).sum();
        (p_c, p_t, physical_cores.saturating_sub(p_c))
    } else {
        (physical_cores, logical_cpus, 0)
    };
    Some(CpuTopology {
        physical_cores,
        logical_cpus,
        p_cores,
        p_logical_cpus,
        e_cores,
        is_hybrid,
    })
}

fn detect_cpu_topology(fallback_logical: usize) -> CpuTopology {
    let mut len = 0u32;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len);
    }
    if len == 0 {
        return CpuTopology::uniform(fallback_logical);
    }
    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            Some(buf.as_mut_ptr().cast()),
            &mut len,
        )
    };
    if ok.is_err() {
        return CpuTopology::uniform(fallback_logical);
    }
    parse_processor_cores_ex(&buf[..len as usize]).unwrap_or_else(|| CpuTopology::uniform(fallback_logical))
}

fn detect_cpu_name() -> String {
    let subkey: Vec<u16> = OsStr::new(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let val: Vec<u16> = OsStr::new("ProcessorNameString")
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut buf = [0u16; 128];
    let mut bytes = (buf.len() * size_of::<u16>()) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(val.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        return String::from_utf16_lossy(&buf[..end]).trim().to_string();
    }
    String::new()
}

unsafe fn check_d3d12_caps(adapter: &IDXGIAdapter1, name: &str) -> (bool, Option<bool>) {
    let upper = name.to_ascii_uppercase();
    let skip_dxr = upper.contains("GTX ")
        || upper.contains("RX 580")
        || upper.contains("RX 570")
        || upper.contains("RX 480");
    let mut device: Option<ID3D12Device> = None;
    let res = unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) };
    if res.is_err() {
        return (false, None);
    }
    let Some(dev) = device else {
        return (false, None);
    };
    let dxr = if skip_dxr {
        false
    } else {
        let mut opts5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
        let ok5 = unsafe {
            dev.CheckFeatureSupport(
                windows::Win32::Graphics::Direct3D12::D3D12_FEATURE_D3D12_OPTIONS5,
                (&raw mut opts5).cast(),
                size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
            )
        };
        ok5.is_ok() && opts5.RaytracingTier != D3D12_RAYTRACING_TIER_NOT_SUPPORTED
    };
    // `D3D12_FEATURE_DATA_D3D12_OPTIONS22` (`D3D12_FEATURE(65)`): second BOOL is CreateByteOffsetViewsSupported.
    let mut opts22 = [0i32; 4];
    let ok22 = unsafe {
        dev.CheckFeatureSupport(
            D3D12_FEATURE(65),
            opts22.as_mut_ptr().cast(),
            size_of_val(&opts22) as u32,
        )
    };
    let byte_offset_views = ok22.is_ok().then_some(opts22[1] != 0);
    (dxr, byte_offset_views)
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
    pub storage_kind: StorageKind,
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
        let (storage_kind, label) = detect_storage_kind(&root);
        let is_hdd = storage_kind.is_hdd();
        let (free_gb, total_gb) = drive_space_gb(&root).unwrap_or((0.0, 0.0));
        drives.push(DriveInfo { letter, is_hdd, storage_kind, label, free_gb, total_gb });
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

// --- Resource Estimator ---
/// Windows and the launcher's share of system memory, left out of the game's headroom.
pub const OS_RESERVE_MB: u64 = 2_500;

/// The game's predicted card memory, working set and loads for one settings profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResourceEstimate {
    /// Card memory the game adds over the desktop, in MiB.
    pub vram_mb: u64,
    pub vram_total_mb: u64,
    /// The runtime's working set, in MiB.
    pub ram_mb: u64,
    pub ram_total_mb: u64,
    /// Free memory the pipeline workers keep (`MIVC_PIPELINE_RAM_FLOOR_MB`), in MiB.
    pub ram_floor_mb: u64,
    pub cpu_load: f32,
    pub gpu_load: f32,
}

impl ResourceEstimate {
    pub fn vram_ratio(&self) -> f32 {
        self.vram_mb as f32 / self.vram_total_mb.max(1) as f32
    }

    /// System memory taken by the game, Windows and the pipeline floor together.
    pub fn ram_load_ratio(&self) -> f32 {
        (self.ram_mb + OS_RESERVE_MB + self.ram_floor_mb) as f32 / self.ram_total_mb.max(1) as f32
    }
}

/// The runtime's streamed-texture pool in MiB: `--stream-budget`, else `pager::auto_stream_budget`.
pub fn stream_pool_mb(stream_budget_mb: u32, vram_mb: u64, series_x: bool) -> u64 {
    if stream_budget_mb > 0 {
        return u64::from(stream_budget_mb);
    }
    let title_pool = if series_x { 4_800 } else { 3_977 };
    if vram_mb == 0 || vram_mb >= 11_500 {
        return title_pool;
    }
    let usable = vram_mb * 923 / 1000;
    let floor = (usable / 3).max(1_800.min(usable.saturating_sub(2_560)));
    usable.saturating_sub(4_096 + usable / 16).max(floor)
}

/// Kept mip cap in MiB as the runtime applies it (`mips::kept_limit`).
pub fn kept_mips_cap_mb(cfg: &crate::config::LauncherConfig, hw: &HardwareInfo) -> u64 {
    let asked = if cfg.kept_mips_mb > 0 { cfg.kept_mips_mb } else { crate::config::auto_kept_mips_mb_for(hw) };
    if asked > 0 {
        return u64::from(asked);
    }
    if hw.vram_mb == 0 {
        return 0;
    }
    let target = hw.vram_mb * 923 / 1000 * 15 / 16;
    if cfg.dstorage_hdd_io { (target / 7).clamp(384, 1_536) } else { (target / 14).clamp(192, 768) }
}

/// Predicts the game's footprint from the settings, per component.
/// Constants are fit to the v1.1.9 bench run (F:/ggs/capt/v119_bench); preset runs refit them.
pub fn estimate_resources(cfg: &crate::config::LauncherConfig, hw: &HardwareInfo) -> ResourceEstimate {
    use crate::config::{FrameGenChoice, TriState, UpscaleQuality, UpscalerChoice};
    let series_x = cfg.effective_console_series_x();
    let upscaled = cfg.upscaler != UpscalerChoice::Native;
    let scale = match cfg.upscale_quality {
        _ if !upscaled => 1.0_f32,
        UpscaleQuality::DlaaNative => 1.0,
        UpscaleQuality::Quality => 0.667,
        UpscaleQuality::Balanced => 0.58,
        UpscaleQuality::Performance => 0.5,
    };
    let out_mpx = (cfg.resolution.width as f32 * cfg.resolution.height as f32 / 1.0e6).clamp(0.3, 8.3);
    let render_mpx = out_mpx * scale * scale;
    let fg_mult = if cfg.frame_gen == FrameGenChoice::Off { 1 } else { cfg.frame_gen_multiplier.clamp(2, 8) };
    let fg_on = fg_mult > 1;
    let rr = upscaled && cfg.dlss_ray_reconstruction;
    let nr = upscaled && cfg.dlss_neural_rendering;
    let nr_scale = cfg.dlss_neural_rendering_scale.clamp(25, 100) as f32 / 100.0;
    let nr_intensity = cfg.dlss_neural_rendering_intensity.clamp(25, 100) as f32 / 100.0;
    let warp = cfg.reflex_frame_warp == TriState::On;
    let warp_reach = if cfg.frame_warp_reach == 0 { 1.5_f32 } else { (cfg.frame_warp_reach as f32 / 10.0).clamp(1.0, 4.0) };
    let sm86_fg = fg_on && cfg.dlssg_sm86_enabled && hw.is_rtx_20_30();
    let sm86_sr = upscaled && cfg.dlssg_sm86_sr != "off" && hw.is_rtx_20_30() && cfg.upscaler == UpscalerChoice::NvidiaDlss;
    let sm86_sr_speedup = if !sm86_sr { 1.0 } else if cfg.dlssg_sm86_sr == "perf" { 0.86 } else { 0.92 };
    let dof = cfg.postfx_depth_of_field != TriState::Off;
    let q = |v: u8, t: [f32; 4]| t[usize::from(v.min(3))];

    // Textures: what the detail level asks for, held to the streamed pool.
    let tex_demand = match crate::config::texture_detail_levels(cfg.texture_max_dim) {
        0 => 5_600.0,
        1 => 3_400.0,
        _ => 1_700.0,
    } * (0.45 + 0.55 * cfg.lod_scale.clamp(0.3, 1.5));
    let pool = stream_pool_mb(cfg.stream_budget_mb, hw.vram_mb, series_x) as f32;
    let world = cfg.lod_scale * 220.0
        + cfg.draw_scale * 110.0
        + cfg.crowd_density * 150.0
        + cfg.traffic_density * 155.0
        + cfg.grass_lod * 110.0;
    let vram = if series_x { 1_150.0 } else { 850.0 }
        + render_mpx * 260.0
        + out_mpx * 120.0
        + if upscaled { out_mpx * 60.0 } else { 0.0 }
        + if fg_on { out_mpx * (170.0 + 75.0 * (fg_mult - 2) as f32) } else { 0.0 }
        + if sm86_fg { 45.0 * (fg_mult - 1) as f32 } else { 0.0 }
        + if rr { 150.0 + out_mpx * 90.0 } else { 0.0 }
        + if nr { 300.0 + out_mpx * nr_scale * (160.0 + 40.0 * nr_intensity) } else { 0.0 }
        + if warp { 60.0 + out_mpx * (28.0 + 8.0 * warp_reach) } else { 0.0 }
        + if dof { render_mpx * 16.0 } else { 0.0 }
        + q(cfg.shadow_quality, [120.0, 260.0, 480.0, 800.0])
        + q(cfg.reflection_quality, [60.0, 150.0, 300.0, 520.0])
        + q(cfg.water_quality, [40.0, 120.0, 200.0, 200.0])
        + if cfg.ray_tracing { 900.0 + render_mpx * 120.0 } else { 0.0 }
        + tex_demand.min(pool)
        + kept_mips_cap_mb(cfg, hw) as f32
        + world;

    let keep_pipelines = match cfg.keep_drawn_pipelines {
        TriState::On => true,
        TriState::Off => false,
        TriState::Auto => !hw.is_16gb_or_less(),
    };
    let ram = if series_x { 3_400.0 } else { 3_000.0 }
        + if cfg.dstorage_hdd_io { cfg.hdd_cache_mb.clamp(512, 8_192) as f32 } else { 512.0 }
        + cfg.dstorage_staging_mb as f32
        + 250.0
        + if keep_pipelines { 900.0 } else { 350.0 }
        + cfg.pipeline_workers.max(2) as f32 * 120.0
        + cfg.dstorage_workers.clamp(0, 8) as f32 * 24.0
        + pool * 0.15
        + (cfg.crowd_density + cfg.traffic_density) * 150.0
        + if cfg.ray_tracing { 400.0 } else { 0.0 }
        + if fg_on { 80.0 } else { 0.0 }
        + if nr { 140.0 } else { 0.0 };
    let ram_floor_mb = if cfg.pipeline_ram_floor_mb > 0 {
        u64::from(cfg.pipeline_ram_floor_mb.min(8_192))
    } else if hw.is_16gb_or_less() {
        1_024
    } else {
        0
    };

    let vram_total_mb = hw.vram_mb.max(2_048);
    let vram_ratio = vram / vram_total_mb as f32;
    let threads = (hw.effective_frame_threads() as f32).clamp(4.0, 24.0);
    let thin_extra = if cfg.thin_threads >= 6 { 0.025 * (cfg.thin_threads.min(8) - 5) as f32 } else { 0.0 };
    let cull_relief = ((cfg.small_cull_threshold - 1.0) * 0.055).clamp(-0.04, 0.14);
    let cpu = (0.15
        + cfg.crowd_density * 0.22
        + cfg.traffic_density * 0.22
        + cfg.lod_scale * 0.095
        + cfg.draw_scale * 0.095
        + cfg.grass_lod * 0.075
        + f32::from(cfg.shadow_quality) * 0.03
        + if cfg.ray_tracing { 0.12 } else { 0.0 }
        + if fg_on { 0.018 * (fg_mult - 1) as f32 } else { 0.0 }
        + if nr { 0.03 } else { 0.0 }
        + if warp { 0.03 + 0.005 * warp_reach } else { 0.0 }
        + if cfg.dstorage_hdd_io { 0.025 } else { 0.0 }
        + thin_extra
        - cull_relief)
        * if cfg.cpu_draw_boost { 0.78 } else { 1.0 }
        * (12.0 / threads).clamp(0.55, 1.35)
        + (vram_ratio - 0.80).max(0.0) * 0.35;
    let gpu_power = match hw.gpu_tier {
        GpuTier::Entry => 1.32,
        GpuTier::Mid => 1.0,
        GpuTier::High => 0.72,
    };
    let gpu = (0.15
        + (render_mpx / 2.0736).clamp(0.18, 3.6) * 0.26 * sm86_sr_speedup
        + f32::from(cfg.shadow_quality) * 0.055
        + f32::from(cfg.reflection_quality) * 0.06
        + if cfg.water_quality > 0 { 0.05 } else { 0.0 }
        + if cfg.ray_tracing { 0.24 } else { 0.0 }
        + if cfg.anisotropic >= 8 { 0.02 } else { 0.0 }
        + if fg_on { 0.06 + 0.03 * (fg_mult - 2) as f32 + if sm86_fg { 0.02 } else { 0.0 } } else { 0.0 }
        + if rr { 0.08 } else { 0.0 }
        + if nr { 0.25 * nr_scale * nr_scale * (0.65 + 0.35 * nr_intensity) } else { 0.0 }
        + if warp { 0.035 + 0.006 * warp_reach } else { 0.0 }
        + if dof { 0.02 } else { 0.0 })
        * gpu_power
        + (vram_ratio - 0.75).max(0.0) * 0.75;

    ResourceEstimate {
        vram_mb: vram.max(1_024.0).round() as u64,
        vram_total_mb,
        ram_mb: ram.round() as u64,
        ram_total_mb: hw.total_ram_mb.max(4_096),
        ram_floor_mb,
        cpu_load: cpu.clamp(0.08, 1.0),
        gpu_load: gpu.clamp(0.08, 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The v1.1.9 run (v119_bench/miamivice-1797339230.log): its 12 env values, the 48-option ini line,
    /// and the runtime's own lines for workers (83), RAM floor (84), keep-drawn (82) and kept mips (195).
    fn v119_profile() -> (crate::config::LauncherConfig, HardwareInfo) {
        use crate::config::{DisplayResolution, FrameGenChoice, HardwarePreset, LauncherConfig, TriState, UpscaleQuality, UpscalerChoice};
        let hw = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3080".into(),
            vram_mb: 10_051,
            total_ram_mb: 16_295,
            gpu_tier: GpuTier::High,
            game_is_hdd: true,
            game_storage_kind: StorageKind::Hdd7200,
            ..HardwareInfo::default()
        };
        let cfg = LauncherConfig {
            preset: HardwarePreset::XboxSeriesS,
            resolution: DisplayResolution::new(1920, 1080),
            upscaler: UpscalerChoice::NvidiaDlss,
            upscale_quality: UpscaleQuality::Quality,
            frame_gen: FrameGenChoice::DlssFg,
            frame_gen_multiplier: 2,
            postfx_depth_of_field: TriState::Auto,
            texture_max_dim: 2048,
            stream_budget_mb: 0,
            kept_mips_mb: 256,
            dstorage_hdd_io: true,
            hdd_cache_mb: 1536,
            dstorage_staging_mb: 192,
            pipeline_workers: 3,
            pipeline_ram_floor_mb: 1_024,
            keep_drawn_pipelines: TriState::On,
            small_cull_threshold: 2.0,
            shadow_quality: 1,
            reflection_quality: 2,
            water_quality: 1,
            ray_tracing: false,
            lod_scale: 0.5,
            draw_scale: 0.45,
            crowd_density: 0.35,
            traffic_density: 0.35,
            grass_lod: 0.25,
            ..LauncherConfig::default()
        };
        (cfg, hw)
    }

    #[test]
    fn estimator_lands_within_ten_percent_of_the_v119_measurement() {
        let (cfg, hw) = v119_profile();
        let e = estimate_resources(&cfg, &hw);
        // Measured: 6111-6122 MiB on the card less a 716 MiB desktop; 6.2-7.1 GB working set.
        assert!((e.vram_mb as f32 / 5_400.0 - 1.0).abs() <= 0.10, "{e:?}");
        assert!((e.ram_mb as f32 / 6_600.0 - 1.0).abs() <= 0.10, "{e:?}");
        assert_eq!(stream_pool_mb(0, 10_051, false), 4_602);
    }

    #[test]
    fn estimator_tracks_every_memory_setting() {
        use crate::config::{LauncherConfig, TriState};
        let (base, hw) = v119_profile();
        let e0 = estimate_resources(&base, &hw);
        let with_cfg = |f: &dyn Fn(&mut LauncherConfig)| {
            let mut c = base.clone();
            f(&mut c);
            estimate_resources(&c, &hw)
        };
        let fg3 = with_cfg(&|c: &mut LauncherConfig| c.frame_gen_multiplier = 3);
        let fg4 = with_cfg(&|c: &mut LauncherConfig| c.frame_gen_multiplier = 4);
        assert!(e0.vram_mb < fg3.vram_mb && fg3.vram_mb < fg4.vram_mb);
        let more_vram: [(&str, &dyn Fn(&mut LauncherConfig)); 7] = [
            ("rr", &|c: &mut LauncherConfig| c.dlss_ray_reconstruction = true),
            ("nr", &|c: &mut LauncherConfig| c.dlss_neural_rendering = true),
            ("warp", &|c: &mut LauncherConfig| c.reflex_frame_warp = TriState::On),
            ("rt", &|c: &mut LauncherConfig| c.ray_tracing = true),
            ("kept", &|c: &mut LauncherConfig| c.kept_mips_mb = 768),
            ("textures", &|c: &mut LauncherConfig| c.texture_max_dim = 0),
            ("dlaa", &|c: &mut LauncherConfig| c.upscale_quality = crate::config::UpscaleQuality::DlaaNative),
        ];
        for (name, f) in more_vram {
            assert!(with_cfg(f).vram_mb > e0.vram_mb, "{name}");
        }
        // Texture choices move the estimate exactly as far as they change what the runtime streams.
        for vram in [10_051u64, 16_376] {
            let h = HardwareInfo { vram_mb: vram, ..hw.clone() };
            let tex = |dim: u32| {
                let mut c = base.clone();
                c.texture_max_dim = dim;
                (crate::config::texture_detail_levels(dim), estimate_resources(&c, &h).vram_mb)
            };
            let mut seen: Vec<(u8, u64)> = [1024u32, 2048, 4096, 0].into_iter().map(tex).collect();
            seen.sort();
            for w in seen.windows(2) {
                assert!(if w[0].0 == w[1].0 { w[0].1 == w[1].1 } else { w[0].1 > w[1].1 }, "{vram}: {seen:?}");
            }
        }
        assert!(with_cfg(&|c: &mut LauncherConfig| c.postfx_depth_of_field = TriState::Off).vram_mb < e0.vram_mb);
        assert!(with_cfg(&|c: &mut LauncherConfig| c.stream_budget_mb = 1_600).vram_mb < e0.vram_mb);
        let more_ram: [(&str, &dyn Fn(&mut LauncherConfig)); 3] = [
            ("hdd cache", &|c: &mut LauncherConfig| c.hdd_cache_mb = 2_560),
            ("stream budget", &|c: &mut LauncherConfig| c.stream_budget_mb = 6_000),
            ("staging", &|c: &mut LauncherConfig| c.dstorage_staging_mb = 512),
        ];
        for (name, f) in more_ram {
            assert!(with_cfg(f).ram_mb > e0.ram_mb, "{name}");
        }
        // v1.1.9 kept drawn pipelines resident (log line 82), so turning it off is the saving.
        assert!(with_cfg(&|c: &mut LauncherConfig| c.keep_drawn_pipelines = TriState::Off).ram_mb < e0.ram_mb);
        assert!(with_cfg(&|c: &mut LauncherConfig| c.pipeline_ram_floor_mb = 2_048).ram_load_ratio() > e0.ram_load_ratio());
    }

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
        // NVIDIA RTX 20/30/40/50 desktop & laptop
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 2060", 6_144), GpuTier::Entry);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 2060 SUPER", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 2080 Ti", 11_264), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3050", 8_192), GpuTier::Entry);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3060 Laptop GPU", 6_144), GpuTier::Entry);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3060", 12_288), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3070", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3080", 10_051), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 3080 Laptop GPU", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4050 Laptop GPU", 6_144), GpuTier::Entry);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4060 Ti", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4070 Laptop GPU", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4070 SUPER", 12_288), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4080 Laptop GPU", 12_288), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 4090", 24_564), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5050", 8_192), GpuTier::Entry);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5060 Ti", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5070 Laptop GPU", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5070", 12_288), GpuTier::High);
        assert_eq!(classify_gpu("NVIDIA GeForce RTX 5090", 32_607), GpuTier::High);

        // AMD RX 5000/6000/7000/9000 (including RX 5700 non-collision & RX 9060 XT 16 GB guard)
        assert_eq!(classify_gpu("AMD Radeon RX 5500 XT", 8_192), GpuTier::Entry);
        assert_eq!(classify_gpu("AMD Radeon RX 5700 XT", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 6500 XT", 4_096), GpuTier::Entry);
        assert_eq!(classify_gpu("AMD Radeon RX 6700 XT", 12_272), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 6950 XT", 16_384), GpuTier::High);
        assert_eq!(classify_gpu("AMD Radeon RX 7600 XT", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 7800 XT", 16_384), GpuTier::High);
        assert_eq!(classify_gpu("AMD Radeon RX 9060 XT", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 9060 XT", 8_192), GpuTier::Mid);
        assert_eq!(classify_gpu("AMD Radeon RX 9070 XT", 16_384), GpuTier::High);

        // Intel Arc A/B series
        assert_eq!(classify_gpu("Intel(R) Arc(TM) A380 Graphics", 6_144), GpuTier::Entry);
        assert_eq!(classify_gpu("Intel(R) Arc(TM) A770 Graphics", 16_384), GpuTier::Mid);
        assert_eq!(classify_gpu("Intel(R) Arc(TM) B570 Graphics", 10_240), GpuTier::Mid);
        assert_eq!(classify_gpu("Intel(R) Arc(TM) B580 Graphics", 12_288), GpuTier::Mid);
    }

    #[test]
    fn classify_storage_distinguishes_nvme_sata_and_hdd_rpms() {
        let nvme = BusTypeNvme.0 as u8;
        assert_eq!(classify_storage(Some(false), Some(true), Some(nvme), Some("Samsung SSD 990 PRO")), StorageKind::NvmeSsd);
        assert_eq!(classify_storage(Some(false), Some(true), Some(11), Some("Samsung SSD 870 EVO")), StorageKind::SataSsd);
        assert_eq!(classify_storage(Some(true), Some(false), Some(11), Some("WDC WD10EZEX-08WN4A0")), StorageKind::Hdd7200);
        assert_eq!(classify_storage(Some(true), Some(false), Some(11), Some("WDC WD20EZAZ-00GGJB0")), StorageKind::Hdd5400);
        assert_eq!(classify_storage(Some(true), Some(false), Some(11), Some("Generic Disk")), StorageKind::HddUnknownRpm);
        assert_eq!(classify_storage(None, None, Some(11), None), StorageKind::Unknown);
    }

    #[test]
    fn evaluate_driver_outdated_matches_preflight_contract() {
        let v = |a: u64, b: u64, c: u64, d: u64| (a << 48 | b << 32 | c << 16 | d) as u64;
        // NVIDIA < 570.00 or 572.x
        assert!(evaluate_driver_outdated(GpuVendor::Nvidia, 0x2206, Some(v(32, 0, 15, 6636)), Some(true), false).is_some());
        assert!(evaluate_driver_outdated(GpuVendor::Nvidia, 0x2206, Some(v(32, 0, 15, 7283)), Some(true), false).is_some());
        assert!(evaluate_driver_outdated(GpuVendor::Nvidia, 0x2206, Some(v(32, 0, 15, 7602)), Some(true), false).is_none());
        assert!(evaluate_driver_outdated(GpuVendor::Nvidia, 0x2206, Some(v(32, 0, 15, 7602)), Some(false), false).is_some());
        // AMD RDNA 4 missing OPTIONS22 or crash-prone UMD
        assert!(evaluate_driver_outdated(GpuVendor::Amd, 0x7550, Some(v(32, 0, 23033, 1002)), Some(false), false).is_some());
        assert!(evaluate_driver_outdated(GpuVendor::Amd, 0x7550, Some(v(32, 0, 21045, 29003)), Some(true), false).is_some());
        assert!(evaluate_driver_outdated(GpuVendor::Amd, 0x7550, Some(v(32, 0, 32029, 2010)), Some(true), false).is_none());
        // Wine never triggers native Windows driver warning
        assert!(evaluate_driver_outdated(GpuVendor::Nvidia, 0x2206, Some(v(32, 0, 15, 6636)), Some(false), true).is_none());
    }

    #[test]
    fn parse_processor_cores_ex_distinguishes_hybrid_and_uniform_topologies() {
        let mut buf = Vec::new();
        let push_core = |out: &mut Vec<u8>, eff: u8, mask: u64| {
            let mut rec = [0u8; 48];
            rec[0..4].copy_from_slice(&(RelationProcessorCore.0 as u32).to_le_bytes());
            rec[4..8].copy_from_slice(&48u32.to_le_bytes());
            rec[9] = eff;
            rec[30..32].copy_from_slice(&1u16.to_le_bytes());
            rec[32..40].copy_from_slice(&mask.to_le_bytes());
            out.extend_from_slice(&rec);
        };
        // 4 P-cores (2T each, eff=1) + 4 E-cores (1T each, eff=0) => 12T total, 8 P-threads
        for i in 0..4u32 {
            push_core(&mut buf, 1, 0b11u64 << (i * 2));
        }
        for i in 8..12u32 {
            push_core(&mut buf, 0, 1u64 << i);
        }
        let hybrid = parse_processor_cores_ex(&buf).expect("hybrid topology");
        assert!(hybrid.is_hybrid);
        assert_eq!(hybrid.physical_cores, 8);
        assert_eq!(hybrid.logical_cpus, 12);
        assert_eq!(hybrid.p_cores, 4);
        assert_eq!(hybrid.p_logical_cpus, 8);
        assert_eq!(hybrid.e_cores, 4);
        assert_eq!(hybrid.summary_label(), "4P+4E (12T)");
        assert_eq!(classify_cpu_topology(hybrid, true, "13th Gen Intel Core i5-13420H"), CpuTier::Budget4C8T);

        // Uniform 6C/12T Ryzen 5 3600X (all eff=0)
        buf.clear();
        for i in 0..6u32 {
            push_core(&mut buf, 0, 0b11u64 << (i * 2));
        }
        let uniform = parse_processor_cores_ex(&buf).expect("uniform topology");
        assert!(!uniform.is_hybrid);
        assert_eq!(uniform.physical_cores, 6);
        assert_eq!(uniform.logical_cpus, 12);
        assert_eq!(uniform.p_cores, 6);
        assert_eq!(uniform.e_cores, 0);
        assert_eq!(uniform.summary_label(), "6C/12T");
        assert_eq!(classify_cpu_topology(uniform, true, "AMD Ryzen 5 3600X"), CpuTier::Mid6C12T);
    }
}
