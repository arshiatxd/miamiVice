// --- Pinned Upscaler, Latency & Input SDK Catalog + Update Notifier ---
use std::collections::BTreeMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::config::LauncherConfig;
use crate::download::{Job, Stage};
use crate::modmanifest::sha256_file;
use crate::runner::{ActiveTask, WorkerState};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkSection {
    Core,
    Optional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkStatus {
    Verified,
    NotInstalled,
    UpdateAvailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdkIntegrity {
    VerifiedPinned,
    VerifiedManifest,
    ModifiedOnDisk,
    Partial,
    NotInstalled,
}

#[derive(Clone, Debug)]
pub struct PinnedFile {
    pub archive_entry: &'static str,
    pub target_name: &'static str,
    pub sha256: &'static str,
    pub url: Option<&'static str>,
}

#[derive(Clone, Debug)]
pub struct SdkSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub version: &'static str,
    pub tag_suffix: &'static str,
    pub summary: &'static str,
    pub experimental: bool,
    pub section: SdkSection,
    pub subdir: &'static str,
    pub repo: &'static str,
    pub release_tag: &'static str,
    pub archive_url: Option<&'static str>,
    pub archive_sha256: Option<&'static str>,
    pub files: &'static [PinnedFile],
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct InstalledSdkRecord {
    pub version: String,
    pub release_tag: String,
    #[serde(default)]
    pub installed_at_secs: u64,
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedDownload {
    pub version: String,
    pub release_tag: String,
    pub archive_url: Option<String>,
    pub archive_sha256: Option<String>,
    pub file_urls: Vec<(String, String)>,
}

#[derive(Clone, Debug)]
pub struct SdkInspection {
    pub status: SdkStatus,
    pub integrity: SdkIntegrity,
    pub missing: Vec<String>,
    pub mismatched: Vec<String>,
    pub installed_bytes: u64,
    pub installed_version: Option<String>,
    pub installed_tag: Option<String>,
    pub detected_pe_version: Option<String>,
    pub present_files: usize,
    pub total_files: usize,
    pub last_modified_secs: Option<u64>,
    pub file_hashes: BTreeMap<String, String>,
    pub folder: PathBuf,
}

#[derive(Clone, Debug)]
pub struct SdkUpdateNotice {
    pub id: String,
    pub name: String,
    pub installed_ver: String,
    pub latest_ver: String,
    pub can_auto_update: bool,
    pub release_url: String,
    pub resolved: Option<ResolvedDownload>,
}

#[derive(Clone, Debug, Default)]
pub struct SdkUpdateState {
    pub checking: bool,
    pub checked_once: bool,
    pub last_checked_at: Option<Instant>,
    pub notices: Vec<SdkUpdateNotice>,
    pub error: Option<String>,
}

const DLSS_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "",
    target_name: "nvngx_dlss.dll",
    sha256: "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
    url: Some("https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlss.dll"),
}];

const DLSS_RR_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "",
    target_name: "nvngx_dlssd.dll",
    sha256: "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
    url: Some("https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel/nvngx_dlssd.dll"),
}];

const LATEWARP_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "",
    target_name: "nvngx_latewarp.dll",
    sha256: "4cd075c1602458f731480db39c8c84965fb15c36e77c5ecc3304a6c199a893d2",
    url: Some("https://github.com/skuza-oss/vodka-runtimes/releases/download/latewarp-310.7/nvngx_latewarp.dll"),
}];

const STREAMLINE_FILES: [PinnedFile; 6] = [
    PinnedFile {
        archive_entry: "bin/x64/sl.interposer.dll",
        target_name: "sl.interposer.dll",
        sha256: "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
        url: None,
    },
    PinnedFile {
        archive_entry: "bin/x64/sl.common.dll",
        target_name: "sl.common.dll",
        sha256: "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
        url: None,
    },
    PinnedFile {
        archive_entry: "bin/x64/sl.dlss_g.dll",
        target_name: "sl.dlss_g.dll",
        sha256: "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
        url: None,
    },
    PinnedFile {
        archive_entry: "bin/x64/sl.reflex.dll",
        target_name: "sl.reflex.dll",
        sha256: "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
        url: None,
    },
    PinnedFile {
        archive_entry: "bin/x64/sl.pcl.dll",
        target_name: "sl.pcl.dll",
        sha256: "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
        url: None,
    },
    PinnedFile {
        archive_entry: "bin/x64/nvngx_dlssg.dll",
        target_name: "nvngx_dlssg.dll",
        sha256: "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
        url: None,
    },
];

const MFG_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "MFGUnlocker.dll",
    target_name: "MFGUnlocker.dll",
    sha256: "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
    url: None,
}];

const DLSS_NR_SIGNED_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "OptiScaler/streamline/nvngx_dlssnr.dll",
    target_name: "nvngx_dlssnr.dll",
    sha256: "2bc19bc09a7b89dd44f73e2ac0108fcc586e2154bdd0830f242f4f040e28789f",
    url: None,
}];

const DLSS_NR_COMPAT_FILES: [PinnedFile; 1] = [PinnedFile {
    archive_entry: "nvngx_dlssnr.dll",
    target_name: "nvngx_dlssnr.dll",
    sha256: "cdfa6c1ec784867182164c7836f324f087b5c9f374d0c9fe46f54999feabf3ed",
    url: None,
}];

const FSR_FILES: [PinnedFile; 3] = [
    PinnedFile {
        archive_entry: "",
        target_name: "amd_fidelityfx_loader_dx12.dll",
        sha256: "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
        url: Some("https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_loader_dx12.dll"),
    },
    PinnedFile {
        archive_entry: "",
        target_name: "amd_fidelityfx_upscaler_dx12.dll",
        sha256: "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
        url: Some("https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_upscaler_dx12.dll"),
    },
    PinnedFile {
        archive_entry: "",
        target_name: "amd_fidelityfx_framegeneration_dx12.dll",
        sha256: "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
        url: Some("https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin/amd_fidelityfx_framegeneration_dx12.dll"),
    },
];

const SDL3_FILES: [PinnedFile; 2] = [
    PinnedFile {
        archive_entry: "SDL3.dll",
        target_name: "SDL3.dll",
        sha256: "66844f10251cc1c10619ed5d8e4e3224f564900ee6d69ba87d63de782addae40",
        url: None,
    },
    PinnedFile {
        archive_entry: "LICENSE.txt",
        target_name: "sdl3-license.txt",
        sha256: "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
        url: None,
    },
];

