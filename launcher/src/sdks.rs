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

#[derive(Clone, Debug)]
pub struct SdkInspection {
    pub status: SdkStatus,
    pub missing: Vec<String>,
    pub mismatched: Vec<String>,
    pub installed_bytes: u64,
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
}

#[derive(Clone, Debug, Default)]
pub struct SdkUpdateState {
    pub checking: bool,
    pub checked_once: bool,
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
        release_tag: "",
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
        release_tag: "",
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
        version: "310.9.16",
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
        version: "310.9.16",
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
        release_tag: "",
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

struct CachedHashEntry {
    len: u64,
    modified: Option<SystemTime>,
    sha256: String,
}

struct SdkInspectSnapshot {
    runtime_dir: String,
    updated_at: Instant,
    invalidated: bool,
    map: BTreeMap<&'static str, SdkInspection>,
}

static FILE_HASH_CACHE: Mutex<BTreeMap<PathBuf, CachedHashEntry>> = Mutex::new(BTreeMap::new());
static SDK_INSPECT_CACHE: Mutex<Option<SdkInspectSnapshot>> = Mutex::new(None);
static SDK_INSPECT_REFRESHING: AtomicBool = AtomicBool::new(false);

fn cached_sha256_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let len = meta.len();
    let modified = meta.modified().ok();
    if let Some(hit) = FILE_HASH_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        && hit.len == len
        && hit.modified == modified
    {
        return Ok(hit.sha256.clone());
    }
    let sha = sha256_file(path).map_err(|e| e.to_string())?;
    FILE_HASH_CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(
        path.to_path_buf(),
        CachedHashEntry {
            len,
            modified,
            sha256: sha.clone(),
        },
    );
    Ok(sha)
}

/// Invalidates the UI SDK inspection cache so the next frame refreshes SHA-256 statuses off-thread.
pub fn invalidate_inspection_cache() {
    if let Some(snap) = SDK_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        snap.invalidated = true;
    }
}

/// Fast metadata-only existence inspection for immediate first-frame UI render without stalling on disk I/O.
fn inspect_all_fast(runtime_dir: &str) -> BTreeMap<&'static str, SdkInspection> {
    CATALOG
        .iter()
        .map(|spec| {
            let folder = sdk_folder(spec, runtime_dir);
            let exists = match spec.id {
                "dlss-int8" => crate::sm86::NEEDED.iter().all(|f| crate::sm86::dir(runtime_dir).join(f).is_file()),
                "xess" => crate::xess::FILES.iter().all(|(_, f)| crate::xess::dir(runtime_dir).join(f).is_file()),
                _ => spec.files.iter().all(|f| folder.join(f.target_name).is_file()),
            };
            let insp = SdkInspection {
                status: if exists { SdkStatus::Verified } else { SdkStatus::NotInstalled },
                missing: if exists { Vec::new() } else { spec.files.iter().map(|f| f.target_name.to_owned()).collect() },
                mismatched: Vec::new(),
                installed_bytes: 0,
                folder,
            };
            (spec.id, insp)
        })
        .collect()
}

/// Non-blocking cached SDK inspection for 60 FPS UI rendering; triggers SHA-256 verification off-thread when stale.
pub fn inspect_all_cached(runtime_dir: &str, ctx: Option<&egui::Context>) -> BTreeMap<&'static str, SdkInspection> {
    let mut initial_snapshot = None;
    {
        let guard = SDK_INSPECT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snap) = guard.as_ref()
            && snap.runtime_dir == runtime_dir
        {
            if !snap.invalidated && snap.updated_at.elapsed() < Duration::from_secs(3) {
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
            }
        });
    }

    initial_snapshot.unwrap_or_else(|| inspect_all_fast(runtime_dir))
}

/// Inspects on-disk presence and SHA-256 verification for every SDK in the catalog.
pub fn inspect_all(runtime_dir: &str) -> BTreeMap<&'static str, SdkInspection> {
    CATALOG.iter().map(|s| (s.id, inspect_one(s, runtime_dir))).collect()
}

pub fn inspect_one(spec: &SdkSpec, runtime_dir: &str) -> SdkInspection {
    if spec.id == "dlss-int8" {
        let dir = crate::sm86::dir(runtime_dir);
        let mut missing = Vec::new();
        let mut bytes = 0u64;
        for f in crate::sm86::NEEDED {
            let p = dir.join(f);
            if let Ok(m) = std::fs::metadata(&p) {
                bytes += m.len();
            } else {
                missing.push((*f).to_owned());
            }
        }
        return SdkInspection {
            status: if missing.is_empty() { SdkStatus::Verified } else { SdkStatus::NotInstalled },
            missing,
            mismatched: Vec::new(),
            installed_bytes: bytes,
            folder: dir,
        };
    }
    if spec.id == "xess" {
        let dir = crate::xess::dir(runtime_dir);
        let mut missing = Vec::new();
        let mut bytes = 0u64;
        for (_, f) in crate::xess::FILES {
            let p = dir.join(f);
            if let Ok(m) = std::fs::metadata(&p) {
                bytes += m.len();
            } else {
                missing.push((*f).to_owned());
            }
        }
        return SdkInspection {
            status: if missing.is_empty() { SdkStatus::Verified } else { SdkStatus::NotInstalled },
            missing,
            mismatched: Vec::new(),
            installed_bytes: bytes,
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
    let mut bytes = 0u64;
    let mut active_folder = primary.clone();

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
            continue;
        };

        if let Ok(m) = std::fs::metadata(&path) {
            bytes += m.len();
        }
        if let Ok(got) = cached_sha256_file(&path)
            && !got.eq_ignore_ascii_case(f.sha256)
        {
            mismatched.push(f.target_name.to_owned());
        }
    }

    let status = if !missing.is_empty() {
        SdkStatus::NotInstalled
    } else if !mismatched.is_empty() {
        SdkStatus::UpdateAvailable
    } else {
        SdkStatus::Verified
    };

    SdkInspection {
        status,
        missing,
        mismatched,
        installed_bytes: bytes,
        folder: active_folder,
    }
}