pub const CATALOG: [SdkSpec; 11] = [
    SdkSpec {
        id: "dlss",
        name: "NVIDIA DLSS",
        version: "310.9.16",
        tag_suffix: "",
        summary: "DLSS upscaling for GeForce RTX.",
        experimental: false,
        section: SdkSection::Core,
        subdir: "dlss",
        repo: "NVIDIA/DLSS",
        release_tag: "v310.9.16",
        archive_url: None,
        archive_sha256: None,
        files: &DLSS_FILES,
    },
    SdkSpec {
        id: "dlss-rr",
        name: "NVIDIA DLSS Ray Reconstruction",
        version: "310.9.16",
        tag_suffix: "",
        summary: "Optional runtime DLL (prepared for upcoming runtime integration).",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "dlss",
        repo: "NVIDIA/DLSS",
        release_tag: "v310.9.16",
        archive_url: None,
        archive_sha256: None,
        files: &DLSS_RR_FILES,
    },
    SdkSpec {
        id: "dlss-latewarp",
        name: "NVIDIA Reflex 2 Frame Warp",
        version: "310.7",
        tag_suffix: "",
        summary: "Optional runtime DLL (prepared for upcoming runtime integration).",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "dlss",
        repo: "skuza-oss/vodka-runtimes",
        release_tag: "latewarp-310.7",
        archive_url: None,
        archive_sha256: None,
        files: &LATEWARP_FILES,
    },
    SdkSpec {
        id: "streamline",
        name: "NVIDIA Streamline",
        version: "2.14.16",
        tag_suffix: "",
        summary: "DLSS frame generation and NVIDIA Reflex.",
        experimental: false,
        section: SdkSection::Core,
        subdir: "streamline",
        repo: "NVIDIA-RTX/Streamline",
        release_tag: "v2.14.16",
        archive_url: Some("https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip"),
        archive_sha256: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
        files: &STREAMLINE_FILES,
    },
    SdkSpec {
        id: "mfg",
        name: "Universal MFG-Unlocker",
        version: "1.7.3",
        tag_suffix: "",
        summary: "Enables DLSS frame generation on RTX 20, 30 and 40 series cards.",
        experimental: false,
        section: SdkSection::Core,
        subdir: "mfg",
        repo: "dashdogy/MFG-Unlocker",
        release_tag: "v1.7.3",
        archive_url: Some("https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip"),
        archive_sha256: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        files: &MFG_FILES,
    },
    SdkSpec {
        id: "dlss-nr",
        name: "DLSS 5 Neural Rendering",
        version: "NR-v0.10.11",
        tag_suffix: "(RTX 50, NVIDIA-signed)",
        summary: "Optional experimental DLL isolated in dlss-nr\\ (prepared for upcoming integration).",
        experimental: true,
        section: SdkSection::Optional,
        subdir: "dlss-nr",
        repo: "ShyVortex/dlss-unlocked",
        release_tag: "NR-v0.10.11",
        archive_url: Some("https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip"),
        archive_sha256: Some("ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4"),
        files: &DLSS_NR_SIGNED_FILES,
    },
    SdkSpec {
        id: "dlss-nr-compat",
        name: "DLSS 5 Neural Rendering",
        version: "NR-v0.10.11",
        tag_suffix: "(RTX 20/30/40, unsigned openNR)",
        summary: "Experimental · Unsigned openNR kept separate in dlss-nr-compat\\.",
        experimental: true,
        section: SdkSection::Optional,
        subdir: "dlss-nr-compat",
        repo: "ShyVortex/dlss-unlocked",
        release_tag: "NR-v0.10.11",
        archive_url: Some("https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip"),
        archive_sha256: Some("ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4"),
        files: &DLSS_NR_COMPAT_FILES,
    },
    SdkSpec {
        id: "dlss-int8",
        name: "DLSS INT8 Accelerator",
        version: crate::sm86::RELEASE,
        tag_suffix: "",
        summary: "Speeds up DLSS on RTX 20 and 30 series cards.",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "mfg/dlssg_sm86",
        repo: "sdli1995/dlssg_for_sm86",
        release_tag: crate::sm86::RELEASE,
        archive_url: None,
        archive_sha256: None,
        files: &[],
    },
    SdkSpec {
        id: "fsr",
        name: "AMD FidelityFX",
        version: "2.4.0",
        tag_suffix: "",
        summary: "FSR upscaling and 2x frame generation.",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "fsr",
        repo: "GPUOpen-LibrariesAndSDKs/FidelityFX-SDK",
        release_tag: "v2.4.0",
        archive_url: None,
        archive_sha256: None,
        files: &FSR_FILES,
    },
    SdkSpec {
        id: "xess",
        name: "Intel XeSS",
        version: crate::xess::RELEASE,
        tag_suffix: "",
        summary: "XeSS upscaling and frame generation.",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "xess",
        repo: "intel/xess",
        release_tag: "v3.0.2",
        archive_url: None,
        archive_sha256: None,
        files: &[],
    },
    SdkSpec {
        id: "sdl3",
        name: "SDL3",
        version: "3.4.20",
        tag_suffix: "",
        summary: "PlayStation DualSense/DualShock 4 HID, haptics, adaptive triggers & light bar.",
        experimental: false,
        section: SdkSection::Optional,
        subdir: "",
        repo: "libsdl-org/SDL",
        release_tag: "release-3.4.20",
        archive_url: Some("https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip"),
        archive_sha256: Some("368bed8b24e44ad9ea372990814f2343fcfb9e468abb7f8f4a3bc146c7304752"),
        files: &SDL3_FILES,
    },
];

pub fn find_spec(id: &str) -> Option<&'static SdkSpec> {
    CATALOG.iter().find(|s| s.id == id)
}

pub fn sdk_folder(spec: &SdkSpec, runtime_dir: &str) -> PathBuf {
    let rt = Path::new(runtime_dir);
    if spec.subdir.is_empty() { rt.to_path_buf() } else { rt.join(spec.subdir) }
}

fn legacy_dlss_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("nvidia-sdk").join("Streamline").join("bin").join("x64")
}

fn legacy_fsr_dir(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("amd-sdk").join("FidelityFX").join("bin")
}

fn quiet(cmd: &mut Command) -> &mut Command {
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

struct SdkInspectSnapshot {
    runtime_dir: String,
    updated_at: Instant,
    invalidated: bool,
    map: BTreeMap<&'static str, SdkInspection>,
}

static SDK_INSPECT_CACHE: Mutex<Option<SdkInspectSnapshot>> = Mutex::new(None);
static SDK_INSPECT_REFRESHING: AtomicBool = AtomicBool::new(false);

fn primary_pe_file(spec: &SdkSpec) -> Option<&'static str> {
    match spec.id {
        "dlss" => Some("nvngx_dlss.dll"),
        "dlss-rr" => Some("nvngx_dlssd.dll"),
        "dlss-latewarp" => Some("nvngx_latewarp.dll"),
        "streamline" => Some("sl.interposer.dll"),
        "mfg" => Some("MFGUnlocker.dll"),
        "dlss-nr" | "dlss-nr-compat" => Some("nvngx_dlssnr.dll"),
        "fsr" => Some("amd_fidelityfx_upscaler_dx12.dll"),
        "xess" => Some("libxess.dll"),
        "sdl3" => Some("SDL3.dll"),
        "dlss-int8" => Some("dlssg_sm86/runtime/nvngx_dlssg.dll"),
        _ => None,
    }
}

fn pe_matches_release(spec_id: &str) -> bool {
    matches!(spec_id, "dlss" | "dlss-rr" | "dlss-latewarp" | "streamline" | "mfg" | "sdl3")
}

fn tag_for_pe_version(spec_id: &str, ver: &str) -> String {
    match spec_id {
        "sdl3" => format!("release-{ver}"),
        "dlss-latewarp" => format!("latewarp-{ver}"),
        _ => format!("v{ver}"),
    }
}

fn mtime_secs(meta: &std::fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

/// Invalidates the UI SDK inspection cache and file hash/PE caches so fresh files re-verify.
pub fn invalidate_inspection_cache() {
    crate::file_track::clear_caches();
    if let Some(snap) = SDK_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        snap.invalidated = true;
    }
}

fn manifest_path(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("miamivice_sdk_versions.json")
}

fn load_manifest(runtime_dir: &str) -> BTreeMap<String, InstalledSdkRecord> {
    std::fs::read_to_string(manifest_path(runtime_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_manifest_record(runtime_dir: &str, id: &str, rec: InstalledSdkRecord) {
    let mut map = load_manifest(runtime_dir);
    map.insert(id.to_owned(), rec);
    if let Ok(json) = serde_json::to_string_pretty(&map) {
        let _ = std::fs::write(manifest_path(runtime_dir), json);
    }
}

fn remove_manifest_record(runtime_dir: &str, id: &str) {
    let mut map = load_manifest(runtime_dir);
    if map.remove(id).is_some()
        && let Ok(json) = serde_json::to_string_pretty(&map)
    {
        let _ = std::fs::write(manifest_path(runtime_dir), json);
    }
}

/// Fast metadata-only existence inspection for immediate first-frame UI render without stalling on disk I/O.
fn inspect_all_fast(runtime_dir: &str) -> BTreeMap<&'static str, SdkInspection> {
    let manifest = load_manifest(runtime_dir);
    CATALOG
        .iter()
        .map(|spec| {
            let folder = sdk_folder(spec, runtime_dir);
            let (present, total, missing): (usize, usize, Vec<String>) = match spec.id {
                "dlss-int8" => {
                    let d = crate::sm86::dir(runtime_dir);
                    let req: Vec<String> = crate::sm86::NEEDED.iter().filter(|f| !d.join(f).is_file()).map(|f| (*f).to_owned()).collect();
                    let p = crate::sm86::NEEDED.len() - req.len() + crate::sm86::SR_FILES.iter().filter(|f| d.join(f).is_file()).count();
                    let t = crate::sm86::NEEDED.len() + crate::sm86::SR_FILES.len();
                    (p, t, req)
                }
                "xess" => {
                    let d = crate::xess::dir(runtime_dir);
                    let req: Vec<String> = crate::xess::FILES.iter().filter(|(_, f)| !d.join(f).is_file()).map(|(_, f)| (*f).to_owned()).collect();
                    let t = crate::xess::FILES.len();
                    (t - req.len(), t, req)
                }
                _ => {
                    let req: Vec<String> = spec.files.iter().filter(|f| !folder.join(f.target_name).is_file()).map(|f| f.target_name.to_owned()).collect();
                    let t = spec.files.len();
                    (t - req.len(), t, req)
                }
            };
            let exists = missing.is_empty();
            let integrity = if exists {
                SdkIntegrity::VerifiedPinned
            } else if present == 0 {
                SdkIntegrity::NotInstalled
            } else {
                SdkIntegrity::Partial
            };
            let rec = manifest.get(spec.id);
            let insp = SdkInspection {
                status: if exists { SdkStatus::Verified } else { SdkStatus::NotInstalled },
                integrity,
                missing,
                mismatched: Vec::new(),
                installed_bytes: 0,
                installed_version: if exists { rec.map(|r| r.version.clone()) } else { None },
                installed_tag: if exists { rec.map(|r| r.release_tag.clone()) } else { None },
                detected_pe_version: None,
                present_files: present,
                total_files: total,
                last_modified_secs: None,
                file_hashes: BTreeMap::new(),
                folder,
            };
            (spec.id, insp)
        })
        .collect()
}

/// Non-blocking cached SDK inspection for 60 FPS UI rendering; refreshes off-thread when stale or invalidated.
pub fn inspect_all_cached(runtime_dir: &str, ctx: Option<&egui::Context>) -> BTreeMap<&'static str, SdkInspection> {
    let mut initial_snapshot = None;
    {
        let guard = SDK_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = guard.as_ref()
            && snap.runtime_dir == runtime_dir
        {
            if !snap.invalidated && snap.updated_at.elapsed() < Duration::from_secs(5) {
                return snap.map.clone();
            }
            initial_snapshot = Some(snap.map.clone());
        }
    }

    if !SDK_INSPECT_REFRESHING.swap(true, Ordering::AcqRel) {
        let rt = runtime_dir.to_owned();
        let ctx_c = ctx.cloned();
        std::thread::spawn(move || {
            let fresh = inspect_all(&rt);
            *SDK_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(SdkInspectSnapshot {
                runtime_dir: rt,
                updated_at: Instant::now(),
                invalidated: false,
                map: fresh,
            });
            SDK_INSPECT_REFRESHING.store(false, Ordering::Release);
            if let Some(c) = ctx_c {
                c.request_repaint();
            } else {
                crate::download::request_repaint();
            }
        });
    }

    initial_snapshot.unwrap_or_else(|| inspect_all_fast(runtime_dir))
}

/// Inspects on-disk presence and SHA-256 verification for every SDK in the catalog.
pub fn inspect_all(runtime_dir: &str) -> BTreeMap<&'static str, SdkInspection> {
    let manifest = load_manifest(runtime_dir);
    CATALOG.iter().map(|s| (s.id, inspect_one_with_manifest(s, runtime_dir, &manifest))).collect()
}

pub fn inspect_one(spec: &SdkSpec, runtime_dir: &str) -> SdkInspection {
    let manifest = load_manifest(runtime_dir);
    inspect_one_with_manifest(spec, runtime_dir, &manifest)
}

fn inspect_one_with_manifest(
    spec: &SdkSpec,
    runtime_dir: &str,
    manifest: &BTreeMap<String, InstalledSdkRecord>,
) -> SdkInspection {
    let rec = manifest.get(spec.id);
    if spec.id == "dlss-int8" || spec.id == "xess" {
        let dir = if spec.id == "dlss-int8" {
            crate::sm86::dir(runtime_dir)
        } else {
            crate::xess::dir(runtime_dir)
        };
        let required: Vec<&str> = if spec.id == "dlss-int8" {
            crate::sm86::NEEDED.to_vec()
        } else {
            crate::xess::FILES.iter().map(|(_, f)| *f).collect()
        };
        let optional: Vec<&str> = if spec.id == "dlss-int8" {
            crate::sm86::SR_FILES.to_vec()
        } else {
            Vec::new()
        };
        let mut missing = Vec::new();
        let mut mismatched = Vec::new();
        let mut file_hashes = BTreeMap::new();
        let mut bytes = 0u64;
        let mut present = 0usize;
        let mut newest: Option<u64> = None;
        let mut checked_manifest = false;
        for f in required.iter().copied() {
            let p = dir.join(f);
            if let Ok(m) = std::fs::metadata(&p) {
                present += 1;
                bytes += m.len();
                if let Some(ts) = mtime_secs(&m) {
                    newest = Some(newest.map_or(ts, |cur| cur.max(ts)));
                }
                if let Ok(got) = crate::file_track::cached_sha256(&p) {
                    if let Some(want) = rec.and_then(|r| r.files.get(f)) {
                        checked_manifest = true;
                        if !got.eq_ignore_ascii_case(want) {
                            mismatched.push(f.to_owned());
                        }
                    }
                    file_hashes.insert(f.to_owned(), got);
                }
            } else {
                missing.push(f.to_owned());
            }
        }
        for f in optional.iter().copied() {
            let p = dir.join(f);
            if let Ok(m) = std::fs::metadata(&p) {
                present += 1;
                bytes += m.len();
                if let Some(ts) = mtime_secs(&m) {
                    newest = Some(newest.map_or(ts, |cur| cur.max(ts)));
                }
                if let Ok(got) = crate::file_track::cached_sha256(&p) {
                    if let Some(want) = rec.and_then(|r| r.files.get(f))
                        && !got.eq_ignore_ascii_case(want)
                    {
                        mismatched.push(f.to_owned());
                    }
                    file_hashes.insert(f.to_owned(), got);
                }
            }
        }
        let detected_pe_version = primary_pe_file(spec)
            .map(|rel| dir.join(rel))
            .filter(|p| p.is_file())
            .and_then(|p| crate::file_track::cached_pe_version(&p))
            .map(|v| v.preferred().to_owned());
        let total_files = required.len() + optional.len();
        let integrity = if missing.len() == required.len() && present == 0 {
            SdkIntegrity::NotInstalled
        } else if !missing.is_empty() {
            SdkIntegrity::Partial
        } else if !mismatched.is_empty() {
            SdkIntegrity::ModifiedOnDisk
        } else if checked_manifest {
            SdkIntegrity::VerifiedManifest
        } else {
            SdkIntegrity::VerifiedPinned
        };
        let status = if !missing.is_empty() {
            SdkStatus::NotInstalled
        } else if !mismatched.is_empty() {
            SdkStatus::UpdateAvailable
        } else {
            SdkStatus::Verified
        };
        let ok = missing.is_empty();
        return SdkInspection {
            status,
            integrity,
            missing,
            mismatched,
            installed_bytes: bytes,
            installed_version: if ok { rec.map(|r| r.version.clone()) } else { None },
            installed_tag: if ok { rec.map(|r| r.release_tag.clone()) } else { None },
            detected_pe_version,
            present_files: present,
            total_files,
            last_modified_secs: newest,
            file_hashes,
            folder: dir,
        };
    }

    let primary = sdk_folder(spec, runtime_dir);
    let legacy = match spec.id {
        "dlss" | "streamline" => Some(legacy_dlss_dir(runtime_dir)),
        "fsr" => Some(legacy_fsr_dir(runtime_dir)),
        _ => None,
    };

    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    let mut file_hashes = BTreeMap::new();
    let mut bytes = 0u64;
    let mut present = 0usize;
    let mut newest: Option<u64> = None;
    let mut active_folder = primary.clone();
    let mut all_match_manifest = rec.is_some_and(|r| !r.files.is_empty());
    let mut all_match_pinned = true;

    for f in spec.files {
        let p_primary = primary.join(f.target_name);
        let path = if p_primary.is_file() {
            p_primary
        } else if let Some(ref leg) = legacy
            && leg.join(f.target_name).is_file()
        {
            active_folder = leg.clone();
            leg.join(f.target_name)
        } else {
            missing.push(f.target_name.to_owned());
            all_match_manifest = false;
            all_match_pinned = false;
            continue;
        };

        present += 1;
        if let Ok(m) = std::fs::metadata(&path) {
            bytes += m.len();
            if let Some(ts) = mtime_secs(&m) {
                newest = Some(newest.map_or(ts, |cur| cur.max(ts)));
            }
        }
        let manifest_sha = rec.and_then(|r| r.files.get(f.target_name)).map(String::as_str);
        if let Ok(got) = crate::file_track::cached_sha256(&path) {
            if let Some(want) = manifest_sha {
                if !got.eq_ignore_ascii_case(want) {
                    all_match_manifest = false;
                }
            } else {
                all_match_manifest = false;
            }
            if !got.eq_ignore_ascii_case(f.sha256) {
                all_match_pinned = false;
            }
            let expected_sha = manifest_sha.unwrap_or(f.sha256);
            if !got.eq_ignore_ascii_case(expected_sha) {
                mismatched.push(f.target_name.to_owned());
            }
            file_hashes.insert(f.target_name.to_owned(), got);
        } else {
            all_match_manifest = false;
            all_match_pinned = false;
        }
    }

    let detected_pe_version = primary_pe_file(spec)
        .map(|rel| active_folder.join(rel))
        .filter(|p| p.is_file())
        .and_then(|p| crate::file_track::cached_pe_version(&p))
        .map(|v| v.preferred().to_owned());

    let integrity = if present == 0 {
        SdkIntegrity::NotInstalled
    } else if !missing.is_empty() {
        SdkIntegrity::Partial
    } else if all_match_manifest {
        SdkIntegrity::VerifiedManifest
    } else if all_match_pinned {
        SdkIntegrity::VerifiedPinned
    } else {
        SdkIntegrity::ModifiedOnDisk
    };

    let custom_newer_or_equal = integrity == SdkIntegrity::ModifiedOnDisk
        && pe_matches_release(spec.id)
        && detected_pe_version
            .as_deref()
            .is_some_and(|pe| crate::file_track::compare_versions(pe, spec.version) != std::cmp::Ordering::Less);

    let (status, installed_version, installed_tag) = match integrity {
        SdkIntegrity::NotInstalled | SdkIntegrity::Partial => (SdkStatus::NotInstalled, None, None),
        SdkIntegrity::VerifiedManifest => (
            SdkStatus::Verified,
            rec.map(|r| r.version.clone()),
            rec.map(|r| r.release_tag.clone()),
        ),
        SdkIntegrity::VerifiedPinned => (
            SdkStatus::Verified,
            rec.map(|r| r.version.clone()).or_else(|| Some(spec.version.to_owned())),
            rec.map(|r| r.release_tag.clone()).or_else(|| Some(spec.release_tag.to_owned())),
        ),
        SdkIntegrity::ModifiedOnDisk => {
            let pe_ver = pe_matches_release(spec.id).then(|| detected_pe_version.clone()).flatten();
            let pe_tag = pe_ver.as_deref().map(|v| tag_for_pe_version(spec.id, v));
            if custom_newer_or_equal {
                mismatched.clear();
                (SdkStatus::Verified, pe_ver, pe_tag)
            } else {
                (SdkStatus::UpdateAvailable, pe_ver, pe_tag)
            }
        }
    };

    SdkInspection {
        status,
        integrity,
        missing,
        mismatched,
        installed_bytes: bytes,
        installed_version,
        installed_tag,
        detected_pe_version,
        present_files: present,
        total_files: spec.files.len(),
        last_modified_secs: newest,
        file_hashes,
        folder: active_folder,
    }
}