/// Removes only the pinned files owned by `spec` (preserving shared folders such as `dlss\`).
pub fn remove_sdk(id: &str, runtime_dir: &str) -> Result<(), String> {
    match id {
        "dlss-int8" => return crate::sm86::remove(runtime_dir),
        "xess" => return crate::xess::remove(runtime_dir),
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
    invalidate_inspection_cache();
    Ok(())
}

/// Fetches, checks and stages `spec` in a temp folder, then swaps it in; a failure keeps the old files.
fn install_blocking(spec: &SdkSpec, runtime_dir: &str, job: &mut Job) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!("MiamiViceSdk_{}", spec.id));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| format!("Creating {}: {e}", tmp.display()))?;
    let result = stage_and_swap(spec, &sdk_folder(spec, runtime_dir), &tmp, job);
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn stage_and_swap(spec: &SdkSpec, dest: &Path, tmp: &Path, job: &mut Job) -> Result<String, String> {
    let stage = tmp.join("stage");
    std::fs::create_dir_all(&stage).map_err(|e| format!("Creating {}: {e}", stage.display()))?;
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
    }
    job.check()?;
    job.stage(Stage::Install, format!("{} files", spec.files.len()));
    let names: Vec<&str> = spec.files.iter().map(|f| f.target_name).collect();
    swap_in(&stage, dest, &names)?;
    Ok(format!("{} {} installed & verified.", spec.name, spec.version))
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
         $e = $z.GetEntry($n); if (-not $e) {{ exit 5 }}; \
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

/// Downloads, verifies SHA-256 checksums, and installs a single catalog SDK.
pub fn spawn_install_sdk(id: &'static str, runtime_dir: String, worker: Arc<Mutex<WorkerState>>) {
    if id == "dlss-int8" {
        crate::sm86::spawn_fetch(runtime_dir, worker);
        return;
    }
    if id == "xess" {
        crate::xess::spawn_fetch(runtime_dir, worker);
        return;
    }
    let Some(spec) = find_spec(id) else {
        return;
    };
    let label = format!("{} {}", spec.name, spec.version);
    if !crate::download::claim_worker(&worker, &label) {
        return;
    }
    std::thread::spawn(move || {
        let mut job = crate::download::worker_job(&label, &worker);
        let r = install_blocking(spec, &runtime_dir, &mut job);
        let msg = match job.finish(r) {
            Ok(m) | Err(m) => m,
        };
        invalidate_inspection_cache();
        worker.lock().unwrap_or_else(|e| e.into_inner()).toast_pending = Some(msg.clone());
        crate::download::release_worker(&worker, "sdk", &msg);
    });
}

/// Installs or refreshes all Core SDKs in sequence, one job card each; a cancel stops the rest.
pub fn spawn_install_core_sdks(runtime_dir: String, worker: Arc<Mutex<WorkerState>>) {
    let ids: Vec<&'static str> = CATALOG
        .iter()
        .filter(|s| s.section == SdkSection::Core)
        .map(|s| s.id)
        .collect();
    spawn_install_sdks(ids, runtime_dir, worker);
}