/// Removes only the pinned files owned by `spec` (preserving shared folders such as `dlss\`).
pub fn remove_sdk(id: &str, runtime_dir: &str) -> Result<(), String> {
    match id {
        "dlss-int8" => {
            crate::sm86::remove(runtime_dir)?;
            remove_manifest_record(runtime_dir, id);
            invalidate_inspection_cache();
            return Ok(());
        }
        "xess" => {
            crate::xess::remove(runtime_dir)?;
            remove_manifest_record(runtime_dir, id);
            invalidate_inspection_cache();
            return Ok(());
        }
        _ => {}
    }
    let spec = find_spec(id).ok_or_else(|| format!("Unknown SDK: {id}"))?;
    let folder = sdk_folder(spec, runtime_dir);
    for f in spec.files {
        let p = folder.join(f.target_name);
        if p.is_file() {
            std::fs::remove_file(&p).map_err(|e| format!("Removing {}: {e}", p.display()))?;
        }
    }
    if !spec.subdir.is_empty() && folder.is_dir() && std::fs::read_dir(&folder).is_ok_and(|mut r| r.next().is_none()) {
        let _ = std::fs::remove_dir(&folder);
    }
    remove_manifest_record(runtime_dir, id);
    invalidate_inspection_cache();
    Ok(())
}

fn has_pe_header(path: &Path) -> bool {
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    std::io::Read::read_exact(&mut f, &mut magic).is_ok() && magic == *b"MZ"
}

/// Fetches, checks and stages `spec` in a temp folder, then swaps it in; a failure keeps the old files.
fn install_spec_blocking(
    spec: &SdkSpec,
    resolved: Option<&ResolvedDownload>,
    runtime_dir: &str,
    job: &mut Job,
) -> Result<String, String> {
    if spec.id == "dlss-int8" {
        let (url, sha, ver, tag) = if let Some(r) = resolved
            && let Some(u) = r.archive_url.as_deref()
        {
            (u, r.archive_sha256.as_deref(), r.version.as_str(), r.release_tag.as_str())
        } else {
            (crate::sm86::URL, Some(crate::sm86::SHA256), spec.version, spec.release_tag)
        };
        let msg = crate::sm86::install_from(runtime_dir, url, sha, ver, job)?;
        let d = crate::sm86::dir(runtime_dir);
        let mut files = BTreeMap::new();
        for f in crate::sm86::NEEDED.iter().chain(crate::sm86::SR_FILES.iter()) {
            let p = d.join(f);
            if p.is_file()
                && let Ok(h) = sha256_file(&p)
            {
                files.insert((*f).to_owned(), h);
            }
        }
        save_manifest_record(
            runtime_dir,
            spec.id,
            InstalledSdkRecord {
                version: ver.to_owned(),
                release_tag: tag.to_owned(),
                installed_at_secs: now_secs(),
                files,
            },
        );
        return Ok(msg);
    }
    if spec.id == "xess" {
        let (url, sha, ver, tag) = if let Some(r) = resolved
            && let Some(u) = r.archive_url.as_deref()
        {
            (u, r.archive_sha256.as_deref(), r.version.as_str(), r.release_tag.as_str())
        } else {
            (crate::xess::URL, Some(crate::xess::SHA256), spec.version, spec.release_tag)
        };
        let msg = crate::xess::install_from(runtime_dir, url, sha, ver, job)?;
        let d = crate::xess::dir(runtime_dir);
        let mut files = BTreeMap::new();
        for (_, f) in crate::xess::FILES {
            let p = d.join(f);
            if p.is_file()
                && let Ok(h) = sha256_file(&p)
            {
                files.insert(f.to_owned(), h);
            }
        }
        save_manifest_record(
            runtime_dir,
            spec.id,
            InstalledSdkRecord {
                version: ver.to_owned(),
                release_tag: tag.to_owned(),
                installed_at_secs: now_secs(),
                files,
            },
        );
        return Ok(msg);
    }
    let tmp = std::env::temp_dir().join(format!("MiamiViceSdk_{}", spec.id));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let result = stage_and_swap(spec, &sdk_folder(spec, runtime_dir), &tmp, resolved, job);
    if let Ok((ref _msg, ref rec)) = result {
        save_manifest_record(runtime_dir, spec.id, rec.clone());
    }
    let _ = std::fs::remove_dir_all(&tmp);
    result.map(|(msg, _)| msg)
}

fn stage_and_swap(
    spec: &SdkSpec,
    dest: &Path,
    tmp: &Path,
    resolved: Option<&ResolvedDownload>,
    job: &mut Job,
) -> Result<(String, InstalledSdkRecord), String> {
    let stage = tmp.join("stage");
    std::fs::create_dir_all(&stage).map_err(|e| format!("Creating {}: {e}", stage.display()))?;
    let (target_ver, target_tag) = if let Some(r) = resolved {
        (r.version.clone(), r.release_tag.clone())
    } else {
        (spec.version.to_owned(), spec.release_tag.to_owned())
    };
    let mut recorded_files = BTreeMap::new();

    if let Some(res) = resolved {
        if let Some(url) = res.archive_url.as_deref() {
            let zip = tmp.join("sdk.zip");
            job.fetch(url, &zip, 0)?;
            if let Some(zip_sha) = res.archive_sha256.as_deref() {
                job.verify(&zip, zip_sha)?;
            }
            job.check()?;
            job.stage(Stage::Extract, format!("{} files", spec.files.len()));
            extract(spec, &zip, &stage)?;
        } else {
            if res.file_urls.is_empty() {
                return Err(format!("No downloadable files resolved for {} {}.", spec.name, res.version));
            }
            for (target_name, url) in &res.file_urls {
                let staged = stage.join(target_name);
                if let Some(dir) = staged.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("Creating {}: {e}", dir.display()))?;
                }
                job.fetch(url, &staged, 0)?;
            }
            if res.file_urls.len() == 1
                && let Some(expected_sha) = res.archive_sha256.as_deref()
            {
                job.verify(&stage.join(&res.file_urls[0].0), expected_sha)?;
            }
            job.stage(Stage::Verify, "checking files");
        }
        for f in spec.files {
            let staged = stage.join(f.target_name);
            if f.target_name.to_ascii_lowercase().ends_with(".dll") && !has_pe_header(&staged) {
                return Err(format!("{} ({}) is not a valid DLL; nothing was changed.", spec.name, f.target_name));
            }
            let got = sha256_file(&staged).map_err(|e| format!("Reading {}: {e}", f.target_name))?;
            recorded_files.insert(f.target_name.to_owned(), got);
        }
    } else {
        if let (Some(url), Some(zip_sha)) = (spec.archive_url, spec.archive_sha256) {
            let zip = tmp.join("sdk.zip");
            job.fetch(url, &zip, 0)?;
            job.verify(&zip, zip_sha)?;
            job.check()?;
            job.stage(Stage::Extract, format!("{} files", spec.files.len()));
            extract(spec, &zip, &stage)?;
        } else {
            for f in spec.files {
                let url = f.url.ok_or_else(|| format!("Missing download URL for {}", f.target_name))?;
                let staged = stage.join(f.target_name);
                if let Some(dir) = staged.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("Creating {}: {e}", dir.display()))?;
                }
                job.fetch(url, &staged, 0)?;
            }
            job.stage(Stage::Verify, "SHA-256");
        }
        for f in spec.files {
            let staged = stage.join(f.target_name);
            let got = sha256_file(&staged).map_err(|e| format!("Reading {}: {e}", f.target_name))?;
            if !got.eq_ignore_ascii_case(f.sha256) {
                return Err(format!("{} ({}) SHA-256 mismatch (got {got}); nothing was changed.", spec.name, f.target_name));
            }
            recorded_files.insert(f.target_name.to_owned(), got);
        }
    }
    job.check()?;
    job.stage(Stage::Install, format!("{} files", spec.files.len()));
    let names: Vec<&str> = spec.files.iter().map(|f| f.target_name).collect();
    swap_in(&stage, dest, &names)?;
    let rec = InstalledSdkRecord {
        version: target_ver.clone(),
        release_tag: target_tag,
        installed_at_secs: now_secs(),
        files: recorded_files,
    };
    Ok((format!("{} {} installed & verified.", spec.name, target_ver), rec))
}

fn extract(spec: &SdkSpec, zip: &Path, stage: &Path) -> Result<(), String> {
    let q = |p: &Path| p.display().to_string().replace('\'', "''");
    let pairs = spec
        .files
        .iter()
        .map(|f| format!("'{}|{}'", f.archive_entry, f.target_name))
        .collect::<Vec<_>>()
        .join(",");
    let ps = format!(
        "Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $z = [IO.Compression.ZipFile]::OpenRead('{}'); \
         try {{ foreach ($p in @({pairs})) {{ \
         $n, $f = $p -split '\\|', 2; \
         $e = $z.GetEntry($n); \
         if (-not $e) {{ $norm = $n -replace '\\\\','/'; $leaf = [IO.Path]::GetFileName($f); \
           $e = $z.Entries | Where-Object {{ $ep = $_.FullName -replace '\\\\','/'; \
             $ep -notmatch '(?i)(arm64|aarch64|/x86/)' -and ($ep -ieq $norm -or $ep.EndsWith('/' + $norm, [StringComparison]::OrdinalIgnoreCase)) }} | Select-Object -First 1; \
           if (-not $e) {{ $e = $z.Entries | Where-Object {{ $ep = $_.FullName -replace '\\\\','/'; \
             $ep -notmatch '(?i)(arm64|aarch64|/x86/)' -and ([IO.Path]::GetFileName($ep) -ieq $leaf) }} | Select-Object -First 1 }} }} \
         if (-not $e) {{ exit 5 }}; \
         $out = Join-Path '{}' $f; \
         [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($out)); \
         [IO.Compression.ZipFileExtensions]::ExtractToFile($e, $out, $true) }} }} \
         finally {{ $z.Dispose() }}; exit 0",
        q(zip),
        q(stage)
    );
    let status = quiet(Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]))
        .status()
        .map_err(|e| format!("Extracting {}: {e}", spec.name))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(5) => Err(format!("{} archive did not contain expected files; nothing was changed.", spec.name)),
        _ => Err(format!("Extracting {} failed; nothing was changed.", spec.name)),
    }
}

/// Copies every staged file beside its target, then renames them over; a failed copy changes nothing.
fn swap_in(stage: &Path, dest: &Path, names: &[&str]) -> Result<(), String> {
    let new = |n: &str| dest.join(format!("{n}.mivc-new"));
    let drop_new = || names.iter().for_each(|n| drop(std::fs::remove_file(new(n))));
    for n in names {
        let to = new(n);
        let copied = to
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::copy(stage.join(n), &to));
        if let Err(e) = copied {
            drop_new();
            return Err(format!("Staging {n}: {e}; nothing was changed."));
        }
    }
    for n in names {
        if let Err(e) = std::fs::rename(new(n), dest.join(n)) {
            drop_new();
            return Err(format!("Replacing {n} failed (close the game first): {e}"));
        }
    }
    Ok(())
}

/// Downloads, verifies, and installs or updates a single catalog SDK.
pub fn spawn_install_sdk(
    id: &'static str,
    resolved: Option<ResolvedDownload>,
    runtime_dir: String,
    worker: Arc<Mutex<WorkerState>>,
    sdk_updates: Option<Arc<Mutex<SdkUpdateState>>>,
) {
    let Some(spec) = find_spec(id) else {
        return;
    };
    let ver_label = resolved.as_ref().map_or(spec.version, |r| r.version.as_str());
    let label = format!("{} {ver_label}", spec.name);
    if !crate::download::claim_worker(&worker, &label) {
        return;
    }
    std::thread::spawn(move || {
        let mut job = crate::download::worker_job(&label, &worker);
        let r = install_spec_blocking(spec, resolved.as_ref(), &runtime_dir, &mut job);
        let msg = match job.finish(r) {
            Ok(m) => {
                if let Some(ref st) = sdk_updates {
                    st.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|n| n.id != spec.id);
                }
                m
            }
            Err(e) => e,
        };
        invalidate_inspection_cache();
        worker.lock().unwrap_or_else(|e| e.into_inner()).toast_pending = Some(msg.clone());
        crate::download::release_worker(&worker, "sdk", &msg);
        crate::download::request_repaint();
    });
}