/// Installs or refreshes the selected SDKs in sequence, one job card each; a cancel stops the rest.
pub fn spawn_install_sdks(ids: Vec<&'static str>, runtime_dir: String, worker: Arc<Mutex<WorkerState>>) {
    if ids.is_empty() || !crate::download::claim_worker(&worker, "Selected SDKs") {
        return;
    }
    std::thread::spawn(move || {
        let specs: Vec<&'static SdkSpec> = CATALOG.iter().filter(|s| ids.contains(&s.id)).collect();
        let mut ok_count = 0usize;
        let mut errs = Vec::new();
        for spec in &specs {
            if inspect_one(spec, &runtime_dir).status == SdkStatus::Verified {
                ok_count += 1;
                continue;
            }
            let mut job = crate::download::worker_job(&format!("{} {}", spec.name, spec.version), &worker);
            let r = install_blocking(spec, &runtime_dir, &mut job);
            let stop = job.stopped();
            match job.finish(r) {
                Ok(m) => {
                    ok_count += 1;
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
            format!("All {ok_count} Core SDKs verified.")
        } else {
            format!("{ok_count}/{} SDKs ready · {}", specs.len(), errs[0])
        };
        invalidate_inspection_cache();
        worker.lock().unwrap_or_else(|e| e.into_inner()).toast_pending = Some(summary.clone());
        crate::download::release_worker(&worker, "sdk", &summary);
    });
}

fn fetch_latest_tag(repo: &str) -> Option<(String, String)> {
    let api = format!("https://api.github.com/repos/{repo}/releases/latest");
    let out = quiet(
        Command::new("curl.exe")
            .args([
                "-sSL",
                "--max-time",
                "6",
                "-H",
                concat!("User-Agent: MiamiViceLauncher/", env!("CARGO_PKG_VERSION")),
                "-H",
                "Accept: application/vnd.github+json",
            ])
            .arg(&api),
    )
    .output()
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let tag = val.get("tag_name")?.as_str()?.trim().to_owned();
    let html_url = val
        .get("html_url")
        .and_then(|u| u.as_str())
        .unwrap_or("")
        .to_owned();
    Some((tag, html_url))
}

fn normalize_tag(t: &str) -> &str {
    t.trim().trim_start_matches(['v', 'V'])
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
    std::thread::spawn(move || {
        let inspections = inspect_all(&runtime_dir);
        let local = local_notices(&inspections);
        let remote = online.then(|| {
            let r = remote_notices(&inspections);
            let _ = std::fs::write(stamp_path(&runtime_dir), now_secs().to_string());
            r
        });
        let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
        st.notices = merge_notices(local, remote, &st.notices);
        st.checked_once = true;
        st.checking = false;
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
        })
        .collect()
}

/// Newer GitHub tags than the pinned one; never auto-installed, since no verified hash exists.
fn remote_notices(inspections: &BTreeMap<&'static str, SdkInspection>) -> Vec<SdkUpdateNotice> {
    let mut checked: BTreeMap<&'static str, Option<(String, String)>> = BTreeMap::new();
    let mut out = Vec::new();
    for spec in &CATALOG {
        let verified = inspections.get(spec.id).is_some_and(|i| i.status == SdkStatus::Verified);
        if !verified || spec.release_tag.is_empty() {
            continue;
        }
        let latest = checked.entry(spec.repo).or_insert_with(|| fetch_latest_tag(spec.repo));
        if let Some((tag, url)) = latest
            && !normalize_tag(tag).eq_ignore_ascii_case(normalize_tag(spec.release_tag))
        {
            out.push(SdkUpdateNotice {
                id: spec.id.to_owned(),
                name: spec.name.to_owned(),
                installed_ver: spec.version.to_owned(),
                latest_ver: tag.clone(),
                can_auto_update: false,
                release_url: url.clone(),
            });
        }
    }
    out
}

/// A local-only check keeps the last GitHub notices; a local mismatch replaces a remote one.
fn merge_notices(
    local: Vec<SdkUpdateNotice>,
    remote: Option<Vec<SdkUpdateNotice>>,
    previous: &[SdkUpdateNotice],
) -> Vec<SdkUpdateNotice> {
    let mut kept = remote.unwrap_or_else(|| previous.iter().filter(|n| !n.can_auto_update).cloned().collect());
    kept.retain(|n| !local.iter().any(|l| l.id == n.id));
    let mut out = local;
    out.extend(kept);
    out
}

fn may_auto_update(master: bool, busy: bool, task: ActiveTask) -> bool {
    master && !busy && task != ActiveTask::GameRunning
}

/// The next opted-in, hash-pinned update not yet tried this session.
fn pick_auto_update(notices: &[SdkUpdateNotice], opted: &[String], tried: &[String]) -> Option<&'static str> {
    notices
        .iter()
        .filter(|n| n.can_auto_update && opted.contains(&n.id) && !tried.contains(&n.id))
        .find_map(|n| find_spec(&n.id))
        .map(|s| s.id)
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
    if let Some(id) = pick_auto_update(&notices, &cfg.sdk_auto_update_ids, &tried) {
        tried.push(id.to_owned());
        drop(tried);
        RECHECK.store(true, Ordering::Release);
        spawn_install_sdk(id, cfg.runtime_dir.clone(), Arc::clone(worker));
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
        }
    }

    #[test]
    fn auto_update_takes_only_opted_in_pinned_builds_once_and_never_in_game() {
        let n = [notice("streamline", false), notice("dlss", true), notice("mfg", true)];
        let opted = vec!["streamline".to_owned(), "mfg".to_owned()];
        assert_eq!(pick_auto_update(&n, &opted, &[]), Some("mfg"));
        assert_eq!(pick_auto_update(&n, &opted, &["mfg".to_owned()]), None);
        assert_eq!(pick_auto_update(&n, &[], &[]), None);
        assert!(may_auto_update(true, false, ActiveTask::Idle));
        assert!(!may_auto_update(false, false, ActiveTask::Idle));
        assert!(!may_auto_update(true, true, ActiveTask::InstallingSdk));
        assert!(!may_auto_update(true, false, ActiveTask::GameRunning));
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