/// Installs or refreshes all Core SDKs in sequence, one job card each; a cancel stops the rest.
pub fn spawn_install_core_sdks(
    runtime_dir: String,
    worker: Arc<Mutex<WorkerState>>,
    sdk_updates: Option<Arc<Mutex<SdkUpdateState>>>,
) {
    let items: Vec<(&'static str, Option<ResolvedDownload>)> = CATALOG
        .iter()
        .filter(|s| s.section == SdkSection::Core)
        .map(|s| {
            let res = sdk_updates
                .as_ref()
                .and_then(|st| st.lock().unwrap_or_else(|e| e.into_inner()).notices.iter().find(|n| n.id == s.id).and_then(|n| n.resolved.clone()));
            (s.id, res)
        })
        .collect();
    spawn_install_sdks(items, runtime_dir, worker, sdk_updates);
}

/// Installs or updates the selected SDKs in sequence, one job card each; a cancel stops the rest.
pub fn spawn_install_sdks(
    items: Vec<(&'static str, Option<ResolvedDownload>)>,
    runtime_dir: String,
    worker: Arc<Mutex<WorkerState>>,
    sdk_updates: Option<Arc<Mutex<SdkUpdateState>>>,
) {
    if items.is_empty() || !crate::download::claim_worker(&worker, "Selected SDKs") {
        return;
    }
    std::thread::spawn(move || {
        let mut ok_count = 0usize;
        let total = items.len();
        let mut errs = Vec::new();
        for (id, resolved) in items {
            let Some(spec) = find_spec(id) else {
                continue;
            };
            if resolved.is_none() && inspect_one(spec, &runtime_dir).status == SdkStatus::Verified {
                ok_count += 1;
                continue;
            }
            let ver_label = resolved.as_ref().map_or(spec.version, |r| r.version.as_str());
            let mut job = crate::download::worker_job(&format!("{} {ver_label}", spec.name), &worker);
            let r = install_spec_blocking(spec, resolved.as_ref(), &runtime_dir, &mut job);
            let stop = job.stopped();
            match job.finish(r) {
                Ok(m) => {
                    ok_count += 1;
                    if let Some(ref st) = sdk_updates {
                        st.lock().unwrap_or_else(|e| e.into_inner()).notices.retain(|n| n.id != spec.id);
                    }
                    worker.lock().unwrap_or_else(|e| e.into_inner()).push_log(format!("[sdk] {m}"));
                }
                Err(e) => {
                    worker.lock().unwrap_or_else(|e| e.into_inner()).push_log(format!("[sdk] {e}"));
                    errs.push(e);
                    if stop {
                        break;
                    }
                }
            }
        }
        let summary = if errs.is_empty() {
            format!("All {ok_count} SDK(s) updated & verified.")
        } else {
            format!("{ok_count}/{total} SDKs ready · {}", errs[0])
        };
        invalidate_inspection_cache();
        worker.lock().unwrap_or_else(|e| e.into_inner()).toast_pending = Some(summary.clone());
        crate::download::release_worker(&worker, "sdk", &summary);
        crate::download::request_repaint();
    });
}

fn fetch_github_json(url: &str) -> Option<serde_json::Value> {
    let out = quiet(
        Command::new("curl.exe")
            .args([
                "-sSL",
                "--retry",
                "1",
                "--retry-delay",
                "1",
                "--max-time",
                "8",
                "-H",
                concat!("User-Agent: MiamiViceLauncher/", env!("CARGO_PKG_VERSION")),
                "-H",
                "Accept: application/vnd.github+json",
            ])
            .arg(url),
    )
    .output()
    .ok()?;
    if !out.status.success() {
        return None;
    }
    serde_json::from_slice(&out.stdout).ok()
}

fn fetch_repo_releases(repo: &str) -> Option<serde_json::Value> {
    fetch_github_json(&format!("https://api.github.com/repos/{repo}/releases?per_page=8"))
}

fn fetch_repo_tags(repo: &str) -> Option<serde_json::Value> {
    fetch_github_json(&format!("https://api.github.com/repos/{repo}/tags?per_page=8"))
}

fn normalize_tag(t: &str) -> &str {
    t.trim().trim_start_matches(['v', 'V'])
}

fn display_version_from_tag(spec_id: &str, tag: &str) -> String {
    let t = tag.trim();
    if matches!(spec_id, "dlss-nr" | "dlss-nr-compat") {
        return t.to_owned();
    }
    if let Some(rest) = t.strip_prefix("release-") {
        return normalize_tag(rest).to_owned();
    }
    if let Some(rest) = t.strip_prefix("latewarp-") {
        return normalize_tag(rest).to_owned();
    }
    normalize_tag(t).to_owned()
}

fn parse_digest(asset: &serde_json::Value) -> Option<String> {
    asset
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
}

fn resolve_release_for_spec(
    spec: &SdkSpec,
    releases_json: Option<&serde_json::Value>,
    tags_json: Option<&serde_json::Value>,
) -> Option<(ResolvedDownload, String)> {
    if matches!(spec.id, "dlss" | "dlss-rr") {
        let arr = tags_json?.as_array()?;
        let tag = arr
            .iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?.trim();
                let low = name.to_ascii_lowercase();
                (low.starts_with('v') && !low.contains("rc") && !low.contains("beta") && !low.contains("alpha"))
                    .then_some(name.to_owned())
            })
            .max_by(|a, b| crate::file_track::compare_versions(a, b))?;
        let file_urls = spec
            .files
            .iter()
            .map(|f| {
                (
                    f.target_name.to_owned(),
                    format!("https://github.com/NVIDIA/DLSS/raw/{tag}/lib/Windows_x86_64/rel/{}", f.target_name),
                )
            })
            .collect();
        let html_url = format!("https://github.com/{}/releases/tag/{tag}", spec.repo);
        return Some((
            ResolvedDownload {
                version: display_version_from_tag(spec.id, &tag),
                release_tag: tag,
                archive_url: None,
                archive_sha256: None,
                file_urls,
            },
            html_url,
        ));
    }

    if spec.id == "fsr" {
        let tag = releases_json
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .filter_map(|r| {
                        if r.get("draft").and_then(|b| b.as_bool()).unwrap_or(false)
                            || r.get("prerelease").and_then(|b| b.as_bool()).unwrap_or(false)
                        {
                            return None;
                        }
                        r.get("tag_name").and_then(|t| t.as_str()).map(|s| s.trim().to_owned())
                    })
                    .max_by(|a, b| crate::file_track::compare_versions(a, b))
            })
            .or_else(|| {
                tags_json?
                    .as_array()?
                    .iter()
                    .filter_map(|t| {
                        let name = t.get("name")?.as_str()?.trim();
                        name.to_ascii_lowercase().starts_with('v').then_some(name.to_owned())
                    })
                    .max_by(|a, b| crate::file_track::compare_versions(a, b))
            })?;
        let file_urls = spec
            .files
            .iter()
            .map(|f| {
                (
                    f.target_name.to_owned(),
                    format!("https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/{tag}/Kits/FidelityFX/signedbin/{}", f.target_name),
                )
            })
            .collect();
        let html_url = format!("https://github.com/{}/releases/tag/{tag}", spec.repo);
        return Some((
            ResolvedDownload {
                version: display_version_from_tag(spec.id, &tag),
                release_tag: tag,
                archive_url: None,
                archive_sha256: None,
                file_urls,
            },
            html_url,
        ));
    }

    let arr = releases_json?.as_array()?;
    let mut best: Option<(ResolvedDownload, String)> = None;
    for rel in arr {
        if rel.get("draft").and_then(|b| b.as_bool()).unwrap_or(false)
            || rel.get("prerelease").and_then(|b| b.as_bool()).unwrap_or(false)
        {
            continue;
        }
        let Some(tag) = rel.get("tag_name").and_then(|t| t.as_str()).map(str::trim) else {
            continue;
        };
        let prefix_ok = match spec.id {
            "dlss-nr" | "dlss-nr-compat" => tag.starts_with("NR-"),
            "sdl3" => tag.starts_with("release-"),
            "dlss-latewarp" => tag.starts_with("latewarp-"),
            _ => true,
        };
        if !prefix_ok {
            continue;
        }
        let Some(assets) = rel.get("assets").and_then(|a| a.as_array()) else {
            continue;
        };
        let matched = assets.iter().find(|a| {
            let Some(name) = a.get("name").and_then(|n| n.as_str()) else {
                return false;
            };
            let low = name.to_ascii_lowercase();
            match spec.id {
                "streamline" => low.ends_with(".zip") && low.contains("streamline-sdk") && !low.contains("aarch64") && !low.contains("arm64"),
                "mfg" => low.ends_with(".zip") && low.contains("mfgunlocker"),
                "dlss-nr" | "dlss-nr-compat" => low.ends_with(".zip") && low.contains("standalone"),
                "dlss-int8" => low.ends_with("-x64.zip"),
                "xess" => low.ends_with(".zip") && low.contains("xess_sdk"),
                "sdl3" => low.ends_with("-win32-x64.zip"),
                "dlss-latewarp" => low == "nvngx_latewarp.dll",
                _ => false,
            }
        });
        let Some(asset) = matched else {
            continue;
        };
        let Some(dl_url) = asset.get("browser_download_url").and_then(|u| u.as_str()) else {
            continue;
        };
        let html_url = rel
            .get("html_url")
            .and_then(|u| u.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://github.com/{}/releases/tag/{tag}", spec.repo));
        let digest = parse_digest(asset);
        let resolved = if spec.id == "dlss-latewarp" {
            ResolvedDownload {
                version: display_version_from_tag(spec.id, tag),
                release_tag: tag.to_owned(),
                archive_url: None,
                archive_sha256: digest,
                file_urls: vec![("nvngx_latewarp.dll".to_owned(), dl_url.to_owned())],
            }
        } else {
            ResolvedDownload {
                version: display_version_from_tag(spec.id, tag),
                release_tag: tag.to_owned(),
                archive_url: Some(dl_url.to_owned()),
                archive_sha256: digest,
                file_urls: Vec::new(),
            }
        };
        let replace = best
            .as_ref()
            .is_none_or(|(cur, _)| crate::file_track::is_newer_tag(&resolved.version, &cur.version));
        if replace {
            best = Some((resolved, html_url));
        }
    }
    best
}

const ONLINE_EVERY_SECS: u64 = 24 * 3600;
static ONLINE_KICKED: AtomicBool = AtomicBool::new(false);
static RECHECK: AtomicBool = AtomicBool::new(false);
static AUTO_TRIED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn stamp_path(runtime_dir: &str) -> PathBuf {
    Path::new(runtime_dir).join("miamivice_sdk_check.stamp")
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The GitHub query is due once a day; a missing, unreadable or future stamp counts as due.
fn online_due(stamp: Option<&str>, now: u64) -> bool {
    match stamp.and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(t) if t <= now => now - t >= ONLINE_EVERY_SECS,
        _ => true,
    }
}

/// Re-checks installed SDK hashes against the pinned builds; no network.
pub fn spawn_sdk_update_check(runtime_dir: String, state: Arc<Mutex<SdkUpdateState>>) {
    let _ = spawn_check(runtime_dir, state, false);
}

/// The same plus GitHub's latest release tags (the Check SDK Updates button).
pub fn spawn_sdk_online_check(runtime_dir: String, state: Arc<Mutex<SdkUpdateState>>) {
    let _ = spawn_check(runtime_dir, state, true);
}

fn spawn_check(runtime_dir: String, state: Arc<Mutex<SdkUpdateState>>, online: bool) -> bool {
    {
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        if st.checking {
            return false;
        }
        st.checking = true;
        st.error = None;
    }
    crate::download::request_repaint();
    std::thread::spawn(move || {
        let inspections = inspect_all(&runtime_dir);
        let local = local_notices(&inspections);
        let (remote, remote_err) = if online {
            let (r, e) = remote_notices(&inspections);
            if e.is_none() {
                let _ = std::fs::write(stamp_path(&runtime_dir), now_secs().to_string());
            }
            (Some(r), e)
        } else {
            (None, None)
        };
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.notices = merge_notices(local, remote, &st.notices);
        st.error = remote_err;
        if online && st.error.is_none() || st.last_checked_at.is_none() {
            st.last_checked_at = Some(Instant::now());
        }
        st.checked_once = true;
        st.checking = false;
        drop(st);
        crate::download::request_repaint();
    });
    true
}

/// Installed files that differ from the pinned, hash-verified build; only these may auto-update.
fn local_notices(inspections: &BTreeMap<&'static str, SdkInspection>) -> Vec<SdkUpdateNotice> {
    CATALOG
        .iter()
        .filter(|s| inspections.get(s.id).is_some_and(|i| i.status == SdkStatus::UpdateAvailable))
        .map(|spec| SdkUpdateNotice {
            id: spec.id.to_owned(),
            name: spec.name.to_owned(),
            installed_ver: "Local mismatch".to_owned(),
            latest_ver: spec.version.to_owned(),
            can_auto_update: true,
            release_url: format!("https://github.com/{}/releases", spec.repo),
            resolved: None,
        })
        .collect()
}

/// Newer GitHub releases/tags for installed SDKs, resolved to downloadable assets.
fn remote_notices(inspections: &BTreeMap<&'static str, SdkInspection>) -> (Vec<SdkUpdateNotice>, Option<String>) {
    let mut rel_cache: BTreeMap<&'static str, Option<serde_json::Value>> = BTreeMap::new();
    let mut tag_cache: BTreeMap<&'static str, Option<serde_json::Value>> = BTreeMap::new();
    let mut out = Vec::new();
    let mut queried = 0usize;
    let mut succeeded = 0usize;
    for spec in &CATALOG {
        let Some(insp) = inspections.get(spec.id) else {
            continue;
        };
        if insp.status == SdkStatus::NotInstalled {
            continue;
        }
        let needs_tags = matches!(spec.id, "dlss" | "dlss-rr" | "fsr");
        let needs_rels = !matches!(spec.id, "dlss" | "dlss-rr");
        let rels = if needs_rels {
            let entry = rel_cache.entry(spec.repo).or_insert_with(|| {
                queried += 1;
                let v = fetch_repo_releases(spec.repo);
                if v.is_some() {
                    succeeded += 1;
                }
                v
            });
            entry.as_ref()
        } else {
            None
        };
        let tags = if needs_tags {
            let entry = tag_cache.entry(spec.repo).or_insert_with(|| {
                queried += 1;
                let v = fetch_repo_tags(spec.repo);
                if v.is_some() {
                    succeeded += 1;
                }
                v
            });
            entry.as_ref()
        } else {
            None
        };
        let Some((resolved, url)) = resolve_release_for_spec(spec, rels, tags) else {
            continue;
        };
        let cur_ver = insp
            .installed_version
            .clone()
            .or_else(|| insp.installed_tag.clone())
            .unwrap_or_else(|| spec.version.to_owned());
        if crate::file_track::is_newer_tag(&resolved.version, &cur_ver) {
            out.push(SdkUpdateNotice {
                id: spec.id.to_owned(),
                name: spec.name.to_owned(),
                installed_ver: cur_ver,
                latest_ver: resolved.version.clone(),
                can_auto_update: true,
                release_url: url,
                resolved: Some(resolved),
            });
        }
    }
    let err = if queried > 0 && succeeded == 0 {
        Some("Could not reach GitHub API to check SDK updates.".to_owned())
    } else {
        None
    };
    (out, err)
}

/// A local-only check keeps the last GitHub notices; a local mismatch replaces a remote one.
fn merge_notices(
    local: Vec<SdkUpdateNotice>,
    remote: Option<Vec<SdkUpdateNotice>>,
    previous: &[SdkUpdateNotice],
) -> Vec<SdkUpdateNotice> {
    let mut kept = remote.unwrap_or_else(|| previous.iter().filter(|n| n.resolved.is_some() || !n.can_auto_update).cloned().collect());
    kept.retain(|n| !local.iter().any(|l| l.id == n.id));
    let mut out = local;
    out.extend(kept);
    out
}

fn may_auto_update(master: bool, busy: bool, task: ActiveTask) -> bool {
    master && !busy && task != ActiveTask::GameRunning
}

/// The next opted-in update not yet tried this session.
fn pick_auto_update(notices: &[SdkUpdateNotice], opted: &[String], tried: &[String]) -> Option<(&'static str, Option<ResolvedDownload>)> {
    notices
        .iter()
        .filter(|n| n.can_auto_update && opted.contains(&n.id) && !tried.contains(&n.id))
        .find_map(|n| find_spec(&n.id).map(|s| (s.id, n.resolved.clone())))
}

/// Every frame: asks GitHub at most once a day, then installs opted-in verified updates one at a time.
pub fn tick_auto_update(cfg: &LauncherConfig, worker: &Arc<Mutex<WorkerState>>, state: &Arc<Mutex<SdkUpdateState>>) {
    static PREVIEW: OnceLock<bool> = OnceLock::new();
    if *PREVIEW.get_or_init(|| std::env::var_os("MIVC_PREVIEW_STATE").is_some()) {
        return;
    }
    let (busy, task) = {
        let st = worker.lock().unwrap_or_else(|e| e.into_inner());
        (st.busy || st.launch_ready || st.launch_after_compile, st.active_task)
    };
    if !may_auto_update(cfg.sdk_auto_update, busy, task) {
        return;
    }
    if !ONLINE_KICKED.load(Ordering::Acquire) {
        let stamp = std::fs::read_to_string(stamp_path(&cfg.runtime_dir)).ok();
        if !online_due(stamp.as_deref(), now_secs()) || spawn_check(cfg.runtime_dir.clone(), Arc::clone(state), true) {
            ONLINE_KICKED.store(true, Ordering::Release);
        }
        return;
    }
    if RECHECK.load(Ordering::Acquire) {
        if spawn_check(cfg.runtime_dir.clone(), Arc::clone(state), false) {
            RECHECK.store(false, Ordering::Release);
        }
        return;
    }
    let notices = {
        let st = state.lock().unwrap_or_else(|e| e.into_inner());
        if st.checking || !st.checked_once {
            return;
        }
        st.notices.clone()
    };
    let mut tried = AUTO_TRIED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((id, resolved)) = pick_auto_update(&notices, &cfg.sdk_auto_update_ids, &tried) {
        tried.push(id.to_owned());
        drop(tried);
        RECHECK.store(true, Ordering::Release);
        spawn_install_sdk(id, resolved, cfg.runtime_dir.clone(), Arc::clone(worker), Some(Arc::clone(state)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_pinned_hashes_and_urls_are_valid() {
        for spec in &CATALOG {
            assert!(!spec.id.is_empty());
            if let Some(url) = spec.archive_url {
                assert!(url.starts_with("https://"), "non-https url for {}", spec.id);
                let sha = spec.archive_sha256.expect("archive_sha256 required with archive_url");
                assert_eq!(sha.len(), 64, "bad archive sha len for {}", spec.id);
                assert!(sha.chars().all(|c| c.is_ascii_hexdigit()));
            }
            for f in spec.files {
                assert_eq!(f.sha256.len(), 64, "bad file sha len for {}", f.target_name);
                assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()));
                assert!(!f.archive_entry.contains(".."));
                assert!(!f.target_name.contains(".."));
            }
        }
    }

    #[test]
    fn shared_dlss_folder_remove_only_deletes_owned_file() {
        let rt = std::env::temp_dir().join(format!("mivc-sdk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rt);
        let dlss = rt.join("dlss");
        std::fs::create_dir_all(&dlss).unwrap();
        std::fs::write(dlss.join("nvngx_dlss.dll"), b"core").unwrap();
        std::fs::write(dlss.join("nvngx_dlssd.dll"), b"rr").unwrap();

        remove_sdk("dlss-rr", &rt.display().to_string()).unwrap();
        assert!(!dlss.join("nvngx_dlssd.dll").exists());
        assert!(dlss.join("nvngx_dlss.dll").is_file());
        assert_eq!(find_spec("dlss-nr").unwrap().subdir, "dlss-nr");

        let _ = std::fs::remove_dir_all(&rt);
    }

    fn notice(id: &str, auto: bool) -> SdkUpdateNotice {
        SdkUpdateNotice {
            id: id.into(),
            name: id.into(),
            installed_ver: "a".into(),
            latest_ver: "b".into(),
            can_auto_update: auto,
            release_url: String::new(),
            resolved: None,
        }
    }

    #[test]
    fn auto_update_takes_only_opted_in_pinned_builds_once_and_never_in_game() {
        let n = [notice("streamline", false), notice("dlss", true), notice("mfg", true)];
        let opted = vec!["streamline".to_owned(), "mfg".to_owned()];
        assert_eq!(pick_auto_update(&n, &opted, &[]).map(|(id, _)| id), Some("mfg"));
        assert_eq!(pick_auto_update(&n, &opted, &["mfg".to_owned()]), None);
        assert_eq!(pick_auto_update(&n, &[], &[]), None);
        assert!(may_auto_update(true, false, ActiveTask::Idle));
        assert!(!may_auto_update(false, false, ActiveTask::Idle));
        assert!(!may_auto_update(true, true, ActiveTask::InstallingSdk));
        assert!(!may_auto_update(true, false, ActiveTask::GameRunning));
    }

    #[test]
    fn resolves_github_releases_and_tags_for_sdks() {
        let nr_rels: serde_json::Value = serde_json::from_str(
            r#"[
              {"tag_name":"NR-v0.10.16","draft":false,"prerelease":false,"html_url":"https://github.com/ShyVortex/dlss-unlocked/releases/tag/NR-v0.10.16",
               "assets":[
                 {"name":"dlss-unlocked-core-NR-v0.10.16.zip","browser_download_url":"https://example.invalid/core.zip"},
                 {"name":"dlss-unlocked-standalone-NR-v0.10.16.zip","digest":"sha256:ed1e6a98a686144f419e8b03765d93b50da5c6324c7618eaf00109b3fa6f48af","browser_download_url":"https://example.invalid/standalone.zip"}
               ]}
            ]"#,
        ).unwrap();
        let (nr_res, _) = resolve_release_for_spec(find_spec("dlss-nr").unwrap(), Some(&nr_rels), None).unwrap();
        assert_eq!(nr_res.version, "NR-v0.10.16");
        assert_eq!(nr_res.archive_url.as_deref(), Some("https://example.invalid/standalone.zip"));
        assert_eq!(nr_res.archive_sha256.as_deref(), Some("ed1e6a98a686144f419e8b03765d93b50da5c6324c7618eaf00109b3fa6f48af"));

        let sdl_rels: serde_json::Value = serde_json::from_str(
            r#"[
              {"tag_name":"preview-3.5.2","draft":false,"prerelease":true,"assets":[{"name":"SDL3-3.5.2-win32-x64.zip","browser_download_url":"https://example.invalid/pre.zip"}]},
              {"tag_name":"release-3.4.22","draft":false,"prerelease":false,"assets":[
                 {"name":"SDL3-3.4.22-win32-arm64.zip","browser_download_url":"https://example.invalid/arm.zip"},
                 {"name":"SDL3-3.4.22-win32-x64.zip","browser_download_url":"https://example.invalid/x64.zip"}
              ]}
            ]"#,
        ).unwrap();
        let (sdl_res, _) = resolve_release_for_spec(find_spec("sdl3").unwrap(), Some(&sdl_rels), None).unwrap();
        assert_eq!(sdl_res.version, "3.4.22");
        assert_eq!(sdl_res.release_tag, "release-3.4.22");
        assert_eq!(sdl_res.archive_url.as_deref(), Some("https://example.invalid/x64.zip"));

        let dlss_tags: serde_json::Value = serde_json::from_str(r#"[{"name":"v310.10.0-beta"},{"name":"v310.9.18"}]"#).unwrap();
        let (dlss_res, _) = resolve_release_for_spec(find_spec("dlss").unwrap(), None, Some(&dlss_tags)).unwrap();
        assert_eq!(dlss_res.version, "310.9.18");
        assert_eq!(dlss_res.file_urls[0].0, "nvngx_dlss.dll");
    }

    #[test]
    fn manifest_verifies_updated_sdk_and_reports_installed_version() {
        let rt = std::env::temp_dir().join(format!("mivc-sdk-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&rt);
        let rt_s = rt.display().to_string();
        let sdl_dir = rt.clone();
        std::fs::create_dir_all(&sdl_dir).unwrap();
        std::fs::write(sdl_dir.join("SDL3.dll"), b"new-sdl").unwrap();
        std::fs::write(sdl_dir.join("sdl3-license.txt"), b"lic").unwrap();
        let mut files = BTreeMap::new();
        files.insert("SDL3.dll".into(), sha256_file(&sdl_dir.join("SDL3.dll")).unwrap());
        files.insert("sdl3-license.txt".into(), sha256_file(&sdl_dir.join("sdl3-license.txt")).unwrap());
        save_manifest_record(&rt_s, "sdl3", InstalledSdkRecord {
            version: "3.4.22".into(),
            release_tag: "release-3.4.22".into(),
            installed_at_secs: 0,
            files,
        });
        invalidate_inspection_cache();
        let insp = inspect_one(find_spec("sdl3").unwrap(), &rt_s);
        assert_eq!(insp.status, SdkStatus::Verified);
        assert_eq!(insp.installed_version.as_deref(), Some("3.4.22"));
        assert_eq!(insp.installed_tag.as_deref(), Some("release-3.4.22"));
        remove_sdk("sdl3", &rt_s).unwrap();
        assert!(!manifest_path(&rt_s).exists() || !load_manifest(&rt_s).contains_key("sdl3"));
        let _ = std::fs::remove_dir_all(&rt);
    }

    #[test]
    fn the_github_query_is_due_once_a_day_and_a_bad_stamp_counts_as_due() {
        let now = 1_000_000;
        assert!(online_due(None, now));
        assert!(online_due(Some("garbage"), now));
        assert!(online_due(Some(&(now + 60).to_string()), now));
        assert!(!online_due(Some(&(now - 60).to_string()), now));
        assert!(!online_due(Some(&format!(" {}\r\n", now - ONLINE_EVERY_SECS + 1)), now));
        assert!(online_due(Some(&(now - ONLINE_EVERY_SECS).to_string()), now));
    }

    #[test]
    fn a_local_check_keeps_github_notices_and_a_mismatch_replaces_them() {
        let prev = [notice("streamline", false), notice("dlss", true)];
        let merged = merge_notices(vec![notice("mfg", true)], None, &prev);
        let ids: Vec<_> = merged.iter().map(|n| (n.id.as_str(), n.can_auto_update)).collect();
        assert_eq!(ids, [("mfg", true), ("streamline", false)]);
        let merged = merge_notices(vec![notice("streamline", true)], None, &prev);
        assert_eq!(merged.len(), 1);
        assert!(merged[0].can_auto_update);
        let merged = merge_notices(Vec::new(), Some(vec![notice("mfg", false)]), &prev);
        assert_eq!(merged.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["mfg"]);
    }

    #[test]
    fn a_failed_swap_leaves_the_installed_files_untouched() {
        let root = std::env::temp_dir().join(format!("mivc-sdk-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (stage, dest) = (root.join("stage"), root.join("dest"));
        std::fs::create_dir_all(stage.join("sub")).unwrap();
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("a.dll"), b"old").unwrap();
        std::fs::write(stage.join("a.dll"), b"new").unwrap();
        assert!(swap_in(&stage, &dest, &["a.dll", "missing.dll"]).is_err());
        assert_eq!(std::fs::read(dest.join("a.dll")).unwrap(), b"old");
        assert!(!dest.join("a.dll.mivc-new").exists());
        std::fs::write(stage.join("sub/b.dll"), b"b").unwrap();
        swap_in(&stage, &dest, &["a.dll", "sub/b.dll"]).unwrap();
        assert_eq!(std::fs::read(dest.join("a.dll")).unwrap(), b"new");
        assert_eq!(std::fs::read(dest.join("sub/b.dll")).unwrap(), b"b");
        assert!(!dest.join("a.dll.mivc-new").exists() && !dest.join("sub/b.dll.mivc-new").exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
