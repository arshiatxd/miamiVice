//! The console's DirectStorage (`XCRDAPI.dll`): a factory that opens files
//! and creates request queues and status arrays the title polls. Its
//! interfaces have grown since 2020 (new interface ids, new slots); the
//! slots here are the ones the title calls, read from its call
//! sites. Slots nobody has needed yet log their offset.
//!
//! Submitted requests of every queue run on one pool of workers, as the
//! console's hardware runs them: in parallel, started in queue order,
//! queues served by weighted round robin over their priorities (about 10x
//! per level, counted in bytes), with at most the staging buffer's worth of
//! compressed source in flight. Each request reads its source (a file or
//! memory), inflates zlib data and/or unpacks BCPack data, and writes the
//! destination, an address (a request whose destination is physical pages
//! fails, [`execute`]). Completion is what stays
//! in order: a status entry is written once every request enqueued before
//! it on its queue has finished, with the first failure (in queue order)
//! since the previous status entry, or success.
//!
//! A BCPack request from a file is served from the decoded-result store
//! when it holds the same request's bytes, and its decoded bytes are kept
//! there when not ([`store`]); every other request is decoded.
//! Diagnostics builds count the requests and their time ([`stats`]).
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::{CStr, c_char, c_void};
use std::fs::OpenOptions;
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use mivc_formats::bcpack::{self, Tables};
use mivc_gpu::mips::Destination;

mod destinations;
pub mod layout;
mod prefetch;
pub mod unpacked;
mod stats;
mod store;

use stats::{Phase, Served, Stamp};

use super::xasync::{E_INVALIDARG, E_NOTIMPL, E_PENDING};
use super::xgameruntime::{Guid, HRESULT, Methods, Object, S_OK, add_ref, missing, put};
use crate::{HleModule, hle_export};

/// The factory interface the title asks for.
const FACTORY: Guid = Guid::new(
    0x6295_9d11,
    0xd45f,
    0x4884,
    [0xa0, 0xa3, 0xf7, 0x86, 0x2e, 0xa2, 0x43, 0xae],
);
const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_HANDLE_EOF)`: the source ends early.
const END_OF_FILE: HRESULT = 0x8007_0026_u32 as i32;
/// `HRESULT_FROM_WIN32(ERROR_INVALID_DATA)`: a bad compressed stream.
const INVALID_DATA: HRESULT = 0x8007_000D_u32 as i32;

type Out = *mut *mut c_void;

static FACTORY_OBJECT: Object = Object::new("dstorage factory", &FACTORY_VTABLE);

pub extern "system" fn DStorageGetFactory(iid: *const Guid, out: Out) -> HRESULT {
    // SAFETY: the title passes a GUID (null tolerated).
    match unsafe { iid.as_ref() } {
        Some(&iid) if iid == FACTORY => {
            put(out, std::ptr::from_ref(&FACTORY_OBJECT).cast_mut().cast())
        }
        iid => {
            tracing::warn!(iid = ?iid.map(Guid::to_string), "DStorageGetFactory: unknown interface");
            E_NOINTERFACE
        }
    }
}

/// One of our objects with state: the runtime's object header (method
/// table first), a reference count, then `T`.
#[repr(C)]
struct Instance<T> {
    base: Object,
    refs: AtomicU32,
    state: T,
}

impl<T> Instance<T> {
    fn create(base: Object, state: T) -> *mut c_void {
        Box::into_raw(Box::new(Instance {
            base,
            refs: AtomicU32::new(1),
            state,
        }))
        .cast()
    }
}

extern "system" fn add_ref_instance<T>(this: *const Instance<T>) -> u32 {
    // SAFETY: an instance we created and the title still holds.
    unsafe { &*this }.refs.fetch_add(1, Ordering::Relaxed) + 1
}

extern "system" fn release<T>(this: *mut Instance<T>) -> u32 {
    // SAFETY: as above.
    let left = unsafe { &*this }.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference; created by `Instance::create`.
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

fn iid_text(iid: *const Guid) -> String {
    // SAFETY: the title passes a GUID (null tolerated).
    unsafe { iid.as_ref() }.map_or_else(|| "null".into(), Guid::to_string)
}

/// `HRESULT_FROM_WIN32` of a host error.
fn from_win32(error: &std::io::Error) -> HRESULT {
    error
        .raw_os_error()
        .map_or(E_INVALIDARG, |e| (0x8007_0000 | (e as u32 & 0xffff)) as i32)
}

// The factory.

type Factory = *const Object;

const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
const FILE_FLAG_RANDOM_ACCESS: u32 = 0x1000_0000;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const HDD_MERGE_MAX_SPAN: u64 = 8 << 20;
const HDD_PLAY_MERGE_MAX_SPAN: u64 = 1 << 20;
const HDD_CUTSCENE_MERGE_MAX_SPAN: u64 = 4 << 20;
const HDD_STAGING: u64 = 64 << 20;
const SEQ_MAX_REQ: usize = 1 << 20;
const SEQ_WINDOW_BYTES: usize = 2 << 20;
const SEQ_CUTSCENE_WINDOW_BYTES: usize = 4 << 20;
const SEQ_FORWARD_GAP: u64 = 64 << 10;

static ROTATIONAL_VOLUME_SEEN: AtomicBool = AtomicBool::new(false);

fn parse_hdd_override(raw: Option<&str>) -> Option<bool> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return None;
    }
    if matches!(trimmed.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on") {
        return Some(true);
    }
    if matches!(trimmed.to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off") {
        return Some(false);
    }
    None
}

fn hdd_override() -> Option<bool> {
    static OVERRIDE: OnceLock<Option<bool>> = OnceLock::new();
    *OVERRIDE.get_or_init(|| {
        [
            "MIVC_DSTORAGE_HDD_MODE",
            "MIAMIVICE_DSTORAGE_HDD_MODE",
            "MIVC_DSTORAGE_HDD",
            "LARP_DSTORAGE_HDD_MODE",
            "LARP_DSTORAGE_HDD",
            "MIVC_DSTORAGE_HDD_ELEVATOR",
        ]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find_map(|v| parse_hdd_override(Some(&v)))
    })
}

static WORLD_ENTERED: AtomicBool = AtomicBool::new(false);

/// Whether HDD mode's disk handling (drive permits, the overlapped queue,
/// sorted and merged reads, sequential read-ahead) is restricted to initial
/// boot loading only. Off by default now that audio and cutscene priority
/// tiers isolate real-time streams from world texture reads; set
/// `MIVC_HDD_LOAD_ONLY=1` to restore load-only behavior.
fn hdd_load_only() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        // `mivc_core::env` also looks up the `LARP_` name.
        parse_load_only(mivc_core::env("MIVC_HDD_LOAD_ONLY").ok().as_deref())
    })
}

fn parse_load_only(raw: Option<&str>) -> bool {
    matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "on" | "true" | "yes")
    )
}

fn parse_default_on(raw: Option<&str>) -> bool {
    !matches!(
        raw.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("0" | "off" | "false" | "no")
    )
}

/// The world is in and HDD mode is restricted to initial loading only.
pub(crate) fn hdd_play_phase() -> bool {
    WORLD_ENTERED.load(Ordering::Relaxed) && hdd_load_only()
}

/// Whether the 3D world has been entered (used to bound play-phase merge spans
/// so world texture batches never stall real-time audio).
pub(crate) fn world_entered() -> bool {
    WORLD_ENTERED.load(Ordering::Relaxed)
}

/// Called once, at the world's first frame (`prefetch::mark_3d_entered`).
pub(crate) fn enter_play_phase() {
    if WORLD_ENTERED.swap(true, Ordering::AcqRel) || !hdd_mode() {
        return;
    }
    if hdd_load_only() {
        tracing::info!("mivc: hdd mode: world entered, disk reads now run as with HDD mode off (MIVC_HDD_LOAD_ONLY=1)");
    } else {
        tracing::info!("mivc: hdd mode: world entered, priority HDD scheduling and read-ahead active during play & cutscenes");
    }
}

pub(crate) fn hdd_mode() -> bool {
    hdd_override().unwrap_or_else(|| ROTATIONAL_VOLUME_SEEN.load(Ordering::Relaxed))
}

/// Whether `path` names one of the title's real-time audio archives (`audio*.rpf`
/// or `*.awc`). `movies.rpf` is classified separately via [`is_cutscene_archive`]
/// so cutscene video streams receive sequential read-ahead and coalescing.
pub(crate) fn is_audio_archive(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    (name.starts_with("audio") && name.ends_with(".rpf")) || name.ends_with(".awc")
}

/// Whether `path` names a Bink/movie container (`movies.rpf` or `*.bik`).
pub(crate) fn is_movie_archive(path: &str) -> bool {
    let name = path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    name == "movies.rpf" || name.ends_with(".bik")
}

/// Whether `path` names a cutscene or movie archive (`movies.rpf`, `*.bik`,
/// `cuts*.rpf`, `cutscene*.rpf`, or inside `\cutscenes\` / `\cuts\`).
pub(crate) fn is_cutscene_archive(path: &str) -> bool {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    let name = lower.rsplit('\\').next().unwrap_or(&lower);
    is_movie_archive(name)
        || ((name.starts_with("cuts") || name.starts_with("cutscene")) && name.ends_with(".rpf"))
        || lower.contains("\\cutscenes\\")
        || lower.contains("\\cuts\\")
}

/// Whether HDD mode leaves the audio archives alone: our DirectStorage
/// opens of them get no read-ahead flag, are not treated as HDD batch/store
/// targets, and bypass `MergedRead` so sound reads never wait behind batch
/// reads. On unless `MIVC_HDD_AUDIO_PLAIN=0` (or `LARP_HDD_AUDIO_PLAIN=0`).
fn hdd_audio_plain() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| parse_default_on(mivc_core::env("MIVC_HDD_AUDIO_PLAIN").ok().as_deref()))
}

/// Whether a file opened through DirectStorage gets direct non-batched audio handling.
fn audio_reads_plain(audio: bool, plain: bool) -> bool {
    audio && plain
}

fn request_is_audio(request: &Request) -> bool {
    if request.options & (MEMORY_SOURCE | PAGE_DESTINATION) != 0 || request.source.is_null() {
        return false;
    }
    // SAFETY: a file object we created; the title keeps it open until completion.
    unsafe { &*request.source.cast::<Instance<File>>() }.state.audio
}

fn request_is_cutscene(request: &Request) -> bool {
    if request.options & (MEMORY_SOURCE | PAGE_DESTINATION) != 0 || request.source.is_null() {
        return false;
    }
    // SAFETY: a file object we created; the title keeps it open until completion.
    unsafe { &*request.source.cast::<Instance<File>>() }.state.cutscene
}

/// Gives `file`'s reads the low I/O priority hint. For background reads
/// (the startup warm read and the prefetcher) that must not hold up the
/// title's own reads from the same disk.
pub(crate) fn lower_io_priority(file: &std::fs::File) {
    #[repr(C)]
    struct PriorityHint {
        priority: i32,
    }
    /// `FileIoPriorityHintInfo` and `IoPriorityHintLow`.
    const FILE_IO_PRIORITY_HINT_INFO: i32 = 12;
    const IO_PRIORITY_HINT_LOW: i32 = 1;
    let hint = PriorityHint { priority: IO_PRIORITY_HINT_LOW };
    // SAFETY: `file` is an open handle; `hint` is a FILE_IO_PRIORITY_HINT_INFO of the size passed.
    unsafe {
        windows_sys::Win32::Storage::FileSystem::SetFileInformationByHandle(
            file.as_raw_handle(),
            FILE_IO_PRIORITY_HINT_INFO,
            std::ptr::from_ref(&hint).cast(),
            size_of::<PriorityHint>() as u32,
        );
    }
}

fn request_is_rotational(request: &Request) -> bool {
    if request.options & (MEMORY_SOURCE | PAGE_DESTINATION) != 0 || request.source.is_null() {
        return false;
    }
    // SAFETY: a file object we created; the title keeps it open until completion.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .rotational
}

fn volume_device_path_from_file_path(path: &str) -> Option<String> {
    let stripped = path.strip_prefix(r"\\?\").unwrap_or(path);
    let bytes = stripped.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!(r"\\.\{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

#[cfg(windows)]
fn final_path_from_handle(file: &std::fs::File) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let handle = file.as_raw_handle();
    // SAFETY: `handle` is an open handle owned by `file`.
    let needed = unsafe { GetFinalPathNameByHandleW(handle, std::ptr::null_mut(), 0, 0) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u16; needed as usize];
    // SAFETY: `buf` holds `needed` UTF-16 code units as queried above.
    let written = unsafe { GetFinalPathNameByHandleW(handle, buf.as_mut_ptr(), needed, 0) };
    if written == 0 || written as usize >= buf.len() {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..written as usize]))
}

#[cfg(not(windows))]
fn final_path_from_handle(_file: &std::fs::File) -> Option<String> {
    None
}

#[cfg(windows)]
fn query_volume_seek_penalty(volume_device: &str) -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;
    use windows_sys::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
        STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
    };

    let wide: Vec<u16> = volume_device.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated; access `0` opens a metadata-only device handle.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut desc = DEVICE_SEEK_PENALTY_DESCRIPTOR {
        Version: 0,
        Size: 0,
        IncursSeekPenalty: false,
    };
    let mut returned = 0u32;
    // SAFETY: `handle` is open and both query and output structs are stack-pinned and sized.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            std::ptr::from_ref(&query).cast(),
            size_of_val(&query) as u32,
            std::ptr::from_mut(&mut desc).cast(),
            size_of_val(&desc) as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    // SAFETY: `handle` was returned by `CreateFileW` above.
    unsafe {
        CloseHandle(handle);
    }
    (ok != 0 && returned as usize >= size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>())
        .then_some(desc.IncursSeekPenalty)
}

#[cfg(not(windows))]
fn query_volume_seek_penalty(_volume_device: &str) -> Option<bool> {
    None
}

fn volume_incurs_seek_penalty(volume_device: &str) -> Option<bool> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<bool>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&cached) = cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(volume_device)
    {
        return cached;
    }
    let result = query_volume_seek_penalty(volume_device);
    if result == Some(true) {
        tracing::info!(
            volume = volume_device,
            "dstorage: rotational volume detected, enabling per-file HDD scheduling"
        );
    }
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(volume_device.to_string(), result);
    result
}

fn classify_path_rotational(
    final_path: Option<&str>,
    override_flag: Option<bool>,
    probe: impl FnOnce(&str) -> Option<bool>,
) -> bool {
    if let Some(forced) = override_flag {
        return forced;
    }
    final_path
        .and_then(volume_device_path_from_file_path)
        .and_then(|vol| probe(&vol))
        .unwrap_or(false)
}

pub(super) fn path_is_rotational(path: &std::path::Path) -> bool {
    let override_flag = hdd_override();
    if override_flag == Some(false) {
        return false;
    }
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    classify_path_rotational(abs.to_str(), override_flag, volume_incurs_seek_penalty)
}

pub(super) fn should_yield_background_io() -> bool {
    audio_streaming() || cutscene_streaming()
}

fn open_overlapped_file(path: &str, sequential: bool) -> Option<std::fs::File> {
    if hdd_overlapped_qd() == 0 {
        return None;
    }
    let extra = if sequential && hdd_open_flags() == 0 {
        FILE_FLAG_SEQUENTIAL_SCAN
    } else {
        hdd_open_flags()
    };
    OpenOptions::new()
        .read(true)
        .share_mode(1 | 2 | 4)
        .custom_flags(FILE_FLAG_OVERLAPPED | extra)
        .open(path)
        .ok()
}

fn configure_hdd_on_open(
    file: &std::fs::File,
    host_path: &str,
    name: &str,
    sequential: bool,
) -> (bool, Option<std::fs::File>) {
    let override_flag = hdd_override();
    if override_flag == Some(false) {
        return (false, None);
    }
    let final_path =
        final_path_from_handle(file).or_else(|| (!host_path.is_empty()).then(|| host_path.to_owned()));
    let rotational = classify_path_rotational(
        final_path.as_deref(),
        override_flag,
        volume_incurs_seek_penalty,
    );
    if !rotational {
        return (false, None);
    }
    ROTATIONAL_VOLUME_SEEN.store(true, Ordering::Relaxed);
    mivc_gpu::mips::set_slow_drive();
    let ov_target = if !host_path.is_empty() {
        Some(host_path)
    } else {
        final_path.as_deref()
    };
    let overlapped = ov_target.and_then(|p| open_overlapped_file(p, sequential));
    tracing::debug!(
        file = name,
        overlapped = overlapped.is_some(),
        sequential,
        "dstorage: rotational file configured"
    );
    (true, overlapped)
}

fn hdd_concurrency() -> usize {
    static CONC: OnceLock<usize> = OnceLock::new();
    *CONC.get_or_init(|| {
        ["MIVC_DSTORAGE_HDD_CONCURRENCY", "LARP_DSTORAGE_HDD_CONCURRENCY"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|s| s.trim().parse::<usize>().ok())
            .map(|n| n.clamp(1, 8))
            .unwrap_or(2)
    })
}

fn hdd_open_flags() -> u32 {
    static FLAGS: OnceLock<u32> = OnceLock::new();
    *FLAGS.get_or_init(|| {
        let raw = ["MIVC_DSTORAGE_HDD_FLAGS", "LARP_DSTORAGE_HDD_FLAGS"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .next();
        match raw.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("rand" | "random") => FILE_FLAG_RANDOM_ACCESS,
            Some("seq" | "sequential") => FILE_FLAG_SEQUENTIAL_SCAN,
            _ => 0,
        }
    })
}

fn hdd_merge_gap_bytes() -> u64 {
    static GAP: OnceLock<u64> = OnceLock::new();
    *GAP.get_or_init(|| {
        let kb = ["MIVC_DSTORAGE_HDD_MERGE_GAP_KB", "LARP_DSTORAGE_HDD_MERGE_GAP_KB"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(256);
        kb.saturating_mul(1024)
    })
}

fn hdd_overlapped_qd() -> usize {
    static QD: OnceLock<usize> = OnceLock::new();
    *QD.get_or_init(|| {
        ["MIVC_DSTORAGE_HDD_OVERLAPPED_QD", "LARP_DSTORAGE_HDD_OVERLAPPED_QD"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|s| s.trim().parse::<usize>().ok())
            .map(|n| n.clamp(0, 63))
            .unwrap_or(6)
    })
}

// --- HDD Priority Tiers & Guards ---

/// Strict HDD I/O priority tiers (higher value = higher priority).
/// Audio banks never starve; cutscene/movie/high-priority queues preempt
/// normal asset reads and background world mip texture streaming.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum HddTier {
    Background = 0,
    Mip = 1,
    Normal = 2,
    Cutscene = 3,
    Audio = 4,
}

fn hdd_tier_for(audio: bool, cutscene: bool, lane_class: usize, is_mip: bool) -> HddTier {
    if audio {
        HddTier::Audio
    } else if cutscene || lane_class >= 2 {
        HddTier::Cutscene
    } else if is_mip {
        HddTier::Mip
    } else if lane_class >= 1 {
        HddTier::Normal
    } else {
        HddTier::Background
    }
}

static HDD_IO_LOCK: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
static HDD_IO_ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn hdd_io_active() -> bool {
    HDD_IO_ACTIVE.load(Ordering::Acquire) > 0
}

pub(crate) struct HddIoPermit;
impl HddIoPermit {
    pub(crate) fn acquire() -> Option<Self> {
        Self::acquire_rotational(hdd_mode())
    }

    pub(crate) fn acquire_rotational(rotational: bool) -> Option<Self> {
        Self::acquire_for(rotational, false)
    }

    /// Bounds concurrent non-audio HDD reads during loading and whenever audio or
    /// cutscenes stream so real-time audio and cutscene reads never stall behind
    /// queued world/texture seeks.
    pub(crate) fn acquire_for(rotational: bool, audio: bool) -> Option<Self> {
        let tier = if audio { HddTier::Audio } else { HddTier::Background };
        Self::acquire_for_tier(rotational, tier)
    }

    pub(crate) fn acquire_for_tier(rotational: bool, tier: HddTier) -> Option<Self> {
        if tier == HddTier::Audio || !rotational {
            return None;
        }
        let sound_streaming = audio_streaming();
        let cutscene_active = cutscene_streaming();
        if hdd_play_phase() && !sound_streaming && !cutscene_active {
            return None;
        }
        let limit = || {
            permit_limit_for(
                hdd_concurrency(),
                tier,
                audio_streaming(),
                cutscene_streaming(),
            )
        };
        let (mtx, cv) = HDD_IO_LOCK.get_or_init(|| (Mutex::new(0), Condvar::new()));
        let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= limit() {
            active = cv.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        *active += 1;
        HDD_IO_ACTIVE.fetch_add(1, Ordering::AcqRel);
        Some(Self)
    }
}
impl Drop for HddIoPermit {
    fn drop(&mut self) {
        HDD_IO_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        if let Some((mtx, cv)) = HDD_IO_LOCK.get() {
            let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
            *active = active.saturating_sub(1);
            // All: an audio or cutscene read may go where a waiting texture read may not.
            cv.notify_all();
        }
    }
}

/// Slots [`HddIoPermit`] allows: one more for an audio archive read, and
/// no more than [`OTHER_READS_DURING_AUDIO`] for lower-tier reads while sound
/// or cutscenes stream.
#[cfg(test)]
fn permit_limit(concurrency: usize, audio: bool, sound_streaming: bool) -> usize {
    let tier = if audio { HddTier::Audio } else { HddTier::Normal };
    permit_limit_for(concurrency, tier, sound_streaming, false)
}

fn permit_limit_for(
    concurrency: usize,
    tier: HddTier,
    sound_streaming: bool,
    cutscene_active: bool,
) -> usize {
    match tier {
        HddTier::Audio => concurrency + 1,
        HddTier::Cutscene => {
            if sound_streaming {
                concurrency.min(OTHER_READS_DURING_AUDIO).max(1)
            } else {
                concurrency
            }
        }
        HddTier::Normal | HddTier::Mip | HddTier::Background => {
            if sound_streaming || cutscene_active {
                concurrency.min(OTHER_READS_DURING_AUDIO)
            } else {
                concurrency
            }
        }
    }
}

/// Whether other HDD reads hold back while sound streams. On unless
/// `MIVC_HDD_AUDIO_GUARD` (or `LARP_HDD_AUDIO_GUARD`) is 0/off.
fn hdd_audio_guard() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let raw = ["MIVC_HDD_AUDIO_GUARD", "LARP_HDD_AUDIO_GUARD"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .next();
        !matches!(
            raw.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref(),
            Some("0" | "off" | "false" | "no")
        )
    })
}

/// Audio archive reads under way (the title's own and ours), and the
/// runtime millisecond the last one ended, plus one (0: none yet).
static AUDIO_READS: AtomicUsize = AtomicUsize::new(0);
static AUDIO_LAST_END: AtomicU64 = AtomicU64::new(0);

/// Cutscene / movie reads under way (`movies.rpf`, `*.bik`, `cuts*.rpf`, or
/// high/realtime queue reads), and when the last one ended plus one.
static CUTSCENE_READS: AtomicUsize = AtomicUsize::new(0);
static CUTSCENE_LAST_END: AtomicU64 = AtomicU64::new(0);

/// How long after an audio read other reads stay held back. The title
/// reads the next block of a playing sound well within this. The title's
/// own sound reads are synchronous and never pass our queue, so on an HDD
/// they waited behind every texture read already sent to the disk (up to
/// the overlapped queue depth), heard as noise and crackle.
const AUDIO_QUIET_MS: u64 = 600;
/// How long after a cutscene/movie read background texture reads yield so
/// sequential cutscene streaming keeps contiguous disk access.
const CUTSCENE_QUIET_MS: u64 = 500;
/// HDD reads other than audio allowed at once while sound or cutscenes stream.
const OTHER_READS_DURING_AUDIO: usize = 1;
/// An audio read that took this long is logged (at each power of two).
const SLOW_AUDIO_READ_MS: u64 = 30;

fn runtime_ms() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

/// Whether a timed streaming window is open: a read under way, or one that
/// ended (`last_end` is its end plus one) less than `quiet_ms` ago.
fn timed_window_open(active: usize, last_end: u64, now: u64, quiet_ms: u64) -> bool {
    active > 0 || (last_end != 0 && now.saturating_add(1).saturating_sub(last_end) < quiet_ms)
}

/// Whether sound is streaming: an audio read under way, or one that ended
/// (`last_end` is its end plus one) less than [`AUDIO_QUIET_MS`] ago.
#[cfg(test)]
fn audio_window_open(active: usize, last_end: u64, now: u64) -> bool {
    timed_window_open(active, last_end, now, AUDIO_QUIET_MS)
}

pub(crate) fn audio_streaming() -> bool {
    hdd_audio_guard()
        && timed_window_open(
            AUDIO_READS.load(Ordering::Acquire),
            AUDIO_LAST_END.load(Ordering::Acquire),
            runtime_ms(),
            AUDIO_QUIET_MS,
        )
}

pub(crate) fn cutscene_streaming() -> bool {
    hdd_audio_guard()
        && timed_window_open(
            CUTSCENE_READS.load(Ordering::Acquire),
            CUTSCENE_LAST_END.load(Ordering::Acquire),
            runtime_ms(),
            CUTSCENE_QUIET_MS,
        )
}

/// One audio archive read on an HDD, from start to end.
pub(crate) struct AudioRead(std::time::Instant);
impl AudioRead {
    pub(crate) fn begin() -> Self {
        static SEEN: AtomicBool = AtomicBool::new(false);
        if !SEEN.swap(true, Ordering::Relaxed) && hdd_audio_guard() {
            tracing::info!(
                other_reads = OTHER_READS_DURING_AUDIO,
                quiet_ms = AUDIO_QUIET_MS,
                "hdd mode: audio reads seen; other disk reads are held to a few at a time while sound streams"
            );
        }
        runtime_ms();
        AUDIO_READS.fetch_add(1, Ordering::AcqRel);
        Self(std::time::Instant::now())
    }
}
impl Drop for AudioRead {
    fn drop(&mut self) {
        AUDIO_LAST_END.store(runtime_ms() + 1, Ordering::Release);
        AUDIO_READS.fetch_sub(1, Ordering::AcqRel);
        let ms = self.0.elapsed().as_millis() as u64;
        if ms >= SLOW_AUDIO_READ_MS {
            static SLOW: AtomicU64 = AtomicU64::new(0);
            let n = SLOW.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_power_of_two() {
                tracing::warn!(n, ms, "hdd mode: a slow audio archive read (sound may crackle)");
            }
        }
    }
}

/// One cutscene/movie archive read on an HDD, holding back background texture
/// streaming so sequential cutscene reads do not suffer seek thrashing.
pub(crate) struct CutsceneRead;
impl CutsceneRead {
    pub(crate) fn begin() -> Self {
        static SEEN: AtomicBool = AtomicBool::new(false);
        if !SEEN.swap(true, Ordering::Relaxed) && hdd_audio_guard() {
            tracing::info!(
                quiet_ms = CUTSCENE_QUIET_MS,
                "hdd mode: cutscene/movie stream active; background texture reads yield to prevent seek thrashing"
            );
        }
        runtime_ms();
        CUTSCENE_READS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for CutsceneRead {
    fn drop(&mut self) {
        CUTSCENE_LAST_END.store(runtime_ms() + 1, Ordering::Release);
        CUTSCENE_READS.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Opens `path` for reading; the file object owns the handle.
extern "system" fn open_file(_: Factory, path: *const u16, iid: *const Guid, out: Out) -> HRESULT {
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 1;
    const OPEN_EXISTING: u32 = 3;
    if path.is_null() {
        return E_INVALIDARG;
    }
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    let audio = is_audio_archive(&name);
    let cutscene = !audio && is_cutscene_archive(&name);
    let plain_audio = audio_reads_plain(audio, hdd_audio_plain());
    let flags = if hdd_override() == Some(true) && !plain_audio {
        if cutscene && hdd_open_flags() == 0 {
            FILE_FLAG_SEQUENTIAL_SCAN
        } else {
            hdd_open_flags()
        }
    } else {
        0
    };
    // Goes through `files`, so paths on our virtual drives work too.
    let handle = super::files::CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        std::ptr::null(),
        OPEN_EXISTING,
        flags,
        std::ptr::null_mut(),
    );
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(path = name, %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    tracing::debug!(path = name, audio, cutscene, iid = iid_text(iid), "dstorage: file opened");
    let host_path = super::files::host_path_for_wide(path);
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let file_len = file.metadata().ok().map_or(0, |m| m.len());
    // The shader copy is on the cache drive: classify it by its own drive.
    let drive_path = super::files::shader_copy_for(&host_path).unwrap_or_else(|| host_path.clone());
    let (rotational, overlapped) = configure_hdd_on_open(&file, &drive_path, &name, cutscene);
    let hdd_plain_audio = plain_audio && (rotational || hdd_mode());
    let overlapped = if hdd_plain_audio {
        // Keep `rotational` accurate so audio queue priority still wins over
        // texture batches, while skipping overlapped NCQ batching for audio.
        None
    } else {
        if (rotational || hdd_mode()) && !audio && !cutscene {
            lower_io_priority(&file);
            if let Some(ov) = overlapped.as_ref() {
                lower_io_priority(ov);
            }
        }
        overlapped
    };
    let skip_store = hdd_plain_audio || ((rotational || hdd_mode()) && is_movie_archive(&name));
    let id = if skip_store { None } else { store::FileId::of(&name, &file) };
    if hdd_plain_audio {
        static SEEN: AtomicBool = AtomicBool::new(false);
        if !SEEN.swap(true, Ordering::Relaxed) {
            tracing::info!(
                path = name,
                "mivc: hdd mode: audio archive uses direct low-latency reads with priority guard (MIVC_HDD_AUDIO_PLAIN=0 uses NCQ)"
            );
        }
    }
    let trace_path_id = if super::io_trace::enabled() {
        let tid = super::io_trace::lookup_handle(handle as usize);
        if tid != 0 { tid } else { super::io_trace::intern_path(&name) }
    } else {
        0
    };
    let file = Instance::create(
        Object::new("dstorage file", &FILE_VTABLE),
        File {
            file,
            rotational,
            audio,
            cutscene,
            file_len,
            overlapped,
            host_path,
            id,
            trace_path_id,
            readers: Readers::default(),
            seq_cache: Mutex::new(SeqCache::default()),
        },
    );
    put(out, file)
}

/// `(capacity, name, iid, out)`.
extern "system" fn create_status_array(
    _: Factory,
    capacity: u32,
    name: *const c_char,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    tracing::debug!(
        capacity,
        name = text(name),
        iid = iid_text(iid),
        "dstorage: status array"
    );
    let entries = (0..capacity).map(|_| AtomicI32::new(S_OK)).collect();
    let array = Instance::create(
        Object::new("dstorage status array", &STATUS_VTABLE),
        StatusArray { entries },
    );
    put(out, array)
}

/// The queue's description: as in 2020 (source type, capacity, priority,
/// name), plus a field the title sets to 1.
#[repr(C)]
struct QueueDesc {
    source_type: u64,
    capacity: u16,
    priority: i8,
    name: *const c_char,
    unknown: u64,
}

extern "system" fn create_queue(
    _: Factory,
    desc: *const QueueDesc,
    iid: *const Guid,
    out: Out,
) -> HRESULT {
    // SAFETY: the title passes its description (null tolerated).
    let Some(desc) = (unsafe { desc.as_ref() }) else {
        return E_INVALIDARG;
    };
    let name = text(desc.name);
    tracing::debug!(
        source = desc.source_type,
        capacity = desc.capacity,
        priority = desc.priority,
        name,
        unknown = desc.unknown,
        iid = iid_text(iid),
        "dstorage: queue"
    );
    let Some(scheduler) = scheduler() else {
        return E_OUTOFMEMORY;
    };
    let mut lanes = scheduler.lock();
    let id = lanes.next_id;
    lanes.next_id += 1;
    let lane = Lane::new(desc.priority, desc.capacity);
    lanes.lanes.insert(id, lane);
    drop(lanes);
    put(
        out,
        Instance::create(Object::new("dstorage queue", &QUEUE_VTABLE), Queue { id }),
    )
}

fn staging_override() -> Option<u64> {
    static BYTES: OnceLock<Option<u64>> = OnceLock::new();
    *BYTES.get_or_init(|| {
        mivc_core::env("MIVC_DSTORAGE_STAGING_MB")
            .or_else(|_| std::env::var("DARNER_DSTORAGE_STAGING_MB"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|mb| mb.clamp(16, 512) << 20)
    })
}

/// The title asks for 32 MiB and stops if this fails.
extern "system" fn set_staging_buffer_size(_: Factory, size: u32) -> HRESULT {
    let effective = staging_override().unwrap_or_else(|| u64::from(size));
    tracing::debug!(requested = size, effective, "dstorage: staging buffer size");
    if let Some(scheduler) = scheduler() {
        scheduler.lock().staging = effective;
    }
    S_OK
}

fn text(name: *const c_char) -> String {
    if name.is_null() {
        return String::new();
    }
    // SAFETY: a NUL-terminated name from the title.
    unsafe { CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

static FACTORY_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref as *const (),
    add_ref as *const (),
    missing::<3> as *const (),            // 0x18 (2020: queue creation)
    open_file as *const (),               // 0x20
    create_status_array as *const (),     // 0x28
    missing::<6> as *const (),            // 0x30 (2020: CPU affinity)
    missing::<7> as *const (),            // 0x38 (2020: debug flags)
    set_staging_buffer_size as *const (), // 0x40
    missing::<9> as *const (),
    create_queue as *const (), // 0x50
    missing::<11> as *const (),
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

// Files.

struct File {
    file: std::fs::File,
    /// Whether this file's backing volume incurs rotational seek penalties
    /// (per-volume classification; non-rotational files stay on the default
    /// SSD/NVMe path even when another open archive resides on an HDD).
    rotational: bool,
    /// One of the title's real-time audio archives ([`is_audio_archive`]).
    audio: bool,
    /// Cutscene / movie archive ([`is_cutscene_archive`]).
    cutscene: bool,
    /// Exact file size in bytes (0 if metadata could not be read).
    file_len: u64,
    overlapped: Option<std::fs::File>,
    host_path: String,
    /// What the decoded-result store knows it by (`None`: its size and
    /// time could not be read; nothing of it is stored).
    id: Option<store::FileId>,
    trace_path_id: u32,
    /// Handles the workers read through on a drive that does not seek.
    readers: Readers,
    /// Per-file sequential read-ahead sliding window for rotational HDD streams.
    seq_cache: Mutex<SeqCache>,
}

// --- Sequential Read-Ahead Buffer ---

enum SeqWindowState {
    Reading,
    Ready(Vec<u8>),
    Failed,
}

/// Shared sequential read-ahead window so concurrent workers reading sequential
/// chunks from the same HDD stream share one contiguous disk read.
struct SeqWindow {
    offset: u64,
    span: usize,
    state: Mutex<SeqWindowState>,
    ready: Condvar,
}

impl SeqWindow {
    fn copy_slice(&self, buf: &[u8], req_offset: u64, out: &mut [u8]) -> bool {
        let Some(rel) = req_offset.checked_sub(self.offset).and_then(|d| usize::try_from(d).ok()) else {
            return false;
        };
        let Some(end) = rel.checked_add(out.len()) else {
            return false;
        };
        let Some(src) = buf.get(rel..end) else {
            return false;
        };
        out.copy_from_slice(src);
        true
    }

    fn wait_and_copy(&self, req_offset: u64, out: &mut [u8]) -> bool {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*g {
                SeqWindowState::Reading => {
                    g = self.ready.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                SeqWindowState::Ready(buf) => return self.copy_slice(buf, req_offset, out),
                SeqWindowState::Failed => return false,
            }
        }
    }
}

#[derive(Default)]
struct SeqCache {
    last_end: u64,
    streak: u32,
    active: Option<Arc<SeqWindow>>,
}

/// Ensures a `SeqWindow` transitions out of `Reading` even if the leader panics.
struct SeqWindowGuard<'a> {
    win: &'a SeqWindow,
    published: bool,
}

impl Drop for SeqWindowGuard<'_> {
    fn drop(&mut self) {
        if !self.published {
            let mut g = self.win.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*g, SeqWindowState::Reading) {
                *g = SeqWindowState::Failed;
            }
            self.win.ready.notify_all();
        }
    }
}

/// Handles reopened from a file's own (`ReOpenFile`, read-only: separate
/// file objects) and given back after each read. A synchronous handle runs
/// one read at a time, so workers sharing it waited for each other's reads.
/// Only for files on a drive that does not seek (or plain direct audio reads):
/// a rotational archive keeps its one handle and the sorted order.
#[derive(Default)]
struct Readers {
    pool: Mutex<Vec<std::fs::File>>,
    /// The host refused to reopen the file: reads go through its own handle.
    off: AtomicBool,
}

impl File {
    /// A handle of its own for one read, or `None` (read through `file`).
    fn reader(&self) -> Option<std::fs::File> {
        if (self.rotational && !hdd_play_phase() && !(self.audio && hdd_audio_plain()))
            || self.readers.off.load(Ordering::Relaxed)
        {
            return None;
        }
        if let Some(r) = self.readers.pool.lock().unwrap_or_else(|e| e.into_inner()).pop() {
            return Some(r);
        }
        let reopened = reopen_for_read(&self.file);
        if reopened.is_none() {
            self.readers.off.store(true, Ordering::Relaxed);
        }
        reopened
    }

    fn give_back(&self, reader: std::fs::File) {
        self.readers.pool.lock().unwrap_or_else(|e| e.into_inner()).push(reader);
    }
}

/// `file` reopened read-only as a separate file object, if the host allows it.
fn reopen_for_read(file: &std::fs::File) -> Option<std::fs::File> {
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, ReOpenFile};
    const GENERIC_READ: u32 = 0x8000_0000;
    // SAFETY: a handle `file` owns, open for the call.
    let h = unsafe { ReOpenFile(file.as_raw_handle(), GENERIC_READ, FILE_SHARE_READ, 0) };
    if h.is_null() || h as isize == -1 {
        return None;
    }
    // SAFETY: a handle just opened and owned by nobody else.
    Some(unsafe { std::fs::File::from_raw_handle(h) })
}

const MERGED_PENDING: u8 = 0;
const MERGED_READING: u8 = 1;
const MERGED_READY: u8 = 2;

enum MergedState {
    Pending,
    Reading,
    Ready(Result<Vec<u8>, HRESULT>),
}

/// Shared read across consecutive file reads whose source gap fits within the HDD merge threshold.
struct MergedRead {
    source: usize,
    offset: u64,
    length: u32,
    phase: AtomicU8,
    state: Mutex<MergedState>,
    ready: Condvar,
}

struct MergedReadingGuard<'a> {
    merged: &'a MergedRead,
    finished: bool,
}

impl Drop for MergedReadingGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let mut g = self.merged.state.lock().unwrap_or_else(|e| e.into_inner());
            if matches!(*g, MergedState::Reading) {
                *g = MergedState::Ready(Err(E_INVALIDARG));
            }
            self.merged.phase.store(MERGED_READY, Ordering::Release);
            self.merged.ready.notify_all();
            notify_work_if_started();
        }
    }
}

impl MergedRead {
    fn is_reading(&self) -> bool {
        self.phase.load(Ordering::Acquire) == MERGED_READING
    }

    fn copy_slice(&self, full: &[u8], req_offset: u64, out: &mut [u8]) -> Option<Result<(), HRESULT>> {
        let rel = usize::try_from(req_offset.checked_sub(self.offset)?).ok()?;
        let end = rel.checked_add(out.len())?;
        let src = full.get(rel..end)?;
        out.copy_from_slice(src);
        Some(Ok(()))
    }

    fn read_slice(&self, file: &File, req_offset: u64, out: &mut [u8], tier: HddTier) -> Result<(), HRESULT> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*guard {
                MergedState::Pending => {
                    *guard = MergedState::Reading;
                    self.phase.store(MERGED_READING, Ordering::Release);
                    drop(guard);
                    let mut panic_guard = MergedReadingGuard {
                        merged: self,
                        finished: false,
                    };
                    let mut buf = vec![0u8; self.length as usize];
                    let res = read_disk_range(file, self.offset, &mut buf, tier).map(|()| buf);
                    let slice_res = match &res {
                        Ok(full) => self.copy_slice(full, req_offset, out),
                        Err(_) => None,
                    };
                    let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    *g = MergedState::Ready(res);
                    self.phase.store(MERGED_READY, Ordering::Release);
                    panic_guard.finished = true;
                    self.ready.notify_all();
                    drop(g);
                    notify_work_if_started();
                    return match slice_res {
                        Some(r) => r,
                        None => read_disk_range(file, req_offset, out, tier),
                    };
                }
                MergedState::Reading => {
                    guard = self.ready.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                MergedState::Ready(res) => {
                    let slice_res = match res {
                        Ok(full) => self.copy_slice(full, req_offset, out),
                        Err(_) => None,
                    };
                    drop(guard);
                    return match slice_res {
                        Some(r) => r,
                        None => read_disk_range(file, req_offset, out, tier),
                    };
                }
            }
        }
    }
}

static FILE_VTABLE: Methods<8> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<File> as *const (),
    release::<File> as *const (),
    missing::<3> as *const (),
    missing::<4> as *const (),
    missing::<5> as *const (),
    missing::<6> as *const (),
    missing::<7> as *const (),
]);

// Status arrays.

struct StatusArray {
    entries: Box<[AtomicI32]>,
}

type Array = *mut Instance<StatusArray>;

/// The result of the requests before entry `index`: pending, the first
/// failure, or success.
extern "system" fn status_result(this: Array, index: u32) -> HRESULT {
    // SAFETY: an array we created and the title still holds.
    let entries = &unsafe { &*this }.state.entries;
    entries
        .get(index as usize)
        .map_or(E_INVALIDARG, |e| e.load(Ordering::Acquire))
}

/// The title polls this (entry 0, a `Sleep(1)` loop) and never
/// reads the result itself.
extern "system" fn is_complete(this: Array, index: u32) -> bool {
    status_result(this, index) != E_PENDING
}

static STATUS_VTABLE: Methods<5> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<StatusArray> as *const (),
    release::<StatusArray> as *const (),
    is_complete as *const (),   // 0x18
    status_result as *const (), // 0x20
]);

// Queues.

/// A queue object: its lane in the scheduler.
struct Queue {
    id: u64,
}

impl Drop for Queue {
    fn drop(&mut self) {
        close_lane(self.id);
    }
}

type QueueRef = *const Instance<Queue>;

/// Every queue's requests, run by a pool of workers.
struct Scheduler {
    lanes: Mutex<Lanes>,
    /// Requests to start, or staging space freed.
    work: Condvar,
    /// A request finished (for full queues and `close`).
    finished: Condvar,
}

/// Priority weights per class (low, normal, high and real-time), as the
/// console's: about 10x per level, counted against request sizes.
const PRIORITY_CLASSES: usize = 4;
const COST: [u64; PRIORITY_CLASSES] = [1000, 100, 10, 1];
/// The console's default staging buffer.
const STAGING: u64 = 32 << 20;
/// Maximum smaller requests that may bypass a blocked minimum-virtual-time
/// winner before `Lanes::start` pauses bypasses so in-flight staging drains.
const MAX_HOL_BYPASS: usize = 4;

#[derive(Clone, Copy)]
struct BlockedWinner {
    lane: u64,
    seq: u64,
    bypasses: usize,
}

struct Lanes {
    lanes: HashMap<u64, Lane>,
    destinations: destinations::Destinations,
    next_id: u64,
    /// Submission order over all queues.
    next_seq: u64,
    /// Bytes of staging held by running requests, and the limit.
    staged: u64,
    staging: u64,
    /// A start waited for staging space since the last finish.
    starved: bool,
    /// Blocked minimum-virtual-time winner and its bypass count for HoL fairness.
    blocked: Option<BlockedWinner>,
    /// Weighted round robin: each class's virtual time (bytes × cost), and
    /// the time of the last start; within a class, the lane clock of the
    /// last start.
    clock: [u64; PRIORITY_CLASSES],
    now: u64,
    lane_now: [u64; PRIORITY_CLASSES],
    hdd_urgent_streak: u8,
    /// Number of running rotational jobs below `HddTier::Cutscene` (world textures/assets).
    rot_normal_running: usize,
    /// Number of worker threads in the pool (0 disables worker-reservation cap).
    worker_count: usize,
}

struct QueuedRead {
    seq: u64,
    request: Request,
    queued: Stamp,
    into: Option<Destination>,
    merged: Option<Arc<MergedRead>>,
    rotational: bool,
    /// From an audio archive on an HDD: highest priority.
    audio: bool,
    /// Precomputed HDD tier for this read.
    tier: HddTier,
}

/// A queue's requests in the scheduler.
struct Lane {
    class: usize,
    capacity: usize,
    /// Bytes started, for round robin among the lanes of a class.
    clock: u64,
    /// Enqueued, not yet submitted.
    unsubmitted: Vec<Command>,
    /// Submitted, by sequence number: reads not started (with when they
    /// were submitted, their destination: [`Command::Read`], and any
    /// merged HDD read batch), status entries not written, reads
    /// running, and failures not yet reported.
    reads: VecDeque<QueuedRead>,
    statuses: VecDeque<(u64, Status)>,
    /// Reads running, each with its destination range if it names an
    /// address ([`Request::address_destination`]).
    running: BTreeMap<u64, Option<(usize, usize)>>,
    failures: BTreeMap<u64, HRESULT>,
    closed: bool,
}

// SAFETY: requests point into title memory and our own objects, which stay
// valid until the title has seen them complete; status arrays count their
// references atomically.
unsafe impl Send for Lane {}

/// A read a worker runs.
struct Job {
    lane: u64,
    seq: u64,
    request: Request,
    /// Its destination ([`Command::Read`]), taken when it has run.
    into: Option<Destination>,
    merged: Option<Arc<MergedRead>>,
    staging: u64,
    queued: Stamp,
    tier: HddTier,
    rotational: bool,
}

// SAFETY: as for `Lane`.
unsafe impl Send for Job {}

#[cfg(windows)]
fn total_ram_gib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` is initialized to the struct size and Windows fills the buffer.
    (unsafe { GlobalMemoryStatusEx(&mut mem) } != 0).then_some(mem.ullTotalPhys >> 30)
}

#[cfg(not(windows))]
fn total_ram_gib() -> Option<u64> {
    None
}

/// Physical-RAM worker tiers matching `mivc_gpu::pipeline::make::memory_cap`.
fn memory_cap(ram_gib: Option<u64>) -> usize {
    match ram_gib {
        Some(gb) if gb <= 16 => 4,
        Some(gb) if gb <= 24 => 6,
        Some(gb) if gb <= 32 => 12,
        Some(gb) if gb <= 64 => 16,
        Some(_) => 24,
        None => 8,
    }
}

fn dstorage_workers_for(ram_gib: Option<u64>, parallelism: usize) -> usize {
    parallelism.max(1).min(memory_cap(ram_gib))
}

static SCHEDULER: OnceLock<Option<Scheduler>> = OnceLock::new();

fn notify_work_if_started() {
    if let Some(Some(s)) = SCHEDULER.get() {
        s.work.notify_all();
    }
}

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let scheduler = SCHEDULER
        .get_or_init(|| {
            Some(Scheduler {
                lanes: Mutex::new(Lanes {
                    lanes: HashMap::new(),
                    destinations: Default::default(),
                    next_id: 0,
                    next_seq: 0,
                    staged: 0,
                    staging: staging_override().unwrap_or(STAGING),
                    starved: false,
                    blocked: None,
                    clock: [0; PRIORITY_CLASSES],
                    now: 0,
                    lane_now: [0; PRIORITY_CLASSES],
                    hdd_urgent_streak: 0,
                    rot_normal_running: 0,
                    worker_count: 0,
                }),
                work: Condvar::new(),
                finished: Condvar::new(),
            })
        })
        .as_ref()?;
    STARTED.call_once(|| {
        let parallelism = std::thread::available_parallelism().map_or(4, |n| n.get());
        let default_workers = dstorage_workers_for(total_ram_gib(), parallelism);
        let workers = mivc_core::env("MIVC_DSTORAGE_WORKERS")
            .or_else(|_| std::env::var("DARNER_DSTORAGE_WORKERS"))
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map(|n| n.clamp(1, 64))
            .unwrap_or(default_workers);
        let started = (0..workers)
            .filter(|i| {
                std::thread::Builder::new()
                    .name(format!("dstorage {i}"))
                    .spawn(|| work(scheduler))
                    .is_ok()
            })
            .count();
        scheduler.lock().worker_count = started;
        tracing::debug!(workers = started, "dstorage: workers");
        mivc_gpu::on_stall(stall_lines);
        #[cfg(feature = "diagnostics")]
        mivc_gpu::on_report(stats::report);
    });
    Some(scheduler)
}

impl Scheduler {
    fn lock(&self) -> MutexGuard<'_, Lanes> {
        self.lanes.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Keeps BCPack requests' decoded bytes in `dir` (a folder of the cache)
/// across runs ([`store`]).
pub fn use_cache(dir: std::path::PathBuf) {
    let cache_root = dir.parent().unwrap_or(&dir).to_path_buf();
    if let Some(gd) = super::files::game_dir() {
        let shaders = gd.join("shaders.rpf");
        if let Some(copy) = unpacked::shader_copy(&cache_root, &shaders) {
            super::files::set_shader_copy(&shaders, &copy);
        }
    }
    unpacked::start(&cache_root);
    if let Some(gd) = super::files::game_dir() {
        let on_hdd = hdd_override().unwrap_or_else(|| {
            classify_path_rotational(gd.to_str(), None, volume_incurs_seek_penalty)
        });
        if on_hdd {
            ROTATIONAL_VOLUME_SEEN.store(true, Ordering::Relaxed);
            mivc_gpu::mips::set_slow_drive();
            super::files::warm_archive_sequential(&gd.join("shaders.rpf"));
        }
    }
    layout::open(dir.parent().unwrap_or(&dir));
    prefetch::start(&dir);
    store::open(dir);
}

/// Requests waiting for a worker and running, over every queue.
#[cfg(feature = "diagnostics")]
fn depth_now() -> (usize, usize) {
    let Some(scheduler) = scheduler() else {
        return (0, 0);
    };
    let lanes = scheduler.lock();
    lanes
        .lanes
        .values()
        .fold((0, 0), |(w, r), l| (w + l.reads.len(), r + l.running.len()))
}

/// For a stall report (`mivc_gpu::on_stall`): the queues' reads waiting
/// and running by priority class, commands enqueued and not submitted, the
/// staging held and its limit, and any blocked winner. Read with
/// `try_lock`, so a report never waits for a scheduler that is stuck itself.
fn stall_lines() -> Vec<String> {
    let Some(scheduler) = scheduler() else { return Vec::new() };
    let lanes = match scheduler.lanes.try_lock() {
        Ok(lanes) => lanes,
        Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return vec!["dstorage: the scheduler's lock is held, its queues not read".to_owned()];
        }
    };
    let mut by_class = [(0usize, 0usize, 0usize); PRIORITY_CLASSES];
    let mut unsubmitted = 0;
    for lane in lanes.lanes.values() {
        let c = &mut by_class[lane.class.min(PRIORITY_CLASSES - 1)];
        c.0 += 1;
        c.1 += lane.reads.len();
        c.2 += lane.running.len();
        unsubmitted += lane.unsubmitted.len();
    }
    vec![stall_line(
        by_class,
        unsubmitted,
        lanes.staged,
        lanes.staging,
        lanes.starved,
        lanes.blocked.map(|b| (b.lane, b.bypasses)),
    )]
}

/// The stall report's line: per class (low, normal, high, realtime) the
/// queues, reads waiting and reads running.
fn stall_line(
    by_class: [(usize, usize, usize); PRIORITY_CLASSES],
    unsubmitted: usize,
    staged: u64,
    staging: u64,
    starved: bool,
    blocked: Option<(u64, usize)>,
) -> String {
    let classes = ["low", "normal", "high", "realtime"]
        .iter()
        .zip(by_class)
        .map(|(name, (q, w, r))| format!("{name} {q} queues {w} waiting {r} running"))
        .collect::<Vec<_>>()
        .join(", ");
    let blocked = blocked.map_or_else(|| "none".to_owned(), |(lane, n)| format!("queue {lane} after {n} bypasses"));
    format!(
        "dstorage: {classes}; {unsubmitted} enqueued not submitted; staging {} of {} MB held{}; blocked winner {blocked}",
        staged >> 20,
        staging >> 20,
        if starved { ", a start waited for it" } else { "" }
    )
}

#[cfg(test)]
mod stall_line_tests {
    use super::{PRIORITY_CLASSES, stall_line};

    #[test]
    fn stall_line_says_each_class_staging_and_blocked_winner() {
        let line =
            stall_line([(1, 0, 0), (3, 12, 4), (1, 2, 1), (1, 1, 0)], 5, 30 << 20, 32 << 20, true, Some((7, 4)));
        assert_eq!(
            line,
            "dstorage: low 1 queues 0 waiting 0 running, normal 3 queues 12 waiting 4 running, high 1 queues 2 \
             waiting 1 running, realtime 1 queues 1 waiting 0 running; 5 enqueued not submitted; staging 30 of 32 \
             MB held, a start waited for it; \
             blocked winner queue 7 after 4 bypasses"
        );
        let idle = stall_line([(0, 0, 0); PRIORITY_CLASSES], 0, 0, 32 << 20, false, None);
        assert!(idle.ends_with("staging 0 of 32 MB held; blocked winner none"));
    }
}

/// A worker: runs the next read of the most deserving queue.
fn work(scheduler: &'static Scheduler) {
    #[cfg(windows)]
    // SAFETY: pseudo-handle is valid for the current thread; keep decompression below title threads.
    unsafe {
        windows_sys::Win32::System::Threading::SetThreadPriority(
            windows_sys::Win32::System::Threading::GetCurrentThread(),
            windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
        );
    }
    let mut lanes = scheduler.lock();
    loop {
        let Some(mut job) = lanes.start() else {
            lanes = scheduler.work.wait(lanes).unwrap_or_else(|e| e.into_inner());
            continue;
        };
        drop(lanes);
        stats::started(job.queued);
        let result = execute(&job.request, job.into.as_ref(), job.merged.as_deref(), job.tier);
        // Release source staging budget before synchronous mip landing so another
        // queued read can enter staging without waiting on GPU upload scheduling.
        if matches!(job.into, Some(Destination::Buffer(_))) && job.staging > 0 {
            let mut lanes = scheduler.lock();
            lanes.release_staging(&mut job);
            if std::mem::take(&mut lanes.starved) {
                scheduler.work.notify_all();
            }
        }
        // A read into a mip handle's transient buffer: its bytes are in
        // (or failed), and the buffer it completes is detiled and its copy
        // queued here, before the status entry after it is written
        // (`Lanes::finish`): a view the title writes after the status never
        // names a level whose copy is not queued. Its hold on the buffer's
        // memory goes with it.
        if let Some(into) = job.into.take() {
            mivc_gpu::mips::landed(into, result.is_ok());
        }
        stats::finished(&job.request, *result.as_ref().unwrap_or(&Served::Failed));
        lanes = scheduler.lock();
        lanes.finish(&job, result.map(drop));
        if std::mem::take(&mut lanes.starved) {
            scheduler.work.notify_all();
        }
        scheduler.finished.notify_all();
    }
}

const HDD_URGENT_STREAK_MAX: u8 = 6;

fn lane_has_urgent_hdd_read(lane: &Lane) -> bool {
    lane.reads
        .front()
        .is_some_and(|r| r.rotational && (r.audio || r.tier >= HddTier::Cutscene || lane.class >= 2))
}

fn read_is_ready(
    lane: &Lane,
    rot_normal_running: usize,
    rot_normal_limit: usize,
) -> bool {
    let Some(r) = lane.reads.front() else {
        return false;
    };
    if r.merged.as_ref().is_some_and(|m| m.is_reading()) {
        return false;
    }
    if r.rotational && r.tier < HddTier::Cutscene && rot_normal_running >= rot_normal_limit {
        return false;
    }
    true
}

fn rot_normal_worker_limit(worker_count: usize, sound_or_cutscene: bool) -> usize {
    if worker_count < 3 {
        return usize::MAX;
    }
    if sound_or_cutscene {
        1
    } else {
        (worker_count - 1).min(hdd_concurrency().max(2))
    }
}

fn pick_lane_id_with_limits(
    lanes: &HashMap<u64, Lane>,
    clock: &[u64; PRIORITY_CLASSES],
    streak: &mut u8,
    rot_normal_running: usize,
    rot_normal_limit: usize,
) -> Option<u64> {
    let busy = || {
        lanes
            .iter()
            .filter(|(_, l)| read_is_ready(l, rot_normal_running, rot_normal_limit))
    };
    // Real-time audio reads on an HDD always go immediately without streak caps.
    if let Some((_, _, id)) = busy()
        .filter(|(_, l)| l.reads.front().is_some_and(|r| r.rotational && r.audio))
        .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.seq, id)))
        .min()
    {
        return Some(id);
    }
    if *streak < HDD_URGENT_STREAK_MAX {
        if let Some((_, _, id)) = busy()
            .filter(|(_, l)| lane_has_urgent_hdd_read(l))
            .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.seq, id)))
            .min()
        {
            *streak += 1;
            return Some(id);
        }
    }
    *streak = 0;
    let (_, class) = busy().map(|(_, l)| (clock[l.class], l.class)).min()?;
    let (_, _, id) = busy()
        .filter(|(_, l)| l.class == class)
        .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.seq, id)))
        .min()?;
    Some(id)
}

#[cfg(test)]
fn pick_lane_id(
    lanes: &HashMap<u64, Lane>,
    clock: &[u64; PRIORITY_CLASSES],
    streak: &mut u8,
) -> Option<u64> {
    pick_lane_id_with_limits(lanes, clock, streak, 0, usize::MAX)
}

fn has_destination_overlap(segment: &[Option<QueuedRead>]) -> bool {
    let mut ranges: Vec<(usize, usize)> = segment
        .iter()
        .flatten()
        .filter_map(|r| r.request.address_destination())
        .filter(|&(_, len)| len > 0)
        .filter_map(|(start, len)| start.checked_add(len).map(|end| (start, end)))
        .collect();
    if ranges.len() < 2 {
        return false;
    }
    ranges.sort_unstable_by_key(|r| r.0);
    ranges.windows(2).any(|w| w[0].1 > w[1].0)
}

fn is_coalesceable_file_read(req: &Request) -> bool {
    (req.options & (MEMORY_SOURCE | PAGE_DESTINATION) == 0)
        && !req.source.is_null()
        && req.source_size > 0
}

fn hdd_merge_span_for(tier: HddTier) -> u64 {
    match tier {
        HddTier::Audio => 0,
        HddTier::Cutscene => {
            if world_entered() {
                HDD_CUTSCENE_MERGE_MAX_SPAN
            } else {
                HDD_MERGE_MAX_SPAN
            }
        }
        HddTier::Normal | HddTier::Mip | HddTier::Background => {
            if world_entered() || audio_streaming() || cutscene_streaming() {
                HDD_PLAY_MERGE_MAX_SPAN
            } else {
                HDD_MERGE_MAX_SPAN
            }
        }
    }
}

fn sort_and_merge_hdd_segment(segment: &mut [Option<QueuedRead>], gap_bytes: u64) {
    if segment.len() < 2 || has_destination_overlap(segment) {
        return;
    }
    let first_unmerged = segment
        .iter()
        .rposition(|r| r.as_ref().is_some_and(|r| r.merged.is_some()))
        .map_or(0, |idx| idx + 1);
    let tail = &mut segment[first_unmerged..];
    // Only rotational file reads participate in C-SCAN sorting and coalescing;
    // SSD/NVMe and memory reads keep their exact slot order with `merged = None`.
    let rot_indices: Vec<usize> = tail
        .iter()
        .enumerate()
        .filter_map(|(idx, slot)| {
            let r = slot.as_ref()?;
            (r.rotational
                && r.request.options & (MEMORY_SOURCE | PAGE_DESTINATION) == 0
                && !r.request.source.is_null())
            .then_some(idx)
        })
        .collect();
    if rot_indices.len() < 2 {
        return;
    }

    let mut rot_reads: Vec<QueuedRead> = rot_indices
        .iter()
        .filter_map(|&idx| tail[idx].take())
        .collect();
    // Keep highest HDD priority tiers first, and within each tier sort by (source, offset).
    rot_reads.sort_by_key(|r| (std::cmp::Reverse(r.tier), r.request.source as usize, r.request.offset, r.seq));

    if gap_bytes > 0 {
        let mut i = 0;
        while i < rot_reads.len() {
            let tier_i = rot_reads[i].tier;
            let max_span = hdd_merge_span_for(tier_i);
            let req_i = &rot_reads[i].request;
            if rot_reads[i].audio || max_span == 0 || !is_coalesceable_file_read(req_i) {
                i += 1;
                continue;
            }
            let source = req_i.source as usize;
            let run_start = req_i.offset;
            let mut run_end = run_start.saturating_add(u64::from(req_i.source_size));
            let mut j = i + 1;
            while j < rot_reads.len() {
                let req_j = &rot_reads[j].request;
                if rot_reads[j].audio
                    || rot_reads[j].tier != tier_i
                    || !is_coalesceable_file_read(req_j)
                    || req_j.source as usize != source
                {
                    break;
                }
                let next_end = req_j.offset.saturating_add(u64::from(req_j.source_size));
                if req_j.offset > run_end.saturating_add(gap_bytes) {
                    break;
                }
                let cand_end = run_end.max(next_end);
                if cand_end.saturating_sub(run_start) > max_span {
                    break;
                }
                run_end = cand_end;
                j += 1;
            }
            if j - i >= 2 {
                let total_len = run_end.saturating_sub(run_start);
                if let Ok(length) = u32::try_from(total_len) {
                    let shared = Arc::new(MergedRead {
                        source,
                        offset: run_start,
                        length,
                        phase: AtomicU8::new(MERGED_PENDING),
                        state: Mutex::new(MergedState::Pending),
                        ready: Condvar::new(),
                    });
                    for slot in &mut rot_reads[i..j] {
                        slot.merged = Some(Arc::clone(&shared));
                    }
                }
            }
            i = j;
        }
    }

    for (idx, item) in rot_indices.into_iter().zip(rot_reads) {
        tail[idx] = Some(item);
    }
}

/// Sorts submitted rotational file reads by `(source, offset)` within each status-barrier
/// segment and links close-by rotational runs within `gap_bytes` (capped at `HDD_MERGE_MAX_SPAN`)
/// via a shared [`MergedRead`]. Non-rotational (SSD/NVMe) reads keep strict FIFO order.
fn sort_and_merge_hdd_batches(lane: &mut Lane, gap_bytes: u64) {
    if lane.reads.len() < 2 || !lane.reads.iter().any(|r| r.rotational) {
        return;
    }
    let mut items: Vec<Option<QueuedRead>> = lane.reads.drain(..).map(Some).collect();
    let fence_seqs: Vec<u64> = lane.statuses.iter().map(|(seq, _)| *seq).collect();
    let mut start = 0usize;
    for fence_seq in fence_seqs.into_iter().chain(std::iter::once(u64::MAX)) {
        let end = start
            + items[start..]
                .partition_point(|slot| slot.as_ref().is_some_and(|r| r.seq < fence_seq));
        if end - start >= 2 {
            sort_and_merge_hdd_segment(&mut items[start..end], gap_bytes);
        }
        start = end;
        if start >= items.len() {
            break;
        }
    }
    lane.reads.extend(items.into_iter().flatten());
}

impl Lanes {
    fn effective_staging_limit(&self, rotational: bool) -> u64 {
        if rotational && staging_override().is_none() {
            self.staging.max(HDD_STAGING)
        } else {
            self.staging
        }
    }

    /// Starts the next read of the class with the least virtual time, from
    /// its lane that has started the fewest bytes, if the staging buffer
    /// has room for it (or nothing else holds any). If the winning lane's
    /// front request exceeds remaining staging, allows up to `MAX_HOL_BYPASS`
    /// smaller front requests from other lanes to bypass, then pauses bypasses
    /// until in-flight staging drains enough for the blocked winner (or
    /// `staged == 0` for oversized requests).
    fn start(&mut self) -> Option<Job> {
        if let Some(blocked) = self.blocked {
            let still_front = self
                .lanes
                .get(&blocked.lane)
                .and_then(|l| l.reads.front())
                .is_some_and(|r| r.seq == blocked.seq);
            if !still_front {
                self.blocked = None;
            }
        }

        let clock = self.clock;
        let staged = self.staged;
        let ssd_staging = self.effective_staging_limit(false);
        let hdd_staging = self.effective_staging_limit(true);
        let fits = |bytes: u64, rotational: bool| {
            let limit = if rotational { hdd_staging } else { ssd_staging };
            staged == 0 || staged.saturating_add(bytes) <= limit
        };

        let mut next_streak = self.hdd_urgent_streak;
        let rot_limit = rot_normal_worker_limit(
            self.worker_count,
            audio_streaming() || cutscene_streaming(),
        );
        let Some(winner_id) = pick_lane_id_with_limits(
            &self.lanes,
            &clock,
            &mut next_streak,
            self.rot_normal_running,
            rot_limit,
        ) else {
            if self.lanes.values().any(|l| !l.reads.is_empty()) {
                self.starved = true;
            }
            return None;
        };
        let winner = self.lanes.get(&winner_id)?.reads.front()?;
        let winner_seq = winner.seq;
        let winner_staging = staging_bytes(&winner.request);
        let winner_rotational = winner.rotational;

        let id = if fits(winner_staging, winner_rotational) {
            if self.blocked.is_some_and(|b| b.seq == winner_seq) {
                self.blocked = None;
            }
            self.hdd_urgent_streak = next_streak;
            winner_id
        } else {
            // Preserve accumulated bypasses if another blocked leader takes
            // over while `staged > 0` so alternating leaders cannot starve.
            let bypasses = self.blocked.map_or(0, |b| b.bypasses);
            if self.blocked.is_none_or(|b| b.seq != winner_seq) {
                self.blocked = Some(BlockedWinner {
                    lane: winner_id,
                    seq: winner_seq,
                    bypasses,
                });
            }
            if bypasses >= MAX_HOL_BYPASS {
                self.starved = true;
                stats::refused();
                return None;
            }
            let Some(bypass_id) = self
                .lanes
                .iter()
                .filter(|(_, l)| read_is_ready(l, self.rot_normal_running, rot_limit))
                .filter_map(|(&id, l)| {
                    let r = l.reads.front()?;
                    fits(staging_bytes(&r.request), r.rotational)
                        .then_some(((clock[l.class], l.class, l.clock, r.seq), id))
                })
                .min_by_key(|&(k, _)| k)
                .map(|(_, id)| id)
            else {
                self.starved = true;
                stats::refused();
                return None;
            };
            if let Some(blocked) = &mut self.blocked {
                blocked.bypasses += 1;
            }
            if self.lanes.get(&bypass_id).is_some_and(lane_has_urgent_hdd_read) {
                self.hdd_urgent_streak = self.hdd_urgent_streak.saturating_add(1);
            } else {
                self.hdd_urgent_streak = 0;
            }
            bypass_id
        };
        let lane = self.lanes.get_mut(&id)?;
        let class = lane.class;
        let QueuedRead {
            seq,
            request,
            queued,
            into,
            merged,
            rotational,
            tier,
            ..
        } = lane.reads.pop_front()?;
        if rotational && tier < HddTier::Cutscene {
            self.rot_normal_running += 1;
        }
        let staging = staging_bytes(&request);
        lane.running.insert(seq, request.address_destination());
        self.staged += staging;
        let size = u64::from(request.destination_size.max(request.source_size)).max(1);
        self.now = self.clock[class];
        self.clock[class] += size * COST[class];
        self.lane_now[class] = lane.clock;
        lane.clock += size;
        Some(Job {
            lane: id,
            seq,
            request,
            into,
            merged,
            staging,
            queued,
            tier,
            rotational,
        })
    }

    fn release_staging(&mut self, job: &mut Job) {
        self.staged -= std::mem::take(&mut job.staging);
    }

    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) {
        self.staged -= job.staging;
        if job.rotational && job.tier < HddTier::Cutscene {
            self.rot_normal_running = self.rot_normal_running.saturating_sub(1);
        }
        if let Some(lane) = self.lanes.get_mut(&job.lane) {
            if let Some(dest) = lane.running.remove(&job.seq) { self.destinations.remove(dest); }
            if let Err(hr) = result {
                lane.failures.insert(job.seq, hr);
            }
            lane.flush();
        }
    }

    /// Moves a queue's enqueued commands to the workers (on the title's
    /// Submit, or because the queue fills).
    fn submit(&mut self, id: u64) {
        let Some(class) = self.lanes.get(&id).map(|l| l.class) else {
            return;
        };
        // A class that had nothing waiting starts from now, not from the
        // credit it left behind.
        if !self
            .lanes
            .values()
            .any(|l| l.class == class && !l.reads.is_empty())
        {
            self.clock[class] = self.clock[class].max(self.now);
        }
        let Some(lane) = self.lanes.get_mut(&id) else {
            return;
        };
        if lane.reads.is_empty() {
            lane.clock = lane.clock.max(self.lane_now[class]);
        }
        let unsubmitted = std::mem::take(&mut lane.unsubmitted);
        let now = Stamp::now();
        let mut saw_rotational = false;
        for command in unsubmitted {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(request, into, merged) => {
                    let rotational = request_is_rotational(&request) && !hdd_play_phase();
                    let audio = rotational && request_is_audio(&request);
                    let cutscene = rotational && request_is_cutscene(&request);
                    let is_mip = matches!(into, Some(Destination::Buffer(_)));
                    let tier = hdd_tier_for(audio, cutscene, class, is_mip);
                    saw_rotational |= rotational;
                    lane.reads.push_back(QueuedRead {
                        seq,
                        request,
                        queued: now,
                        into,
                        merged,
                        rotational,
                        audio,
                        tier,
                    });
                }
                Command::Status(mut status) => {
                    status.submitted = now;
                    lane.statuses.push_back((seq, status));
                }
            }
        }
        if saw_rotational {
            sort_and_merge_hdd_batches(lane, hdd_merge_gap_bytes());
        }
        lane.flush();
        stats::depth(self.lanes.values().map(|l| l.reads.len()).sum());
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        Lane {
            class: priority.clamp(-1, 2).wrapping_add(1) as usize,
            capacity: usize::from(capacity),
            clock: 0,
            unsubmitted: Vec::new(),
            reads: VecDeque::new(),
            statuses: VecDeque::new(),
            running: BTreeMap::new(),
            failures: BTreeMap::new(),
            closed: false,
        }
    }

    /// Requests and status entries held, submitted or not.
    fn entries(&self) -> usize {
        self.unsubmitted.len() + self.reads.len() + self.statuses.len() + self.running.len()
    }

    /// Writes the status entries whose earlier reads have all finished.
    fn flush(&mut self) {
        while let Some(&(seq, _)) = self.statuses.front() {
            let waiting = self.reads.front().map(|r| r.seq);
            if waiting.into_iter().chain(self.running.first_key_value().map(|r| *r.0)).any(|s| s < seq) {
                return;
            }
            let Some((_, status)) = self.statuses.pop_front() else {
                return;
            };
            let later = self.failures.split_off(&seq);
            let first = std::mem::replace(&mut self.failures, later)
                .into_values()
                .next();
            status
                .entry()
                .store(first.unwrap_or(S_OK), Ordering::Release);
            stats::status_written(status.submitted);
        }
    }
}

/// Staging bytes a request holds while it runs: what it buffers between
/// the file and the destination. Plain file reads have a bounce buffer too;
/// zlib before BCPack also holds the inflated source alongside the input.
fn staging_bytes(request: &Request) -> u64 {
    let file = request.options & MEMORY_SOURCE == 0;
    let two_stages = request.options & ZLIB != 0 && request.options & BCPACK != 0;
    u64::from(file) * u64::from(request.source_size)
        + u64::from(two_stages) * u64::from(request.intermediate_size)
}

/// Notifies `mivc_gpu::mips` that an unrun read's transient mip buffer failed
/// so its buffer and open mip-change counter are released. Must be called
/// without holding the scheduler lock.
fn drop_unrun(command: Command) {
    if let Command::Read(_, Some(into), _) = command {
        mivc_gpu::mips::landed(into, false);
    }
}

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut dropped = Vec::new();
    let mut lanes = scheduler.lock();
    let Lanes { lanes: queues, destinations, .. } = &mut *lanes;
    let Some(lane) = queues.get_mut(&id) else {
        return;
    };
    lane.closed = true;
    for command in lane.unsubmitted.drain(..) {
        if let Command::Read(r, into, _) = command {
            destinations.remove(r.address_destination());
            if let Some(into) = into {
                dropped.push(into);
            }
        }
    }
    for read in lane.reads.drain(..) {
        destinations.remove(read.request.address_destination());
        if let Some(into) = read.into {
            dropped.push(into);
        }
    }
    lane.statuses.clear(); // releases their arrays
    while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    lanes.lanes.remove(&id);
    scheduler.finished.notify_all();
    drop(lanes);
    for into in dropped {
        mivc_gpu::mips::landed(into, false);
    }
}

/// A read request as the title builds it, 0x48 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
struct Request {
    options: u64,
    /// An address, or with `PAGE_DESTINATION` an array of 64 KiB page
    /// numbers (such a request fails, [`execute`]).
    destination: *mut c_void,
    /// With `PAGE_DESTINATION`, the low 16 bits are where in the first page
    /// the destination starts.
    _page_offset: u64,
    destination_size: u32,
    /// Our file object, or with `MEMORY_SOURCE` an address.
    source: *const c_void,
    offset: u64,
    source_size: u32,
    /// Compressed size between two decompression stages; unused here.
    intermediate_size: u32,
    /// Matched by cancellation; the title leaves it 0.
    tag: u64,
    name: *const c_char,
}

impl Request {
    /// The range of title memory the read writes, if it names it by address
    /// (not with `PAGE_DESTINATION`).
    fn address_destination(&self) -> Option<(usize, usize)> {
        (self.options & PAGE_DESTINATION == 0).then_some((self.destination as usize, self.destination_size as usize))
    }
}

/// Whether a read the layer serves, enqueued and not finished or dropped,
/// writes title memory in `[at, at + len)` by address: the streaming
/// allocator's question before it hands a released block out again
/// (`mivc_gpu::pager` `install`).
pub fn destination_in_flight(at: usize, len: usize) -> bool {
    let Some(scheduler) = scheduler() else {
        return false;
    };
    scheduler.lock().destinations.meets(at, len)
}

// Request options.
/// Inflate zlib (RFC 1950) data.
const ZLIB: u64 = 1;
/// Bits 1-4: decode BCPack data of this BC format number (0: none).
const BCPACK: u64 = 0xf << 1;
/// The destination is physical pages: the title's streaming pager's pool
/// named its pages so, and it does not run (`mivc_gpu::pager`), so every
/// read names its destination by address. A request with it fails, said
/// once ([`execute`]).
const PAGE_DESTINATION: u64 = 1 << 21;
const MEMORY_SOURCE: u64 = 1 << 22;
// Bits 5-20 select a further transform, bit 23 a source in physical pages;
// The title's packages need neither, so requests with them fail.

enum Command {
    /// A read, with where its address destination lies, asked at its
    /// enqueue (`mivc_gpu::mips::destination`; none for page
    /// destinations), plus any merged HDD read batch assigned at submit:
    /// from then on the request names that memory, and one
    /// in a mip handle's transient buffer holds the buffer's memory until
    /// the request has run (`mivc_gpu::mips::landed`) or is dropped
    /// unrun (a queue closed).
    Read(Request, Option<Destination>, Option<Arc<MergedRead>>),
    Status(Status),
}


/// A status entry to write, holding a reference on its array.
struct Status {
    array: Array,
    index: u32,
    /// When the title submitted it.
    submitted: Stamp,
}

impl Drop for Status {
    fn drop(&mut self) {
        release(self.array);
    }
}

impl Status {
    fn entry(&self) -> &AtomicI32 {
        // SAFETY: we hold a reference; the index was checked when enqueued.
        &unsafe { &*self.array }.state.entries[self.index as usize]
    }
}

extern "system" fn enqueue_request(this: QueueRef, request: *const Request) {
    // SAFETY: the title passes its request (null tolerated).
    let Some(&request) = (unsafe { request.as_ref() }) else {
        return;
    };
    let into = request
        .address_destination()
        .map(|(at, len)| mivc_gpu::mips::destination(at, len));
    queue(this, Command::Read(request, into, None));
}

extern "system" fn enqueue_status(this: QueueRef, array: Array, index: u32) {
    // SAFETY: the title passes an array we created (null tolerated).
    let Some(entries) = (unsafe { array.as_ref() }).map(|a| &a.state.entries) else {
        return;
    };
    let Some(entry) = entries.get(index as usize) else {
        tracing::warn!(index, "dstorage: status entry out of range");
        return;
    };
    entry.store(E_PENDING, Ordering::Release);
    add_ref_instance(array);
    queue(
        this,
        Command::Status(Status {
            array,
            index,
            submitted: Stamp::now(),
        }),
    );
}

/// Adds a command to the queue; blocks while the queue is full. A queue's
/// requests start at the title's Submit and not before.
///
/// The title fills a batch of up to 4,095 requests into a queue of 4,159
/// (`g_xmem_stream_batch_request_limit` 4095, set by sub_1428CB7D0; the
/// queue line in the log says its capacity) and only at its own Submit
/// (`xmem_pager_submit_vfn` 0x1400E88F0) makes their destinations: first
/// `xmem_pager_flush` 0x140F2C470 maps the batch's pages in its CPU window
/// (`XMemMapPhysicalPagesScatter`) and its GPU window (the page-mapping
/// copies) and writes each mapped page's physical frame into
/// `g_xmem_pager_page_frames` (`xmem_pager_set_page_frame` 0x1455AA6A0,
/// called only there), the array a page-destination request names; then
/// it enqueues the status entry and submits. A request started before
/// that reads the page array of the last mapping of those pages (no code
/// clears an entry when a page is unmapped: `xmem_pager_take_page_frame`
/// 0x14221BA60 leaves it) or zeros (`filled`), and an address destination
/// in the CPU window is written before its pages are mapped there: the
/// bytes go to the pages of the range's previous owner, and the pages the
/// title's resource gets keep what they held. The title sees the request
/// complete all the same and places the resource.
///
/// A queue submits on its own only when it is full and the title could
/// otherwise wait for room forever (never with the title's batches, which
/// fit).
fn queue(this: QueueRef, command: Command) {
    // SAFETY: a queue we created and the title still holds.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        drop_unrun(command);
        return;
    };
    let mut lanes = scheduler.lock();
    loop {
        let Some(lane) = lanes.lanes.get(&id).filter(|l| !l.closed) else {
            drop(lanes);
            drop_unrun(command);
            return; // closed: dropped (a status releases its array; mip reads land failed)
        };
        // One slot stays free, as the console's count of empty slots says.
        if lane.entries() + 1 < lane.capacity.max(2) {
            break;
        }
        // Full with commands the title has not submitted: nothing would
        // ever make room. They go now.
        if !lane.unsubmitted.is_empty() {
            lanes.submit(id);
            scheduler.work.notify_all();
            continue;
        }
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    let Lanes { lanes: queues, destinations, .. } = &mut *lanes;
    let Some(lane) = queues.get_mut(&id) else {
        drop(lanes);
        drop_unrun(command);
        return;
    };
    if let Command::Read(r, _, _) = &command { destinations.add(r.address_destination()); }
    lane.unsubmitted.push(command);
}

extern "system" fn submit(this: QueueRef) {
    let _zone = mivc_tracy::zone!("dstorage: the title submits");
    // SAFETY: as above.
    let id = unsafe { &*this }.state.id;
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let pending = lanes.lanes.get(&id).map_or(0, |l| l.unsubmitted.len());
    tracing::trace!(commands = pending, "dstorage: submit");
    lanes.submit(id);
    scheduler.work.notify_all();
}

/// Ends the queue whatever its reference count: what was not started never
/// completes, and this returns once the reads already running have
/// finished. The title calls this, not `Release`.
extern "system" fn close(this: QueueRef) {
    // SAFETY: as above.
    close_lane(unsafe { &*this }.state.id);
}

/// A short actionable hint for common source-data failures.
fn failure_hint(hr: HRESULT) -> Option<&'static str> {
    match hr {
        INVALID_DATA => Some(
            "the compressed source was rejected as invalid; if this repeats for one title, verify its game files",
        ),
        END_OF_FILE => Some(
            "the requested range extends past the source length; check the request offset and file size",
        ),
        _ => None,
    }
}

/// Says why a request failed; its result.
fn fail(request: &Request, hr: HRESULT, why: &str) -> HRESULT {
    tracing::warn!(
        options = format_args!("{:#x}", request.options),
        offset = request.offset,
        source_size = request.source_size,
        destination_size = request.destination_size,
        intermediate_size = request.intermediate_size,
        tag = request.tag,
        name = text(request.name),
        hr = format_args!("{:#010x}", hr as u32),
        hint = ?failure_hint(hr),
        "dstorage: request failed: {why}"
    );
    hr
}

/// Reads, inflates and/or unpacks, and writes one request; how it was
/// served.
fn execute(
    request: &Request,
    into: Option<&Destination>,
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<Served, HRESULT> {
    if !super::io_trace::enabled() {
        return execute_inner(request, into, merged, tier);
    }
    let t0 = std::time::Instant::now();
    let res = execute_inner(request, into, merged, tier);
    let us_spent = t0.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
    let is_mem = request.options & MEMORY_SOURCE != 0;
    let served = match res {
        Ok(Served::Stored) => super::io_trace::SERVED_STORE,
        Ok(Served::Plain | Served::Decoded) => {
            if is_mem {
                super::io_trace::SERVED_MEMORY
            } else {
                super::io_trace::SERVED_DISK
            }
        }
        Ok(Served::Failed) | Err(_) => super::io_trace::SERVED_FAILED,
    };
    let flags = if is_mem { 0 } else { store::refusal_flags(request) };
    super::io_trace::record(super::io_trace::IoEvent {
        source: super::io_trace::SOURCE_DSTORAGE,
        served,
        flags,
        mono_ms: super::io_trace::mono_ms(),
        path_id: trace_path_id(request),
        offset: request.offset,
        length: request.source_size,
        dest_len: request.destination_size,
        us_spent,
        options: request.options as u16,
    });
    res
}

fn execute_inner(
    request: &Request,
    into: Option<&Destination>,
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<Served, HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: request", "{} B", request.destination_size);
    let options = request.options;
    let fail = |hr: HRESULT, why: &str| fail(request, hr, why);
    if options & PAGE_DESTINATION != 0 {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::error!(
                options = format_args!("{options:#x}"),
                destination_size = request.destination_size,
                name = text(request.name),
                "dstorage: requests that name their destination by physical pages are not supported: they fail \
                 with their destinations unwritten"
            );
        });
        return Err(E_NOTIMPL);
    }
    if options & !(ZLIB | BCPACK | MEMORY_SOURCE) != 0 {
        return Err(fail(E_NOTIMPL, "unsupported options"));
    }
    if request.source.is_null() || request.destination.is_null() {
        return Err(fail(E_INVALIDARG, "no source or destination"));
    }
    let bc = ((options & BCPACK) >> 1) as u8;
    let size = request.destination_size as usize;
    if options & (ZLIB | BCPACK) == 0 {
        if request.source_size > request.destination_size {
            return Err(fail(E_INVALIDARG, "source larger than destination"));
        }
        let size = request.source_size as usize;
        if !matches!(into, Some(Destination::Title | Destination::Buffer(_))) {
            return Err(fail(E_INVALIDARG, "copying"));
        }
        // A file read into a title address is the kernel's write, and the
        // kernel does not fault into the GPU side's guard: a block guarded
        // again between `kernel_write_begins` and the read (the guard over all
        // the views of a page protects other views from other threads) made
        // the read fail with ERROR_INVALID_USER_BUFFER, and the title stops
        // at the failed request (runs amd-C and amd-C2, seconds after the
        // world's first frame). It is read beside and copied in: our copy
        // faults into the guard like the title's own writes.
        // Opening title pages before file I/O leaves them exposed throughout
        // the disk wait, and reports a write even if no bytes could be read.
        let wanted = (options & MEMORY_SOURCE == 0)
            .then(|| store::wanted(request, file_id(request)))
            .flatten();
        if let (Some(_), Some(stored)) = (&wanted, wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()))) {
            let bytes = stored.bytes();
            let n = bytes.len().min(size);
            stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| {
                    out[..n].copy_from_slice(&bytes[..n]);
                    Ok(n)
                })
            })?;
            return Ok(Served::Stored);
        }
        let bytes = if options & MEMORY_SOURCE == 0 {
            let mut data = vec![0; size];
            read_into(request, &mut data, merged, tier).map_err(|hr| fail(hr, "reading the plain source"))?;
            Some(data)
        } else { None };
        let kept = match (&wanted, &bytes) {
            (Some(w), Some(data)) => stats::timed(Phase::Store, || w.keep(data)),
            _ => None,
        };
        let write_result = stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                if let Some(data) = &bytes { out.copy_from_slice(data); }
                else { read_into(request, out, None, tier)?; }
                Ok(size)
            })
        })
        .map(|()| Served::Plain)
        .map_err(|hr| fail(hr, "copying"));
        if write_result.is_ok()
            && let (Some(wanted), Some(kept)) = (wanted, kept)
        {
            wanted.put(kept);
        }
        return write_result;
    }
    if options & ZLIB != 0 && options & MEMORY_SOURCE == 0 {
        record_zlib(request, bc);
        // Unpacked archives: the inflated bytes are read from the folder
        // the launcher unpacked them to, with no read of the archive and
        // no inflate.
        if bc == 0
            && let Some(inflated) = unpacked_hit(request)
        {
            let n = inflated.len().min(size);
            stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| {
                    out[..n].copy_from_slice(&inflated[..n]);
                    Ok(n)
                })
            })?;
            return Ok(Served::Stored);
        }
    }
    let wanted = store::wanted(request, file_id(request));
    if store::stores_raw_source(request) {
        let stored = wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()));
        if let (Some(wanted), Some(stored)) = (&wanted, stored) {
            let bytes = stored.bytes();
            if store::check() {
                let raw = read_source(request, None, HddTier::Normal).ok();
                wanted.checked(request, bytes, raw.as_deref());
            }
            stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| unpack(request, 0, None, bytes, out))
            })?;
            return Ok(Served::Stored);
        }
        let source = read_source(request, merged, tier).map_err(|hr| fail(hr, "reading the source"))?;
        let kept = wanted
            .as_ref()
            .and_then(|w| stats::timed(Phase::Store, || w.keep(&source)));
        stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| unpack(request, 0, None, &source, out))
        })?;
        if let (Some(wanted), Some(kept)) = (wanted, kept) {
            wanted.put(kept);
        }
        return Ok(Served::Decoded);
    }
    let tables = if bc != 0 { Some(bcpack_tables()?) } else { None };
    // The store: a BCPack request from a file it holds is written from
    // there, through the same destination path as a decode.
    let stored = wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()));
    if let (Some(wanted), Some(stored)) = (&wanted, stored) {
        let bytes = stored.bytes();
        if store::check() {
            let mut decoded = vec![0; size];
            let n = unpacked_source(request, bc, None, HddTier::Normal)
                .and_then(|source| unpack(request, bc, tables, &source, &mut decoded))
                .ok();
            wanted.checked(request, bytes, n.map(|n| &decoded[..n]));
        }
        let n = bytes.len().min(size);
        stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                out[..n].copy_from_slice(&bytes[..n]);
                Ok(n)
            })
        })?;
        return Ok(Served::Stored);
    }
    let source = unpacked_source(request, bc, merged, tier)?;
    let mut kept = None;
    stats::timed(Phase::Write, || {
        into_destination(request, into, size, |out| {
            let n = unpack(request, bc, tables, &source, out)?;
            if let Some(wanted) = &wanted {
                kept = stats::timed(Phase::Store, || wanted.keep(&out[..n]));
            }
            Ok(n)
        })
    })?;
    if let (Some(wanted), Some(kept)) = (wanted, kept) {
        wanted.put(kept);
    }
    tracing::trace!(
        options = format_args!("{options:#x}"),
        offset = request.offset,
        size,
        "dstorage: request done"
    );
    Ok(Served::Decoded)
}

/// The request's file object (none for a memory source).
fn source_file(request: &Request) -> Option<&File> {
    if request.options & MEMORY_SOURCE != 0 || request.source.is_null() {
        return None;
    }
    // SAFETY: a file object we created; the title keeps it open until the
    // request completes.
    Some(&unsafe { &*request.source.cast::<Instance<File>>() }.state)
}

/// Notes a zlib request for `zlib-unpack` ([`unpacked`]).
fn record_zlib(request: &Request, bc: u8) {
    if let Some(file) = source_file(request) {
        let inflated = if bc != 0 { request.intermediate_size } else { request.destination_size };
        unpacked::record(&file.host_path, request.offset, request.source_size, inflated);
    }
}

/// A zlib request's inflated bytes from the unpacked folder, if it holds them.
fn unpacked_hit(request: &Request) -> Option<Vec<u8>> {
    let file = source_file(request)?;
    unpacked::read(&file.host_path, request.offset, request.source_size)
}

/// The store's name for a request's file (none for a memory source).
fn file_id(request: &Request) -> Option<&store::FileId> {
    if request.options & MEMORY_SOURCE != 0 {
        return None;
    }
    // SAFETY: a file object we created; the title keeps it open until the
    // request completes.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .id
        .as_ref()
}

fn trace_path_id(request: &Request) -> u32 {
    if request.options & MEMORY_SOURCE != 0 || request.source.is_null() {
        return 0;
    }
    // SAFETY: a file object we created; valid while request executes.
    unsafe { &*request.source.cast::<Instance<File>>() }
        .state
        .trace_path_id
}

/// A compressed request's source as the last stage takes it: read, and
/// with zlib before BCPack (the console's order) inflated.
fn unpacked_source(
    request: &Request,
    bc: u8,
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<Cow<'static, [u8]>, HRESULT> {
    if bc != 0
        && request.options & ZLIB != 0
        && let Some(inflated) = unpacked_hit(request)
    {
        return Ok(Cow::Owned(inflated));
    }
    let source = read_source(request, merged, tier).map_err(|hr| fail(request, hr, "reading the source"))?;
    if bc != 0 && request.options & ZLIB != 0 {
        let mut packed = vec![0; request.intermediate_size as usize];
        let n = inflate(&source, &mut packed).map_err(|hr| fail(request, hr, "zlib"))?;
        packed.truncate(n);
        return Ok(Cow::Owned(packed));
    }
    Ok(source)
}

/// The last stage into `out` (the destination's size): BCPack with
/// `tables`, else zlib. Returns the bytes it produced.
fn unpack(request: &Request, bc: u8, tables: Option<&Tables>, source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    match tables {
        Some(tables) => stats::timed(Phase::Unpack, || bcpack::decode(bc, source, out, tables))
            .map(|()| out.len())
            .map_err(|e| fail(request, INVALID_DATA, &e.to_string())),
        None => inflate(source, out).map_err(|hr| fail(request, hr, "zlib")),
    }
}

/// Inflates a zlib stream into `out`, returning the bytes written. A stream
/// that ends short of `out` passes: the title's chunks fill it exactly, and
/// nothing says that is required.
fn inflate(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: inflate");
    stats::timed(Phase::Inflate, || inflate_into(source, out))
}

fn inflate_into(source: &[u8], out: &mut [u8]) -> Result<usize, HRESULT> {
    thread_local! {
        static INFLATE: std::cell::RefCell<zlib_rs::Inflate> =
            std::cell::RefCell::new(zlib_rs::Inflate::new(true, 15));
    }
    INFLATE.with_borrow_mut(|state| {
        state.reset(true);
        // `Inflate::decompress` cannot distinguish a valid empty stream from
        // an insufficient buffer when `avail_out == 0`, so use a 1-byte scratch
        // destination and verify `written <= out_len` afterward.
        let out_len = out.len();
        let mut scratch = [0u8; 1];
        let dest = if out_len == 0 { &mut scratch[..] } else { out };
        let (mut in_pos, mut out_pos) = (0usize, 0usize);
        let status = loop {
            match state.decompress(
                &source[in_pos..],
                &mut dest[out_pos..],
                zlib_rs::InflateFlush::NoFlush,
            ) {
                Ok(zlib_rs::Status::StreamEnd) => break Ok(zlib_rs::Status::StreamEnd),
                Ok(zlib_rs::Status::Ok) => {
                    let next_in = state.total_in() as usize;
                    let next_out = state.total_out() as usize;
                    if next_in == in_pos && next_out == out_pos {
                        break Ok(zlib_rs::Status::BufError);
                    }
                    in_pos = next_in;
                    out_pos = next_out;
                }
                other => break other,
            }
        };
        let written = state.total_out() as usize;
        match status {
            Ok(zlib_rs::Status::StreamEnd) if written <= out_len => Ok(written),
            other => {
                tracing::debug!(?other, "dstorage: zlib stream");
                Err(INVALID_DATA)
            }
        }
    })
}

/// The BCPack format's constant tables, parsed once for the process. If
/// they do not parse every BCPack request fails: one warning, then debug.
fn bcpack_tables() -> Result<&'static Tables, HRESULT> {
    static TABLES: OnceLock<Result<Tables, String>> = OnceLock::new();
    static WARNED: AtomicBool = AtomicBool::new(false);
    match TABLES.get_or_init(load_bcpack_tables) {
        Ok(tables) => Ok(tables),
        Err(why) if !WARNED.swap(true, Ordering::Relaxed) => {
            tracing::warn!("dstorage: BCPack requests fail: {why}");
            Err(E_NOTIMPL)
        }
        Err(_) => {
            tracing::trace!("dstorage: BCPack request failed: no tables");
            Err(E_NOTIMPL)
        }
    }
}

/// The tables MiamiVice ships with.
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// A compressed request's source: borrowed from memory, or read from the
/// file.
fn read_source(
    request: &Request,
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<Cow<'static, [u8]>, HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: read the source");
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        let bytes = unsafe { std::slice::from_raw_parts(request.source.cast(), size) };
        return Ok(Cow::Borrowed(bytes));
    }
    let mut bytes = vec![0; size];
    read_into(request, &mut bytes, merged, tier)?;
    Ok(Cow::Owned(bytes))
}

/// Fills `out` (the source size) from the request's file or memory.
fn read_into(
    request: &Request,
    out: &mut [u8],
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<(), HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: read");
    stats::timed(Phase::Read, || read_from(request, out, merged, tier))
}

/// Performs the physical read (layout, NCQ overlapped, or sync handle) for `[offset..offset + out.len())`.
fn read_disk_range(file: &File, offset: u64, out: &mut [u8], tier: HddTier) -> Result<(), HRESULT> {
    let _audio_read = (file.audio && hdd_mode()).then(AudioRead::begin);
    let _cutscene_read =
        (!file.audio && (file.cutscene || tier >= HddTier::Cutscene) && hdd_mode()).then(CutsceneRead::begin);
    // The HDD layout holds the load's ranges in one file read front to back.
    if layout::active() {
        let _hdd_permit = HddIoPermit::acquire_for_tier(file.rotational, tier);
        if layout::read(&file.host_path, offset, out) {
            prefetch::record_disk_read(&file.host_path, offset, out.len().min(u32::MAX as usize) as u32);
            return Ok(());
        }
    }
    let res = if file.rotational
        && !hdd_play_phase()
        && !(file.audio && hdd_audio_plain())
        && hdd_overlapped_qd() > 0
        && let Some(ov_file) = file.overlapped.as_ref()
    {
        ncq_read(
            ov_file.as_raw_handle() as usize,
            offset,
            out,
            ncq_tier_for_hdd(file.audio, tier),
        )
    } else {
        let _hdd_permit = if file.audio && hdd_audio_plain() {
            None
        } else {
            HddIoPermit::acquire_for_tier(file.rotational, tier)
        };
        let reader = file.reader();
        let handle = reader.as_ref().unwrap_or(&file.file);
        let mut done = 0;
        let read = loop {
            if done == out.len() {
                break Ok(());
            }
            match handle.seek_read(&mut out[done..], offset + done as u64) {
                Ok(0) => break Err(END_OF_FILE),
                Ok(n) => done += n,
                Err(error) => break Err(from_win32(&error)),
            }
        };
        if let Some(r) = reader {
            file.give_back(r);
        }
        read
    };
    if res.is_ok() {
        prefetch::record_disk_read(&file.host_path, offset, out.len().min(u32::MAX as usize) as u32);
    }
    res
}

/// Serves sequential rotational HDD reads from a sliding 2-4 MiB read-ahead window so
/// small sequential chunks (cutscenes, `movies.rpf`, asset streams) avoid per-read seeks.
fn read_with_seq_ahead(file: &File, offset: u64, out: &mut [u8], tier: HddTier) -> Result<(), HRESULT> {
    if !file.rotational
        || file.audio
        || hdd_play_phase()
        || file.file_len == 0
        || out.is_empty()
        || out.len() > SEQ_MAX_REQ
        || offset.saturating_add(out.len() as u64) > file.file_len
    {
        return read_disk_range(file, offset, out, tier);
    }

    let req_end = offset + out.len() as u64;
    let mut prefix_win: Option<(Arc<SeqWindow>, usize)> = None;
    let mut new_win_info: Option<(Arc<SeqWindow>, u64, usize)> = None;

    {
        let mut cache = file.seq_cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(win) = cache.active.as_ref() {
            let win_end = win.offset + win.span as u64;
            if offset >= win.offset && req_end <= win_end {
                let win = Arc::clone(win);
                cache.last_end = cache.last_end.max(req_end);
                cache.streak = cache.streak.saturating_add(1);
                drop(cache);
                if win.wait_and_copy(offset, out) {
                    return Ok(());
                }
                return read_disk_range(file, offset, out, tier);
            }
            if offset >= win.offset && offset < win_end && req_end > win_end {
                let prefix_len = (win_end - offset) as usize;
                prefix_win = Some((Arc::clone(win), prefix_len));
            }
        }

        let is_forward_seq = prefix_win.is_some()
            || (offset >= cache.last_end && offset - cache.last_end <= SEQ_FORWARD_GAP);
        let initial_cutscene =
            file.cutscene && cache.active.is_none() && cache.last_end == 0;
        if initial_cutscene || is_forward_seq {
            cache.streak = if file.cutscene {
                cache.streak.max(1).saturating_add(1)
            } else {
                cache.streak.saturating_add(1)
            };
        } else {
            cache.streak = 0;
            cache.active = None;
            cache.last_end = req_end;
            drop(cache);
            return read_disk_range(file, offset, out, tier);
        }

        cache.last_end = req_end;
        if cache.streak >= 2 {
            let fetch_start = prefix_win
                .as_ref()
                .map_or(offset, |(w, _)| w.offset + w.span as u64);
            let need_after = (req_end - fetch_start) as usize;
            let avail = file.file_len.saturating_sub(fetch_start);
            if avail >= need_after as u64 {
                let target = if file.cutscene && !audio_streaming() {
                    SEQ_CUTSCENE_WINDOW_BYTES
                } else {
                    SEQ_WINDOW_BYTES
                };
                let span = (target as u64).min(avail).max(need_after as u64) as usize;
                let win = Arc::new(SeqWindow {
                    offset: fetch_start,
                    span,
                    state: Mutex::new(SeqWindowState::Reading),
                    ready: Condvar::new(),
                });
                cache.active = Some(Arc::clone(&win));
                new_win_info = Some((win, fetch_start, need_after));
            }
        }
    }

    let prefix_done = match prefix_win {
        Some((pwin, plen)) if pwin.wait_and_copy(offset, &mut out[..plen]) => plen,
        _ => 0,
    };

    if let Some((win, fetch_start, _)) = new_win_info {
        // If prefix copy succeeded, we only need `out[prefix_done..]` from `win` at `fetch_start`;
        // if prefix copy failed, `fetch_start` might be past `offset`, so fall back cleanly below.
        if prefix_done == 0 && fetch_start > offset {
            let mut g = win.state.lock().unwrap_or_else(|e| e.into_inner());
            *g = SeqWindowState::Failed;
            win.ready.notify_all();
            drop(g);
            return read_disk_range(file, offset, out, tier);
        }
        let mut guard = SeqWindowGuard {
            win: &win,
            published: false,
        };
        let mut buf = vec![0u8; win.span];
        match read_disk_range(file, fetch_start, &mut buf, tier) {
            Ok(()) => {
                let out_slice = &mut out[prefix_done..];
                let ok = win.copy_slice(&buf, offset + prefix_done as u64, out_slice);
                let mut g = win.state.lock().unwrap_or_else(|e| e.into_inner());
                *g = SeqWindowState::Ready(buf);
                guard.published = true;
                win.ready.notify_all();
                drop(g);
                if ok {
                    return Ok(());
                }
            }
            Err(_) => {
                let mut g = win.state.lock().unwrap_or_else(|e| e.into_inner());
                *g = SeqWindowState::Failed;
                guard.published = true;
                win.ready.notify_all();
            }
        }
    }

    read_disk_range(file, offset + prefix_done as u64, &mut out[prefix_done..], tier)
}

#[cfg(test)]
fn read_raw_range(file: &File, offset: u64, out: &mut [u8], urgent: bool) -> Result<(), HRESULT> {
    let tier = if file.audio {
        HddTier::Audio
    } else if urgent {
        HddTier::Cutscene
    } else {
        HddTier::Normal
    };
    read_raw_range_with_tier(file, offset, out, tier)
}

fn read_raw_range_with_tier(file: &File, offset: u64, out: &mut [u8], tier: HddTier) -> Result<(), HRESULT> {
    if layout::active() {
        let _hdd_permit = HddIoPermit::acquire_for_tier(file.rotational, tier);
        if layout::read(&file.host_path, offset, out) {
            prefetch::record_disk_read(&file.host_path, offset, out.len().min(u32::MAX as usize) as u32);
            return Ok(());
        }
    }
    read_with_seq_ahead(file, offset, out, tier)
}

fn read_from(
    request: &Request,
    out: &mut [u8],
    merged: Option<&MergedRead>,
    tier: HddTier,
) -> Result<(), HRESULT> {
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `out.len()` bytes until completion.
        out.copy_from_slice(unsafe { std::slice::from_raw_parts(request.source.cast(), out.len()) });
        return Ok(());
    }
    // SAFETY: a file object we created; the title keeps it open.
    let file = &unsafe { &*request.source.cast::<Instance<File>>() }.state;
    if let Some(batch) = merged
        && batch.source == request.source as usize
    {
        return batch.read_slice(file, request.offset, out, tier);
    }
    read_raw_range_with_tier(file, request.offset, out, tier)
}

type NcqReply = Arc<(Mutex<Option<Result<Vec<u8>, HRESULT>>>, Condvar)>;

/// NCQ issue order: an audio archive's reads first, then reads into
/// buffers the title waits on, then the rest. Within a tier, by file and
/// offset. Before, audio reads had no tier of their own and, sorted by
/// file handle, could wait behind every other file's batch.
const NCQ_NORMAL: u8 = 0;
const NCQ_URGENT: u8 = 1;
const NCQ_AUDIO: u8 = 2;

/// Slots of the HDD queue that texture and world reads leave to audio and
/// urgent reads. With every slot full of long texture reads, a sound bank
/// read waited for one of them to finish, heard as crackle and lag.
const NCQ_RESERVED: usize = 2;

/// Whether a read of `tier` may take a slot with `in_flight` of `qd` taken.
/// While sound streams, texture and world reads keep at most
/// [`OTHER_READS_DURING_AUDIO`] in flight, so the title's own sound reads
/// (which never pass this queue) find the disk nearly free.
#[cfg(test)]
fn ncq_may_issue(tier: u8, in_flight: usize, qd: usize, sound_streaming: bool) -> bool {
    ncq_may_issue_for(tier, in_flight, qd, sound_streaming, false)
}

fn ncq_may_issue_for(
    tier: u8,
    in_flight: usize,
    qd: usize,
    sound_streaming: bool,
    cutscene_active: bool,
) -> bool {
    let limit = if tier != NCQ_NORMAL {
        qd
    } else if sound_streaming || cutscene_active {
        qd.min(OTHER_READS_DURING_AUDIO)
    } else if qd > NCQ_RESERVED * 2 {
        qd - NCQ_RESERVED
    } else {
        qd
    };
    in_flight < limit
}

#[cfg(test)]
fn ncq_tier(audio: bool, urgent: bool) -> u8 {
    if audio {
        NCQ_AUDIO
    } else if urgent {
        NCQ_URGENT
    } else {
        NCQ_NORMAL
    }
}

fn ncq_tier_for_hdd(audio: bool, tier: HddTier) -> u8 {
    if audio || tier == HddTier::Audio {
        NCQ_AUDIO
    } else if tier >= HddTier::Cutscene {
        NCQ_URGENT
    } else {
        NCQ_NORMAL
    }
}

struct NcqJob {
    file_handle: usize,
    offset: u64,
    len: u32,
    tier: u8,
    buf: Vec<u8>,
    reply: NcqReply,
}

/// [`sort_ncq_backlog_from`] with no read issued yet.
#[cfg(test)]
fn sort_ncq_backlog(backlog: &mut [NcqJob]) {
    sort_ncq_backlog_from(backlog, None);
}

/// Orders the backlog so that `.pop()` issues the highest tier first and, within a tier, sweeps
/// the disk one way (C-SCAN): from `head` (where the last read issued ended) upward in
/// `(file_handle, offset)`, then from the lowest again. Sorted plainly ascending, a read below the
/// head that came in while the head was further on went next, and the head went back and forth.
fn sort_ncq_backlog_from(backlog: &mut [NcqJob], head: Option<(usize, u64)>) {
    let behind = |j: &NcqJob| head.is_some_and(|h| (j.file_handle, j.offset) < h);
    backlog.sort_unstable_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| (behind(b), b.file_handle, b.offset).cmp(&(behind(a), a.file_handle, a.offset)))
    });
}

struct NcqDispatcher {
    wake_event: usize,
    pending: Arc<Mutex<Vec<NcqJob>>>,
}

/// Counts an NCQ read in [`hdd_io_active`]. It takes no [`HddIoPermit`]: the dispatcher's queue
/// depth and [`ncq_may_issue`] bound what reaches the disk, and it issues in sweep order, which
/// the drive's own queue keeps or improves on.
struct NcqActiveGuard;
impl NcqActiveGuard {
    fn new() -> Self {
        HDD_IO_ACTIVE.fetch_add(1, Ordering::AcqRel);
        Self
    }
}
impl Drop for NcqActiveGuard {
    fn drop(&mut self) {
        HDD_IO_ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

fn ncq_dispatcher() -> Option<&'static NcqDispatcher> {
    use windows_sys::Win32::System::Threading::CreateEventW;
    static DISP: OnceLock<Option<NcqDispatcher>> = OnceLock::new();
    DISP.get_or_init(|| {
        // SAFETY: creating an unnamed manual-reset event valid for process lifetime.
        let wake = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if wake.is_null() {
            return None;
        }
        let wake_addr = wake as usize;
        let qd = hdd_overlapped_qd().clamp(1, 63);
        let pending = Arc::new(Mutex::new(Vec::new()));
        let disp_pending = Arc::clone(&pending);
        let disp = NcqDispatcher {
            wake_event: wake_addr,
            pending,
        };
        if std::thread::Builder::new()
            .name("dstorage hdd-ncq".into())
            .spawn(move || ncq_dispatcher_loop(wake_addr, qd, disp_pending))
            .is_err()
        {
            return None;
        }
        Some(disp)
    })
    .as_ref()
}

fn complete_ncq(reply: &NcqReply, res: Result<Vec<u8>, HRESULT>) {
    let mut g = reply.0.lock().unwrap_or_else(|e| e.into_inner());
    *g = Some(res);
    reply.1.notify_all();
}

fn ncq_dispatcher_loop(wake_event: usize, max_qd: usize, pending: Arc<Mutex<Vec<NcqJob>>>) {
    use windows_sys::Win32::Foundation::{
        ERROR_HANDLE_EOF, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING, GetLastError, HANDLE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::ReadFile;
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, ResetEvent, THREAD_PRIORITY_BELOW_NORMAL, WaitForMultipleObjects,
        WaitForSingleObject, GetCurrentThread, SetThreadPriority,
    };

    // SAFETY: lower thread priority so game/render threads stay responsive.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };

    struct InFlightSlot {
        file_handle: usize,
        event: usize,
        ov: OVERLAPPED,
        buf: Vec<u8>,
        reply: NcqReply,
    }

    let mut free_events = Vec::with_capacity(max_qd);
    for _ in 0..max_qd {
        // SAFETY: manual-reset unnamed event.
        let ev = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if !ev.is_null() {
            free_events.push(ev as usize);
        }
    }
    if free_events.is_empty() {
        return;
    }
    let effective_qd = max_qd.min(free_events.len());
    let mut backlog: Vec<NcqJob> = Vec::new();
    let mut in_flight: Vec<Box<InFlightSlot>> = Vec::with_capacity(effective_qd);
    // Where the last read issued ends: the sweep goes on from here.
    let mut head: Option<(usize, u64)> = None;

    loop {
        // 1. Finish any in-flight overlapped reads whose event is signaled.
        let mut idx = 0;
        while idx < in_flight.len() {
            // SAFETY: event handle belongs to this dispatcher and outlives the wait.
            let signaled = unsafe { WaitForSingleObject(in_flight[idx].event as HANDLE, 0) } == WAIT_OBJECT_0;
            if signaled {
                let mut slot = in_flight.swap_remove(idx);
                let mut transferred = 0u32;
                // SAFETY: `slot` stayed pinned in its `Box` while `ReadFile` ran; event signaled completion.
                let ok = unsafe {
                    GetOverlappedResult(slot.file_handle as HANDLE, &slot.ov, &mut transferred, 0)
                };
                if ok != 0 {
                    slot.buf.truncate(transferred as usize);
                    complete_ncq(&slot.reply, Ok(slot.buf));
                } else {
                    // SAFETY: plain GetLastError query right after Win32 call.
                    let err = unsafe { GetLastError() };
                    if err == ERROR_IO_INCOMPLETE {
                        in_flight.push(slot);
                        idx += 1;
                        continue;
                    }
                    if err == ERROR_HANDLE_EOF {
                        slot.buf.truncate(transferred as usize);
                        complete_ncq(&slot.reply, Ok(slot.buf));
                    } else {
                        complete_ncq(
                            &slot.reply,
                            Err(from_win32(&std::io::Error::from_raw_os_error(err as i32))),
                        );
                    }
                }
                free_events.push(slot.event);
            } else {
                idx += 1;
            }
        }

        // 2. Reset wake event before draining pending queue so no wake is lost.
        // SAFETY: manual-reset wake event handle.
        unsafe { ResetEvent(wake_event as HANDLE) };
        {
            let mut q = pending.lock().unwrap_or_else(|e| e.into_inner());
            if !q.is_empty() {
                backlog.extend(q.drain(..));
            }
        }

        // 3. Keep backlog ordered so `.pop()` issues audio, then urgent reads first,
        //    and within each tier sweep on upward from where the last read issued ended (C-SCAN).
        if !backlog.is_empty() {
            sort_ncq_backlog_from(&mut backlog, head);
        }

        // 4. Issue up to `effective_qd` overlapped reads concurrently for HDD NCQ;
        //    texture and world reads leave the last slots to audio and cutscene ones.
        let sound_streaming = audio_streaming();
        let cutscene_active = cutscene_streaming();
        let mut held_back = false;
        while in_flight.len() < effective_qd {
            let Some(job) = backlog.pop() else {
                break;
            };
            if !ncq_may_issue_for(
                job.tier,
                in_flight.len(),
                effective_qd,
                sound_streaming,
                cutscene_active,
            ) {
                // The backlog pops its highest tier first: what is left is all normal.
                backlog.push(job);
                held_back = true;
                break;
            }
            let Some(ev) = free_events.pop() else {
                backlog.push(job);
                break;
            };
            // SAFETY: `ev` is an unused manual-reset event in `free_events`.
            unsafe { ResetEvent(ev as HANDLE) };
            // SAFETY: zero-initialized OVERLAPPED struct populated with 64-bit offset and event.
            let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
            ov.Anonymous.Anonymous.Offset = job.offset as u32;
            ov.Anonymous.Anonymous.OffsetHigh = (job.offset >> 32) as u32;
            ov.hEvent = ev as HANDLE;
            head = Some((job.file_handle, job.offset.saturating_add(u64::from(job.len))));
            let mut buf = job.buf;
            if buf.len() < job.len as usize {
                buf.resize(job.len as usize, 0);
            }
            let mut slot = Box::new(InFlightSlot {
                file_handle: job.file_handle,
                event: ev,
                ov,
                buf,
                reply: job.reply,
            });
            let mut sync_read = 0u32;
            // SAFETY: `slot.ov` and `slot.buf` are heap-pinned inside `Box<InFlightSlot>` until removed.
            let ok = unsafe {
                ReadFile(
                    slot.file_handle as HANDLE,
                    slot.buf.as_mut_ptr(),
                    job.len,
                    &mut sync_read,
                    &raw mut slot.ov,
                )
            };
            if ok != 0 {
                slot.buf.truncate(sync_read as usize);
                complete_ncq(&slot.reply, Ok(slot.buf));
                free_events.push(slot.event);
            } else {
                // SAFETY: immediate error query for ReadFile.
                let err = unsafe { GetLastError() };
                if err == ERROR_IO_PENDING {
                    in_flight.push(slot);
                } else if err == ERROR_HANDLE_EOF {
                    slot.buf.truncate(sync_read as usize);
                    complete_ncq(&slot.reply, Ok(slot.buf));
                    free_events.push(slot.event);
                } else {
                    complete_ncq(
                        &slot.reply,
                        Err(from_win32(&std::io::Error::from_raw_os_error(err as i32))),
                    );
                    free_events.push(slot.event);
                }
            }
        }

        // 5. Wait for either new pending work or any in-flight overlapped completion.
        let need_wait = backlog.is_empty() || in_flight.len() >= effective_qd || held_back;
        if need_wait {
            let mut handles = Vec::with_capacity(1 + in_flight.len());
            handles.push(wake_event as HANDLE);
            for slot in &in_flight {
                handles.push(slot.event as HANDLE);
            }
            // SAFETY: up to 64 valid waitable event handles (1 wake + max 63 slots).
            unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE) };
        }
    }
}

fn ncq_read(raw_handle: usize, offset: u64, out: &mut [u8], tier: u8) -> Result<(), HRESULT> {
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::SetEvent;
    const SCRATCH_CAP: usize = 8 << 20;
    thread_local! {
        static NCQ_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    }
    let Some(disp) = ncq_dispatcher() else {
        return Err(E_OUTOFMEMORY);
    };
    let _active = NcqActiveGuard::new();
    let mut done = 0usize;
    while done < out.len() {
        let want = (out.len() - done).min(i32::MAX as usize) as u32;
        let mut buf = NCQ_SCRATCH
            .try_with(|cell| {
                cell.try_borrow_mut()
                    .map(|mut s| std::mem::take(&mut *s))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        buf.resize(want as usize, 0);
        let reply: NcqReply = Arc::new((Mutex::new(None), Condvar::new()));
        {
            let mut q = disp.pending.lock().unwrap_or_else(|e| e.into_inner());
            q.push(NcqJob {
                file_handle: raw_handle,
                offset: offset + done as u64,
                len: want,
                tier,
                buf,
                reply: Arc::clone(&reply),
            });
        }
        // SAFETY: manual-reset wake event handle valid for process lifetime.
        unsafe { SetEvent(disp.wake_event as HANDLE) };
        let chunk = {
            let mut g = reply.0.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(res) = g.take() {
                    break res?;
                }
                g = reply.1.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        if chunk.is_empty() {
            return Err(END_OF_FILE);
        }
        let n = chunk.len().min(out.len() - done);
        out[done..done + n].copy_from_slice(&chunk[..n]);
        done += n;
        if chunk.capacity() <= SCRATCH_CAP {
            let _ = NCQ_SCRATCH.try_with(|cell| {
                if let Ok(mut s) = cell.try_borrow_mut()
                    && chunk.capacity() > s.capacity()
                {
                    *s = chunk;
                }
            });
        }
    }
    Ok(())
}

/// Runs `fill` on the destination's first `len` bytes; `fill` returns how
/// many it produced. GPU-visible destinations are host memory like the
/// rest (GPU address = CPU address), so the address is written in place.
/// `into` is where the destination lies, asked at the request's enqueue
/// ([`Command::Read`]). One inside a mip handle's transient buffer
/// (`mivc_gpu::mips::read_into`) is the layer's own memory: written
/// there, with nothing announced. One that is a handle, or that runs past
/// such a buffer, is no memory to write: the request fails.
fn into_destination(
    request: &Request,
    into: Option<&Destination>,
    len: usize,
    fill: impl FnOnce(&mut [u8]) -> Result<usize, HRESULT>,
) -> Result<(), HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: into the destination");
    match into {
        Some(Destination::Title) => {}
        Some(Destination::Buffer(_)) => {
            // SAFETY: the buffer holds the request's `destination_size`
            // bytes, at least `len`, and the request's hold keeps them until
            // it has run.
            let whole = request.destination_size as usize;
            let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), whole) };
            let written = fill(&mut out[..len])?;
            // Zero any trailing bytes so pooled mip buffers never leak stale data into detilers.
            zero_rest(out, written);
            return Ok(());
        }
        // (None: a page destination, which `execute` fails before.)
        Some(Destination::Refused) | None => return Err(E_INVALIDARG),
    }
    // Opens the guarded blocks. `fill` writes from user mode (a file read is
    // read beside first, see `execute`), so a block guarded again meanwhile
    // faults into the guard instead of failing the write.
    mivc_gpu::kernel_write_begins(request.destination as usize, len);
    // SAFETY: the title's destination holds `destination_size` bytes, at
    // least `len`, and nothing else writes it until completion.
    let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
    let done = fill(out);
    // The GPU side is told the bytes changed once they are in: `fill` reads
    // the file and decodes, and told before it a submission or a texture
    // drain that began meanwhile took the destination half written, with
    // nothing to tell it again. (After a failure too: part may be written.)
    mivc_gpu::kernel_wrote(request.destination as usize, len);
    done.map(drop)
}

/// Zeroes `out` past `written` so pooled destination buffers stay clean.
fn zero_rest(out: &mut [u8], written: usize) {
    if let Some(rest) = out.get_mut(written..) {
        rest.fill(0);
    }
}

/// Slots by the 2020 order, which the argument shapes at
/// the title's call sites match (0x18, 0x20, 0x30 and 0x40 are called).
/// Spare slots follow, as on the factory: a method a newer interface adds
/// logs its offset instead of jumping into whatever lies past the table.
static QUEUE_VTABLE: Methods<16> = Methods([
    missing::<0> as *const (),
    add_ref_instance::<Queue> as *const (),
    release::<Queue> as *const (),
    enqueue_request as *const (), // 0x18
    enqueue_status as *const (),  // 0x20
    missing::<5> as *const (),    // 0x28 (2020: fence signal)
    submit as *const (),          // 0x30
    missing::<7> as *const (),    // 0x38 (2020: cancel by tag)
    close as *const (),           // 0x40
    missing::<9> as *const (),    // 0x48 (2020: error event)
    missing::<10> as *const (),   // 0x50 (2020: error record)
    missing::<11> as *const (),   // 0x58 (2020: queue info)
    missing::<12> as *const (),
    missing::<13> as *const (),
    missing::<14> as *const (),
    missing::<15> as *const (),
]);

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "dstorage",
        dlls: &["xcrdapi.dll"],
        exports: vec![hle_export!(DStorageGetFactory)],
    }
}

#[cfg(test)]
mod queue_tests {
    #[test]
    fn the_rest_of_a_buffer_destination_is_zeroed() {
        let mut out = [0xA5u8; 16];
        super::zero_rest(&mut out, 10);
        assert_eq!(out[..10], [0xA5; 10]);
        assert_eq!(out[10..], [0; 6]);
        let mut full = [0xA5u8; 4];
        super::zero_rest(&mut full, 4);
        assert_eq!(full, [0xA5; 4]);
        super::zero_rest(&mut full, 9);
        assert_eq!(full, [0xA5; 4]);
    }

    #[test]
    fn only_audio_archives_get_the_hdd_off_handling() {
        use super::audio_reads_plain;
        assert!(audio_reads_plain(true, true));
        assert!(!audio_reads_plain(true, false));
        assert!(!audio_reads_plain(false, true));
        assert!(!audio_reads_plain(false, false));
    }

    #[test]
    fn hdd_load_only_is_off_by_default_and_parses_overrides() {
        use super::{parse_default_on, parse_load_only};
        assert!(!parse_load_only(None));
        assert!(!parse_load_only(Some("")));
        assert!(!parse_load_only(Some("0")));
        assert!(!parse_load_only(Some(" OFF ")));
        assert!(!parse_load_only(Some("false")));
        assert!(!parse_load_only(Some("no")));
        assert!(parse_load_only(Some("1")));
        assert!(parse_load_only(Some("on")));
        assert!(parse_load_only(Some("TRUE")));
        assert!(parse_default_on(None));
        assert!(!parse_default_on(Some("0")));
    }

    #[test]
    fn no_play_phase_before_the_world_is_entered() {
        // Nothing in the tests enters the world, so HDD handling stays on.
        assert!(!super::WORLD_ENTERED.load(std::sync::atomic::Ordering::Relaxed) || super::hdd_play_phase() == super::hdd_load_only());
    }

    use super::*;

    #[test]
    fn invalid_source_errors_include_a_repair_hint() {
        assert!(failure_hint(INVALID_DATA).is_some_and(|hint| {
            hint.contains("compressed source") && hint.contains("verify its game files")
        }));
        assert!(failure_hint(END_OF_FILE).is_some_and(|hint| {
            hint.contains("requested range") && hint.contains("file size")
        }));
        assert_eq!(failure_hint(E_INVALIDARG), None);
    }

    /// The queue's table has spare slots past the 2020 ones, each its own
    /// logging stub, so a newer method never jumps past the table.
    #[test]
    fn the_queue_table_has_room_after_its_last_method() {
        let table = &QUEUE_VTABLE.0;
        assert!(table.len() >= 16, "{} slots", table.len());
        let spares = &table[12..];
        assert!(spares.iter().all(|f| !f.is_null()));
        for (i, f) in spares.iter().enumerate() {
            assert!(!spares[..i].contains(f), "spare slot {} repeats", 12 + i);
        }
    }

    #[test]
    fn the_staging_gate_charges_plain_files_and_the_overlapping_decode_buffers() {
        let base = Request {
            options: 0, destination: std::ptr::null_mut(), _page_offset: 0, destination_size: 64 << 20,
            source: std::ptr::null(), offset: 0, source_size: 8 << 20, intermediate_size: 24 << 20,
            tag: 0, name: std::ptr::null(),
        };
        let size = |options| staging_bytes(&Request { options, ..base });
        assert_eq!(size(0) * 4, STAGING);
        assert_eq!(size(MEMORY_SOURCE), 0);
        assert_eq!(size(ZLIB), 8 << 20);
        assert_eq!(size(ZLIB | 2), STAGING);
        assert_eq!(size(MEMORY_SOURCE | ZLIB | 2), 24 << 20);
    }

    fn queue_for_test() -> *mut Instance<Queue> {
        let desc = QueueDesc { source_type: 0, capacity: 8, priority: 0, name: std::ptr::null(), unknown: 1 };
        let mut raw = std::ptr::null_mut();
        assert_eq!(create_queue(std::ptr::null(), &desc, std::ptr::null(), &mut raw), S_OK);
        raw.cast()
    }

    #[test]
    fn cancelling_a_queue_leaves_an_overlapping_running_read_protected() {
        let (a, b) = (queue_for_test(), queue_for_test());
        let mut bytes = [0u8; 96];
        let source = [1u8; 32];
        let at = bytes.as_ptr() as usize;
        let r = Request {
            options: MEMORY_SOURCE, destination: bytes.as_mut_ptr().cast(), _page_offset: 0, destination_size: 32,
            source: source.as_ptr().cast(), offset: 0, source_size: 32, intermediate_size: 0, tag: 0, name: std::ptr::null(),
        };
        enqueue_request(a, &r);
        enqueue_request(b, &r);
        enqueue_request(b, &Request { destination: bytes[64..].as_mut_ptr().cast(), ..r });
        assert!(destination_in_flight(at + 64, 32));

        let scheduler = scheduler().unwrap();
        let job = {
            let mut lanes = scheduler.lock();
            // SAFETY: the test holds its newly created queue until `release`.
            let id = unsafe { (*a).state.id };
            lanes.submit(id);
            assert!(lanes.destinations.meets(at, 32));
            let job = lanes.start().expect("the submitted read");
            assert_eq!(job.lane, id);
            job
        };
        close(b);
        assert!(!destination_in_flight(at + 64, 32));
        assert!(destination_in_flight(at + 31, 1));
        scheduler.lock().finish(&job, Err(E_INVALIDARG));
        assert!(!destination_in_flight(at, 32));
        release(a);
        release(b);
    }

    fn queued_read(
        seq: u64,
        request: Request,
        queued: Stamp,
        into: Option<Destination>,
        rotational: bool,
    ) -> QueuedRead {
        let tier = if !rotational {
            HddTier::Normal
        } else if matches!(into, Some(Destination::Buffer(_))) {
            HddTier::Mip
        } else {
            HddTier::Normal
        };
        QueuedRead {
            seq,
            request,
            queued,
            into,
            merged: None,
            rotational,
            audio: false,
            tier,
        }
    }

    #[test]
    fn hdd_elevator_sort_orders_reads_per_status_segment_and_skips_overlaps() {
        let mut buf = [0u8; 256];
        let dst_base = buf.as_mut_ptr();
        let src_a = 0x1000usize as *const c_void;
        let src_b = 0x2000usize as *const c_void;
        let req = |off: u64, dst_off: usize, src: *const c_void| Request {
            options: 0,
            // SAFETY: dst_off + 16 <= 256 in all test cases.
            destination: unsafe { dst_base.add(dst_off) }.cast(),
            _page_offset: 0,
            destination_size: 16,
            source: src,
            offset: off,
            source_size: 16,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        let mut status_raw = std::ptr::null_mut();
        assert_eq!(create_status_array(std::ptr::null(), 1, std::ptr::null(), std::ptr::null(), &mut status_raw), S_OK);
        let status_array: Array = status_raw.cast();
        let stamp = Stamp::now();

        let mut lane = Lane::new(0, 32);
        lane.reads.push_back(queued_read(1, req(300, 0, src_b), stamp, Some(Destination::Title), true));
        lane.reads.push_back(queued_read(2, req(200, 16, src_a), stamp, Some(Destination::Title), true));
        lane.reads.push_back(queued_read(3, req(100, 32, src_a), stamp, Some(Destination::Title), true));
        lane.statuses.push_back((10, Status { array: status_array, index: 0, submitted: stamp }));
        lane.reads.push_back(queued_read(11, req(900, 48, src_a), stamp, Some(Destination::Title), true));
        lane.reads.push_back(queued_read(12, req(400, 64, src_a), stamp, Some(Destination::Title), true));
        sort_and_merge_hdd_batches(&mut lane, 256 << 10);
        let offsets: Vec<u64> = lane.reads.iter().map(|r| r.request.offset).collect();
        assert_eq!(offsets, [100, 200, 300, 400, 900]);

        let mut overlap = Lane::new(0, 16);
        overlap.reads.push_back(queued_read(1, req(500, 0, src_a), stamp, Some(Destination::Title), true));
        overlap.reads.push_back(queued_read(2, req(100, 8, src_a), stamp, Some(Destination::Title), true));
        sort_and_merge_hdd_batches(&mut overlap, 256 << 10);
        let overlap_offsets: Vec<u64> = overlap.reads.iter().map(|r| r.request.offset).collect();
        assert_eq!(overlap_offsets, [500, 100]);
    }

    #[test]
    fn hdd_merge_boundaries_and_fallback_work() {
        let gap_limit = 256 << 10;
        let src_a = 0x1000usize as *const c_void;
        let src_b = 0x2000usize as *const c_void;
        let mut dst = vec![0u8; 4096];
        let base = dst.as_mut_ptr();
        let stamp = Stamp::now();
        let make_read = |seq: u64, off: u64, src_len: u32, dst_off: usize, src: *const c_void| {
            queued_read(
                seq,
                Request {
                    options: 0,
                    // SAFETY: dst_off + 32 <= 4096 for all test entries.
                    destination: unsafe { base.add(dst_off) }.cast(),
                    _page_offset: 0,
                    destination_size: 32,
                    source: src,
                    offset: off,
                    source_size: src_len,
                    intermediate_size: 0,
                    tag: 0,
                    name: std::ptr::null(),
                },
                stamp,
                Some(Destination::Title),
                true,
            )
        };

        // (a) Exact gap == 256 KiB merges, (b) overlapping source offsets merge,
        // (c) gap > 256 KiB splits, (d) span > 8 MiB splits.
        let mut lane = Lane::new(0, 32);
        lane.reads.push_back(make_read(0, 0, 64, 0, src_a));
        // Exact boundary: 64 + 256 KiB
        lane.reads.push_back(make_read(1, 64 + gap_limit, 64, 32, src_a));
        // Source overlap with previous range
        lane.reads.push_back(make_read(2, 64 + gap_limit + 32, 128, 64, src_a));
        // Exceeds 256 KiB gap -> new run
        lane.reads.push_back(make_read(3, 64 + gap_limit + 160 + gap_limit + 1, 64, 96, src_a));
        // Exceeds 8 MiB max span when combined with previous (starts at 10 MiB, ends past 18 MiB)
        lane.reads.push_back(make_read(4, 10 << 20, 4 << 20, 128, src_b));
        lane.reads.push_back(make_read(5, (14 << 20) + 1024, (4 << 20) + 1024, 160, src_b));
        sort_and_merge_hdd_batches(&mut lane, gap_limit);

        let merged_ptr = |i: usize| {
            lane.reads[i]
                .merged
                .as_ref()
                .map(|m| (Arc::as_ptr(m) as usize, m.offset, m.length))
        };
        let m0 = merged_ptr(0).expect("exact boundary merges");
        assert_eq!(m0, merged_ptr(1).unwrap());
        assert_eq!(m0, merged_ptr(2).unwrap());
        assert_eq!(m0.1, 0);
        assert_eq!(m0.2, (64 + gap_limit + 160) as u32);
        // Entry 3 split because gap > 256 KiB, single member so no MergedRead needed.
        assert!(merged_ptr(3).is_none());
        // Entries 4 & 5 split because 8 MiB span limit exceeded ((18 MiB + 2 KiB) - 10 MiB > 8 MiB).
        assert!(merged_ptr(4).is_none());
        assert!(merged_ptr(5).is_none());

        // (e) Failing EOF member inside a merged run falls back cleanly so valid sibling succeeds.
        let dir = std::env::temp_dir().join(format!("mivc-dstorage-merge-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("sample.bin");
        let payload: Vec<u8> = (0u8..160).collect();
        std::fs::write(&path, &payload).unwrap();
        let file = File {
            file: std::fs::File::open(&path).unwrap(),
            rotational: true,
            audio: false,
            cutscene: false,
            overlapped: None,
            host_path: String::new(),
            id: None,
            trace_path_id: 0,
            file_len: payload.len() as u64,
            readers: Readers::default(),
            seq_cache: Mutex::new(SeqCache::default()),
        };
        let batch = MergedRead {
            source: 0x1234,
            offset: 0,
            length: 220, // extends past 160-byte EOF
            phase: AtomicU8::new(MERGED_PENDING),
            state: Mutex::new(MergedState::Pending),
            ready: Condvar::new(),
        };
        let mut bad_out = [0u8; 80];
        let mut good_out = [0u8; 64];
        // Second member hits EOF -> fails with END_OF_FILE
        assert_eq!(batch.read_slice(&file, 140, &mut bad_out, HddTier::Normal), Err(END_OF_FILE));
        // Valid sibling [16..80) still succeeds via fallback individual read
        batch
            .read_slice(&file, 16, &mut good_out, HddTier::Cutscene)
            .expect("valid sibling falls back cleanly");
        assert_eq!(&good_out[..], &payload[16..80]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hdd_urgent_priority_favors_high_priority_and_caps_starvation() {
        let mut lanes = HashMap::new();
        let mut bg = Lane::new(-1, 8);
        let mut urgent = Lane::new(1, 8);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: 16,
            source: std::ptr::null(),
            offset: 0,
            source_size: 16,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        bg.reads.push_back(queued_read(1, req, Stamp::now(), Some(Destination::Title), true));
        urgent.reads.push_back(queued_read(2, req, Stamp::now(), Some(Destination::Title), true));
        lanes.insert(10, bg);
        lanes.insert(20, urgent);
        let mut clock = [0u64; PRIORITY_CLASSES];
        clock[2] = 1_000_000;
        let mut streak = 0;
        for expected_streak in 1..=HDD_URGENT_STREAK_MAX {
            assert_eq!(pick_lane_id(&lanes, &clock, &mut streak), Some(20));
            assert_eq!(streak, expected_streak);
        }
        assert_eq!(pick_lane_id(&lanes, &clock, &mut streak), Some(10));
        assert_eq!(streak, 0);
    }

    #[test]
    fn an_audio_read_on_an_hdd_counts_as_urgent_in_any_class() {
        let req = Request {
            options: MEMORY_SOURCE,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: 16,
            source: std::ptr::null(),
            offset: 0,
            source_size: 16,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        let mut with_audio = Lane::new(-1, 8);
        let mut read = queued_read(1, req, Stamp::now(), Some(Destination::Title), true);
        read.audio = true;
        with_audio.reads.push_back(read);
        assert!(lane_has_urgent_hdd_read(&with_audio));
        let mut plain = Lane::new(-1, 8);
        plain.reads.push_back(queued_read(2, req, Stamp::now(), Some(Destination::Title), true));
        assert!(!lane_has_urgent_hdd_read(&plain));
    }

    #[test]
    fn only_audio_archives_are_audio_and_cutscenes_are_separate() {
        assert!(is_audio_archive(r"F:\ggs\game\audio.rpf"));
        assert!(is_audio_archive(r"\\?\F:\GAME\AUDIO.RPF"));
        assert!(is_audio_archive("D:/game/x64/audio_sfx.rpf"));
        assert!(is_audio_archive(r"F:\ggs\videogame2\sfx\bank.awc"));
        assert!(!is_audio_archive(r"F:\ggs\videogame2\movies.rpf"));
        assert!(!is_audio_archive(r"F:\game\textures.rpf"));
        assert!(!is_audio_archive(r"F:\audio\textures.rpf"));
        assert!(!is_audio_archive(r"F:\game\audio.rpf.bak"));
        assert!(is_movie_archive(r"F:\ggs\videogame2\movies.rpf"));
        assert!(is_movie_archive(r"D:/game/movies/intro.bik"));
        assert!(is_cutscene_archive(r"F:\ggs\videogame2\movies.rpf"));
        assert!(is_cutscene_archive(r"F:\ggs\videogame2\cuts.rpf"));
        assert!(is_cutscene_archive(r"F:\ggs\videogame2\x64\cutscenes\scene.rpf"));
        assert!(!is_cutscene_archive(r"F:\game\textures.rpf"));
    }

    #[test]
    fn audio_reads_get_their_own_tier_and_one_permit_past_the_limit() {
        assert_eq!(ncq_tier(true, false), NCQ_AUDIO);
        assert_eq!(ncq_tier(true, true), NCQ_AUDIO);
        assert_eq!(ncq_tier(false, true), NCQ_URGENT);
        assert_eq!(ncq_tier(false, false), NCQ_NORMAL);
        assert_eq!(permit_limit(4, false, false), 4);
        assert_eq!(permit_limit(4, true, false), 5);
        assert_eq!(permit_limit(4, true, true), 5);
        assert_eq!(permit_limit(4, false, true), 1);
        assert_eq!(permit_limit(1, false, true), 1);
    }

    #[test]
    fn other_reads_hold_back_while_sound_streams() {
        assert!(!audio_window_open(0, 0, 10));
        assert!(audio_window_open(1, 0, 10));
        // Ended at 1000 ms: still open 200 ms later, closed after the quiet time.
        assert!(audio_window_open(0, 1001, 1200));
        assert!(!audio_window_open(0, 1001, 1000 + AUDIO_QUIET_MS));
        assert!(ncq_may_issue(NCQ_NORMAL, 13, 16, false));
        assert!(!ncq_may_issue(NCQ_NORMAL, 14, 16, false));
        assert!(ncq_may_issue(NCQ_NORMAL, 0, 16, true));
        assert!(!ncq_may_issue(NCQ_NORMAL, 1, 16, true));
        assert!(ncq_may_issue(NCQ_AUDIO, 15, 16, true));
        assert!(ncq_may_issue(NCQ_URGENT, 15, 16, true));
    }

    #[test]
    fn mixed_volume_isolation_preserves_ssd_policy_in_both_open_orders() {
        let dir = std::env::temp_dir().join(format!(
            "mivc_dstorage_mixed_vol_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let ssd_path = dir.join("ssd_archive.bin");
        let hdd_path = dir.join("hdd_archive.bin");
        std::fs::write(&ssd_path, [1u8; 4096]).unwrap();
        std::fs::write(&hdd_path, [2u8; 4096]).unwrap();

        let probe_volume = |vol: &str| match vol {
            r"\\.\C:" => Some(false),
            r"\\.\F:" => Some(true),
            _ => None,
        };

        let open_classified = |real_path: &std::path::Path, virtual_final_path: &str| {
            let file = std::fs::File::open(real_path).unwrap();
            let rotational = classify_path_rotational(Some(virtual_final_path), None, probe_volume);
            let overlapped = rotational
                .then(|| open_overlapped_file(real_path.to_str().unwrap(), false))
                .flatten();
            Instance::create(
                Object::new("dstorage file", &FILE_VTABLE),
                File {
                    file,
                    rotational,
                    audio: false,
                    cutscene: false,
                    overlapped,
                    host_path: String::new(),
                    id: None,
                    trace_path_id: 0,
                    file_len: 4096,
                    readers: Readers::default(),
                    seq_cache: Mutex::new(SeqCache::default()),
                },
            )
        };

        let file_req_with_dest = |source_ptr: usize, off: u64, size: u32, dest_ptr: *mut u8| Request {
            options: 0,
            destination: dest_ptr.cast(),
            _page_offset: 0,
            destination_size: size,
            source: source_ptr as *const c_void,
            offset: off,
            source_size: size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };

        for hdd_first in [false, true] {
            let (ssd_obj, hdd_obj) = if hdd_first {
                let h = open_classified(&hdd_path, r"\\?\F:\data\hdd_archive.bin");
                let s = open_classified(&ssd_path, r"\\?\C:\data\ssd_archive.bin");
                (s, h)
            } else {
                let s = open_classified(&ssd_path, r"\\?\C:\data\ssd_archive.bin");
                let h = open_classified(&hdd_path, r"\\?\F:\data\hdd_archive.bin");
                (s, h)
            };

            // SAFETY: both instances were created above and stay alive until released below.
            unsafe {
                let ssd_state = &(*ssd_obj.cast::<Instance<File>>()).state;
                let hdd_state = &(*hdd_obj.cast::<Instance<File>>()).state;
                assert!(!ssd_state.rotational, "SSD file must stay non-rotational (hdd_first={hdd_first})");
                assert!(ssd_state.overlapped.is_none(), "SSD file must not open an overlapped handle");
                assert!(hdd_state.rotational, "HDD file must be classified rotational (hdd_first={hdd_first})");
                if hdd_overlapped_qd() > 0 {
                    assert!(hdd_state.overlapped.is_some(), "HDD file must open an overlapped handle");
                }
            }

            // 1. Mixed queue batch: SSD reads keep exact FIFO order and `merged = None`,
            //    while HDD reads are C-SCAN sorted and coalesced.
            let mut lanes = test_lanes(STAGING);
            lanes.lanes.insert(1, Lane::new(0, 32));
            {
                let lane = lanes.lanes.get_mut(&1).unwrap();
                lane.unsubmitted.push(Command::Read(
                    file_req_with_dest(ssd_obj as usize, 900, 64, 0x10_0000 as *mut u8),
                    None,
                    None,
                ));
                lane.unsubmitted.push(Command::Read(
                    file_req_with_dest(hdd_obj as usize, 800, 64, 0x10_1000 as *mut u8),
                    None,
                    None,
                ));
                lane.unsubmitted.push(Command::Read(
                    file_req_with_dest(ssd_obj as usize, 100, 64, 0x10_2000 as *mut u8),
                    None,
                    None,
                ));
                lane.unsubmitted.push(Command::Read(
                    file_req_with_dest(hdd_obj as usize, 200, 64, 0x10_3000 as *mut u8),
                    None,
                    None,
                ));
            }
            lanes.submit(1);
            let lane = &lanes.lanes[&1];
            let seqs: Vec<u64> = lane.reads.iter().map(|r| r.seq).collect();
            // SSD reads stay at indices 0 (seq 0, off 900) and 2 (seq 2, off 100);
            // HDD reads swap into ascending offset order at indices 1 (seq 3, off 200) and 3 (seq 1, off 800).
            assert_eq!(seqs, vec![0, 3, 2, 1]);
            assert!(!lane.reads[0].rotational && lane.reads[0].merged.is_none());
            assert!(!lane.reads[2].rotational && lane.reads[2].merged.is_none());
            assert!(lane.reads[1].rotational && lane.reads[1].merged.is_some());
            assert!(lane.reads[3].rotational && lane.reads[3].merged.is_some());
            assert!(Arc::ptr_eq(
                lane.reads[1].merged.as_ref().unwrap(),
                lane.reads[3].merged.as_ref().unwrap()
            ));

            // 2. Per-request staging policy: base staging = 32 MiB, hold 10 MiB in flight.
            //    A 30 MiB SSD read (10 + 30 > 32 MiB) must be refused, while a 30 MiB HDD
            //    read (10 + 30 <= 64 MiB) is allowed under the HDD staging ceiling.
            let mut staging_lanes = test_lanes(STAGING);
            staging_lanes.lanes.insert(1, Lane::new(0, 16));
            staging_lanes.lanes.insert(2, Lane::new(0, 16));
            staging_lanes.staged = 10 << 20;

            staging_lanes.lanes.get_mut(&1).unwrap().unsubmitted.push(Command::Read(
                file_req_with_dest(ssd_obj as usize, 0, 30 << 20, 0x20_0000 as *mut u8),
                None,
                None,
            ));
            staging_lanes.submit(1);
            assert!(
                staging_lanes.start().is_none(),
                "SSD read exceeding 32 MiB base staging must not inherit 64 MiB HDD ceiling"
            );
            assert!(staging_lanes.starved);

            staging_lanes.lanes.get_mut(&2).unwrap().unsubmitted.push(Command::Read(
                file_req_with_dest(hdd_obj as usize, 0, 30 << 20, 0x500_0000 as *mut u8),
                None,
                None,
            ));
            staging_lanes.submit(2);
            let hdd_job = staging_lanes
                .start()
                .expect("HDD read within 64 MiB rotational staging ceiling should start");
            assert_eq!(hdd_job.lane, 2);
            staging_lanes.finish(&hdd_job, Ok(()));

            release(ssd_obj.cast::<Instance<File>>());
            release(hdd_obj.cast::<Instance<File>>());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dstorage_workers_are_capped_by_installed_memory() {
        assert_eq!(dstorage_workers_for(Some(15), 16), 4);
        assert_eq!(dstorage_workers_for(Some(16), 16), 4);
        assert_eq!(dstorage_workers_for(Some(17), 16), 6);
        assert_eq!(dstorage_workers_for(Some(23), 16), 6);
        assert_eq!(dstorage_workers_for(Some(24), 16), 6);
        assert_eq!(dstorage_workers_for(Some(25), 16), 12);
        assert_eq!(dstorage_workers_for(Some(31), 24), 12);
        assert_eq!(dstorage_workers_for(Some(32), 16), 12);
        assert_eq!(dstorage_workers_for(Some(33), 32), 16);
        assert_eq!(dstorage_workers_for(Some(63), 32), 16);
        assert_eq!(dstorage_workers_for(Some(64), 32), 16);
        assert_eq!(dstorage_workers_for(Some(65), 32), 24);
        assert_eq!(dstorage_workers_for(Some(128), 32), 24);
        assert_eq!(dstorage_workers_for(None, 12), 8);
        assert_eq!(dstorage_workers_for(Some(32), 4), 4);
        assert_eq!(dstorage_workers_for(Some(16), 0), 1);
    }

    #[test]
    fn queue_priority_preserves_all_four_console_classes() {
        let classes = [-1, 0, 1, 2].map(|priority| Lane::new(priority, 8).class);
        assert_eq!(classes, [0, 1, 2, 3]);
        assert_eq!(Lane::new(i8::MIN, 8).class, 0);
        assert_eq!(Lane::new(i8::MAX, 8).class, 3);
    }

    #[test]
    fn realtime_lane_has_its_own_virtual_clock_after_high_starts() {
        let mut lanes = test_lanes(32 << 20);
        lanes.lanes.insert(1, Lane::new(1, 8));
        lanes.lanes.insert(2, Lane::new(1, 8));
        lanes.lanes.insert(3, Lane::new(2, 8));
        push_read(&mut lanes, 1, 1 << 20);
        push_read(&mut lanes, 2, 1 << 20);
        push_read(&mut lanes, 3, 1 << 20);
        // The first high request ties at virtual time zero and starts before
        // real-time; once high's clock has moved, real-time goes before the
        // other high lane (the three-class clamp merged the two).
        let high = lanes.start().expect("a high-priority request starts");
        assert_eq!(high.lane, 1);
        lanes.finish(&high, Ok(()));
        let realtime = lanes.start().expect("the real-time request starts next");
        assert_eq!(realtime.lane, 3);
        lanes.finish(&realtime, Ok(()));
    }

    fn test_lanes(staging: u64) -> Lanes {
        Lanes {
            lanes: HashMap::new(),
            destinations: Default::default(),
            next_id: 0,
            next_seq: 0,
            staged: 0,
            staging,
            starved: false,
            blocked: None,
            clock: [0; PRIORITY_CLASSES],
            now: 0,
            lane_now: [0; PRIORITY_CLASSES],
            hdd_urgent_streak: 0,
            rot_normal_running: 0,
            worker_count: 0,
        }
    }

    fn test_req(source_size: u32, options: u64) -> Request {
        Request {
            options,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: source_size,
            source: std::ptr::null(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    fn push_read(lanes: &mut Lanes, id: u64, source_size: u32) {
        lanes
            .lanes
            .get_mut(&id)
            .unwrap()
            .unsubmitted
            .push(Command::Read(test_req(source_size, 0), None, None));
        lanes.submit(id);
    }

    #[test]
    fn start_bypasses_head_of_line_blocking_across_lanes_and_allows_first_large_request() {
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 8));
        lanes.lanes.insert(2, Lane::new(0, 8));

        // First large request (> staging) is still allowed when staged == 0.
        push_read(&mut lanes, 1, 20 << 20);
        let mut large = lanes.start().expect("first large request allowed");
        assert_eq!(large.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.release_staging(&mut large);
        assert_eq!(lanes.staged, 0);
        assert_eq!(large.staging, 0);
        lanes.finish(&large, Ok(()));
        assert_eq!(lanes.staged, 0);

        // Hold 10 MiB in flight; high-priority lane 1 wants 12 MiB (doesn't fit),
        // normal-priority lane 2 wants 4 MiB (fits) -> lane 2 starts instead of HoL blocking.
        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB request fits");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 4 << 20);

        let small = lanes.start().expect("smaller lane 2 request bypasses HoL");
        assert_eq!(small.lane, 2);
        assert_eq!(lanes.staged, 14 << 20);
        assert!(!lanes.starved);

        // Now only lane 1's 12 MiB remains and doesn't fit -> starved.
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        lanes.finish(&small, Ok(()));
        assert_eq!(lanes.staged, 0);
        let now_fits = lanes.start().expect("lane 1 fits once staging freed");
        assert_eq!(now_fits.lane, 1);
        lanes.finish(&now_fits, Ok(()));
    }

    #[test]
    fn start_prevents_hol_starvation_under_sustained_small_requests() {
        // 1. Sustained stream of small requests while a holding job keeps staging > 0.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        assert_eq!(lanes.staged, 10 << 20);

        push_read(&mut lanes, 1, 12 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        let mut bypasses = 0usize;
        for _ in 0..(MAX_HOL_BYPASS + 4) {
            if let Some(job) = lanes.start() {
                assert_eq!(job.lane, 2, "only small fitting requests may bypass hold");
                bypasses += 1;
                lanes.finish(&job, Ok(()));
                push_read(&mut lanes, 2, 2 << 20);
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(bypasses, MAX_HOL_BYPASS);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("blocked large winner starts immediately after drain");
        assert_eq!(large.lane, 1);
        assert_eq!(large.staging, 12 << 20);
        lanes.finish(&large, Ok(()));

        // 2. Partial drain where hold finishes while a 6 MiB bypass stays in flight:
        //    subsequent 6 MiB requests cannot keep staged >= 6 MiB forever.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 8 << 20);
        let hold = lanes.start().expect("8 MiB hold starts");
        push_read(&mut lanes, 1, 12 << 20);
        push_read(&mut lanes, 2, 6 << 20);
        push_read(&mut lanes, 2, 6 << 20);

        let mut in_flight = lanes.start().expect("first 6 MiB bypasses hold");
        assert_eq!(in_flight.lane, 2);
        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 6 << 20);

        let mut total_bypasses = 1usize;
        for _ in 0..MAX_HOL_BYPASS {
            push_read(&mut lanes, 2, 6 << 20);
            if let Some(next) = lanes.start() {
                assert_eq!(next.lane, 2);
                total_bypasses += 1;
                lanes.finish(&in_flight, Ok(()));
                in_flight = next;
            } else {
                assert!(lanes.starved);
                break;
            }
        }
        assert_eq!(total_bypasses, MAX_HOL_BYPASS);
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&in_flight, Ok(()));
        assert_eq!(lanes.staged, 0);
        let large = lanes
            .start()
            .expect("12 MiB winner starts once remaining bypass drains");
        assert_eq!(large.lane, 1);
        lanes.finish(&large, Ok(()));

        // 3. Oversized winner (> staging) still starts at staged == 0 even with small stream.
        let mut lanes = test_lanes(16 << 20);
        lanes.lanes.insert(1, Lane::new(1, 32));
        lanes.lanes.insert(2, Lane::new(0, 64));

        push_read(&mut lanes, 2, 10 << 20);
        let hold = lanes.start().expect("10 MiB hold starts");
        push_read(&mut lanes, 1, 20 << 20);
        for _ in 0..8 {
            push_read(&mut lanes, 2, 2 << 20);
        }

        for _ in 0..MAX_HOL_BYPASS {
            let job = lanes.start().expect("bypass within budget");
            assert_eq!(job.lane, 2);
            lanes.finish(&job, Ok(()));
            push_read(&mut lanes, 2, 2 << 20);
        }
        assert!(lanes.start().is_none());
        assert!(lanes.starved);

        lanes.finish(&hold, Ok(()));
        assert_eq!(lanes.staged, 0);
        let oversized = lanes
            .start()
            .expect("oversized request starts when staged == 0");
        assert_eq!(oversized.lane, 1);
        assert_eq!(lanes.staged, 20 << 20);
        lanes.finish(&oversized, Ok(()));

        let resumed = lanes
            .start()
            .expect("small stream resumes once oversized finishes");
        assert_eq!(resumed.lane, 2);
        lanes.finish(&resumed, Ok(()));
    }

    #[test]
    fn raw_zlib_storage_only_applies_to_zlib_only_and_inflates_identically() {
        assert!(!store::stores_raw_source(&test_req(64, 0)));
        assert!(store::stores_raw_source(&test_req(64, ZLIB)));
        assert!(!store::stores_raw_source(&test_req(64, BCPACK)));
        assert!(!store::stores_raw_source(&test_req(64, ZLIB | BCPACK)));

        const RAW_LEN: usize = 324;
        const ZLIB_BYTES: [u8; 41] = [
            120, 156, 203, 205, 76, 204, 205, 44, 203, 76, 78, 213, 173, 202, 201, 76,
            210, 45, 46, 201, 47, 74, 213, 77, 206, 72, 77, 206, 214, 205, 29, 149,
            42, 33, 74, 10, 0, 110, 166, 123, 49,
        ];
        let mut out_direct = vec![0u8; RAW_LEN];
        let mut out_cached = vec![0u8; RAW_LEN];
        let req = test_req(ZLIB_BYTES.len() as u32, ZLIB);
        assert_eq!(unpack(&req, 0, None, &ZLIB_BYTES, &mut out_direct), Ok(RAW_LEN));
        // Simulating stored raw compressed bytes inflated directly on hit path.
        assert_eq!(unpack(&req, 0, None, &ZLIB_BYTES.to_vec(), &mut out_cached), Ok(RAW_LEN));
        assert_eq!(out_direct, out_cached);
        assert_eq!(out_direct, b"miamivice-zlib-store-check-".repeat(12));
    }

    #[test]
    fn ssd_reads_take_handles_of_their_own_and_hdd_reads_keep_one() {
        let path = std::env::temp_dir().join(format!("mivc-dstorage-readers-{}", std::process::id()));
        let bytes: Vec<u8> = (0..64u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let make = |rotational: bool| File {
            file: std::fs::File::open(&path).unwrap(),
            rotational,
            audio: false,
            cutscene: false,
            overlapped: None,
            host_path: String::new(),
            id: None,
            trace_path_id: 0,
            file_len: bytes.len() as u64,
            readers: Readers::default(),
            seq_cache: Mutex::new(SeqCache::default()),
        };
        let ssd = make(false);
        let (a, b) = (ssd.reader().unwrap(), ssd.reader().unwrap());
        assert_ne!(a.as_raw_handle(), b.as_raw_handle());
        assert_ne!(a.as_raw_handle(), ssd.file.as_raw_handle());
        ssd.give_back(a);
        ssd.give_back(b);
        let mut out = [0u8; 16];
        read_raw_range(&ssd, 40, &mut out, false).unwrap();
        assert_eq!(out[..], bytes[40..56]);
        assert_eq!(ssd.readers.pool.lock().unwrap().len(), 2, "the handle is kept for the next read");
        let mut past = [0u8; 32];
        assert_eq!(read_raw_range(&ssd, 40, &mut past, false), Err(END_OF_FILE));
        let hdd = make(true);
        assert!(hdd.reader().is_none());
        read_raw_range(&hdd, 8, &mut out, false).unwrap();
        assert_eq!(out[..], bytes[8..24]);
        drop((ssd, hdd));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ncq_normal_reads_leave_slots_for_audio_and_urgent() {
        assert!(ncq_may_issue(NCQ_NORMAL, 13, 16, false));
        assert!(!ncq_may_issue(NCQ_NORMAL, 14, 16, false));
        assert!(ncq_may_issue(NCQ_URGENT, 14, 16, false));
        assert!(ncq_may_issue(NCQ_AUDIO, 15, 16, false));
        assert!(!ncq_may_issue(NCQ_AUDIO, 16, 16, false));
        // A small queue keeps every slot for every read.
        assert!(ncq_may_issue(NCQ_NORMAL, 3, 4, false));
    }

    #[test]
    fn ncq_backlog_pops_urgent_jobs_first_and_orders_offsets_ascending() {
        let reply = || Arc::new((Mutex::new(None), Condvar::new()));
        let mut backlog = vec![
            NcqJob { file_handle: 1, offset: 500, len: 16, tier: NCQ_NORMAL, buf: Vec::new(), reply: reply() },
            NcqJob { file_handle: 2, offset: 200, len: 16, tier: NCQ_URGENT, buf: Vec::new(), reply: reply() },
            NcqJob { file_handle: 1, offset: 100, len: 16, tier: NCQ_NORMAL, buf: Vec::new(), reply: reply() },
            NcqJob { file_handle: 1, offset: 900, len: 16, tier: NCQ_URGENT, buf: Vec::new(), reply: reply() },
            NcqJob { file_handle: 1, offset: 300, len: 16, tier: NCQ_URGENT, buf: Vec::new(), reply: reply() },
            // The audio archive with the highest handle: sorted by handle
            // alone it would go last.
            NcqJob { file_handle: 9, offset: 700, len: 16, tier: NCQ_AUDIO, buf: Vec::new(), reply: reply() },
        ];
        sort_ncq_backlog(&mut backlog);
        let mut popped = Vec::new();
        while let Some(job) = backlog.pop() {
            popped.push((job.tier, job.file_handle, job.offset));
        }
        assert_eq!(
            popped,
            [
                (NCQ_AUDIO, 9, 700),
                (NCQ_URGENT, 1, 300),
                (NCQ_URGENT, 1, 900),
                (NCQ_URGENT, 2, 200),
                (NCQ_NORMAL, 1, 100),
                (NCQ_NORMAL, 1, 500),
            ]
        );
    }

    fn mip_handle_with_buffer(len: u64) -> (u64, *mut u8) {
        let handle = mivc_gpu::mips::hand_out(&mivc_gpu::mips::Range {
            kind: mivc_gpu::mips::Kind::Whole,
            texinfo: 0x1000,
            class: 0,
            desc: [0; 14],
            first: 0,
            size: len,
            cpu_read: true,
            shifted: false,
            content: None,
        });
        let ptr = mivc_gpu::mips::read_into(handle, 0, len);
        mivc_gpu::mips::issued(handle);
        assert!(mivc_gpu::mips::reads_pending(handle));
        assert!(matches!(
            mivc_gpu::mips::destination(ptr as usize, len as usize),
            Destination::Buffer(_)
        ));
        (handle, ptr)
    }

    #[test]
    fn close_lane_releases_unsubmitted_mip_destinations() {
        let q = queue_for_test();
        let (handle, ptr) = mip_handle_with_buffer(64);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        close(q);

        assert!(
            !mivc_gpu::mips::reads_pending(handle),
            "closing a queue with an unsubmitted mip read must land it failed"
        );
        assert!(
            matches!(mivc_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed after unsubmitted read is dropped"
        );
        mivc_gpu::mips::release(handle);
        release(q);
    }

    #[test]
    fn close_lane_releases_submitted_unstarted_mip_destinations() {
        let q = queue_for_test();
        let (handle, ptr) = mip_handle_with_buffer(64);
        let scheduler = scheduler().unwrap();

        let source_size = {
            let mut lanes = scheduler.lock();
            lanes.staged += 1;
            u32::try_from(lanes.staging.max(1)).unwrap_or(u32::MAX)
        };

        let req = Request {
            options: 0,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);
        {
            let mut lanes = scheduler.lock();
            // SAFETY: test holds `q` until `release(q)`.
            let q_id = unsafe { (*q).state.id };
            lanes.submit(q_id);
            assert_eq!(lanes.lanes[&q_id].reads.len(), 1);
        }

        close(q);
        {
            let mut lanes = scheduler.lock();
            lanes.staged -= 1;
            scheduler.work.notify_all();
        }

        assert!(
            !mivc_gpu::mips::reads_pending(handle),
            "closing a queue with a submitted unstarted mip read must land it failed"
        );
        assert!(
            matches!(mivc_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed after queued read is dropped"
        );
        mivc_gpu::mips::release(handle);
        release(q);
    }

    #[test]
    fn enqueue_on_closed_queue_releases_mip_destination() {
        let q = queue_for_test();
        close(q);

        let (handle, ptr) = mip_handle_with_buffer(64);
        let req = Request {
            options: MEMORY_SOURCE,
            destination: ptr.cast(),
            _page_offset: 0,
            destination_size: 64,
            source: std::ptr::null(),
            offset: 0,
            source_size: 64,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        };
        enqueue_request(q, &req);

        assert!(
            !mivc_gpu::mips::reads_pending(handle),
            "enqueueing onto an already-closed queue must land the mip destination failed"
        );
        assert!(
            matches!(mivc_gpu::mips::destination(ptr as usize, 64), Destination::Title),
            "transient mip buffer must be removed when enqueue drops a read on a closed queue"
        );
        mivc_gpu::mips::release(handle);
        release(q);
    }
}

#[cfg(test)]
mod hdd_cutscene_tests {
    use super::*;

    fn dummy_req(offset: u64, size: u32) -> Request {
        Request {
            options: 0,
            destination: std::ptr::null_mut(),
            _page_offset: 0,
            destination_size: size,
            source: std::ptr::null(),
            offset,
            source_size: size,
            intermediate_size: 0,
            tag: 0,
            name: std::ptr::null(),
        }
    }

    #[test]
    fn hdd_priority_tiers_prevent_mip_inversion_and_favor_audio_and_cutscenes() {
        let audio = hdd_tier_for(true, false, 0, true);
        let cutscene = hdd_tier_for(false, true, 0, false);
        let high = hdd_tier_for(false, false, 2, false);
        let normal = hdd_tier_for(false, false, 1, false);
        let mip = hdd_tier_for(false, false, 1, true);
        let bg = hdd_tier_for(false, false, 0, false);

        assert!(audio > cutscene);
        assert_eq!(cutscene, high);
        assert!(cutscene > normal);
        assert!(normal > mip);
        assert!(mip > bg);

        assert_eq!(ncq_tier_for_hdd(true, HddTier::Audio), NCQ_AUDIO);
        assert_eq!(ncq_tier_for_hdd(false, HddTier::Cutscene), NCQ_URGENT);
        assert_eq!(ncq_tier_for_hdd(false, HddTier::Mip), NCQ_NORMAL);
        assert_eq!(ncq_tier_for_hdd(false, HddTier::Normal), NCQ_NORMAL);

        let mut mip_lane = Lane::new(0, 8);
        mip_lane.reads.push_back(QueuedRead {
            seq: 1,
            request: dummy_req(0, 64),
            queued: Stamp::now(),
            into: Some(Destination::Title),
            merged: None,
            rotational: true,
            audio: false,
            tier: HddTier::Mip,
        });
        assert!(!lane_has_urgent_hdd_read(&mip_lane));

        let mut cutscene_lane = Lane::new(0, 8);
        cutscene_lane.reads.push_back(QueuedRead {
            seq: 2,
            request: dummy_req(0, 64),
            queued: Stamp::now(),
            into: Some(Destination::Title),
            merged: None,
            rotational: true,
            audio: false,
            tier: HddTier::Cutscene,
        });
        assert!(lane_has_urgent_hdd_read(&cutscene_lane));

        let mut lanes = HashMap::new();
        lanes.insert(1, mip_lane);
        lanes.insert(2, cutscene_lane);
        let clock = [0u64; PRIORITY_CLASSES];
        let mut streak = 0;
        assert_eq!(pick_lane_id_with_limits(&lanes, &clock, &mut streak, 1, 1), Some(2));
        assert_eq!(rot_normal_worker_limit(4, true), 1);
        assert_eq!(rot_normal_worker_limit(2, true), usize::MAX);
    }

    #[test]
    fn cutscene_window_and_permits_throttle_world_reads_without_touching_ssd() {
        assert!(!timed_window_open(0, 0, 10, CUTSCENE_QUIET_MS));
        assert!(timed_window_open(1, 0, 10, CUTSCENE_QUIET_MS));
        // Ended at 1000 ms (`last_end = 1001`): open until 1000 + CUTSCENE_QUIET_MS.
        assert!(timed_window_open(0, 1001, 1000 + CUTSCENE_QUIET_MS - 1, CUTSCENE_QUIET_MS));
        assert!(!timed_window_open(0, 1001, 1000 + CUTSCENE_QUIET_MS, CUTSCENE_QUIET_MS));

        assert_eq!(permit_limit_for(4, HddTier::Audio, true, true), 5);
        assert_eq!(permit_limit_for(4, HddTier::Cutscene, false, true), 4);
        assert_eq!(permit_limit_for(4, HddTier::Cutscene, true, true), OTHER_READS_DURING_AUDIO);
        assert_eq!(permit_limit_for(4, HddTier::Mip, false, true), OTHER_READS_DURING_AUDIO);
        assert_eq!(permit_limit_for(4, HddTier::Background, false, true), OTHER_READS_DURING_AUDIO);

        assert!(ncq_may_issue_for(NCQ_NORMAL, 0, 6, false, true));
        assert!(!ncq_may_issue_for(NCQ_NORMAL, 1, 6, false, true));
        assert!(ncq_may_issue_for(NCQ_URGENT, 5, 6, false, true));
        assert!(ncq_may_issue_for(NCQ_AUDIO, 5, 6, true, true));

        // SSD files never acquire rotational permits.
        assert!(HddIoPermit::acquire_for_tier(false, HddTier::Background).is_none());
    }

    #[test]
    fn seq_read_ahead_serves_sequential_reads_and_clamps_eof_on_hdd() {
        let dir = std::env::temp_dir().join(format!("mivc-dstorage-seq-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("cutscene.bik");
        let payload: Vec<u8> = (0..4096usize).map(|i| (i * 17 + 3) as u8).collect();
        std::fs::write(&path, &payload).unwrap();

        let make_file = |rotational: bool, cutscene: bool| File {
            file: std::fs::File::open(&path).unwrap(),
            rotational,
            audio: false,
            cutscene,
            overlapped: None,
            host_path: String::new(),
            id: None,
            trace_path_id: 0,
            file_len: payload.len() as u64,
            readers: Readers::default(),
            seq_cache: Mutex::new(SeqCache::default()),
        };

        let hdd = make_file(true, true);
        let mut buf = [0u8; 512];
        read_with_seq_ahead(&hdd, 1024, &mut buf, HddTier::Cutscene).unwrap();
        assert_eq!(&buf[..], &payload[1024..1536]);
        {
            let cache = hdd.seq_cache.lock().unwrap();
            let win = cache.active.as_ref().expect("cutscene populates seq window immediately");
            assert_eq!(win.offset, 1024);
            assert_eq!(win.span, payload.len() - 1024);
        }

        // Next sequential reads hit the window and never overshoot EOF.
        read_with_seq_ahead(&hdd, 1536, &mut buf, HddTier::Cutscene).unwrap();
        assert_eq!(&buf[..], &payload[1536..2048]);
        let mut tail = [0u8; 768];
        read_with_seq_ahead(&hdd, 3328, &mut tail, HddTier::Cutscene).unwrap();
        assert_eq!(&tail[..], &payload[3328..4096]);

        // Backward seek outside the active window invalidates it cleanly and returns exact data.
        read_with_seq_ahead(&hdd, 128, &mut buf, HddTier::Cutscene).unwrap();
        assert_eq!(&buf[..], &payload[128..640]);
        assert!(hdd.seq_cache.lock().unwrap().active.is_none());

        // SSD files bypass sequential read-ahead allocation entirely.
        let ssd = make_file(false, true);
        read_with_seq_ahead(&ssd, 0, &mut buf, HddTier::Cutscene).unwrap();
        assert_eq!(&buf[..], &payload[0..512]);
        assert!(ssd.seq_cache.lock().unwrap().active.is_none());

        drop((hdd, ssd));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn merged_read_reading_phase_skips_idle_workers_and_bounds_spans() {
        let shared = Arc::new(MergedRead {
            source: 0x1234,
            offset: 0,
            length: 4096,
            phase: AtomicU8::new(MERGED_PENDING),
            state: Mutex::new(MergedState::Pending),
            ready: Condvar::new(),
        });
        let mut lane = Lane::new(0, 8);
        lane.reads.push_back(QueuedRead {
            seq: 1,
            request: dummy_req(64, 512),
            queued: Stamp::now(),
            into: Some(Destination::Title),
            merged: Some(Arc::clone(&shared)),
            rotational: true,
            audio: false,
            tier: HddTier::Normal,
        });
        assert!(read_is_ready(&lane, 0, usize::MAX));
        shared.phase.store(MERGED_READING, Ordering::Release);
        assert!(!read_is_ready(&lane, 0, usize::MAX));
        shared.phase.store(MERGED_READY, Ordering::Release);
        assert!(read_is_ready(&lane, 0, usize::MAX));

        assert_eq!(hdd_merge_span_for(HddTier::Audio), 0);
        assert!(hdd_merge_span_for(HddTier::Cutscene) >= hdd_merge_span_for(HddTier::Normal));
    }
}

#[cfg(test)]
mod ncq_sweep_tests {
    use super::*;

    fn job(file_handle: usize, offset: u64, tier: u8) -> NcqJob {
        NcqJob { file_handle, offset, len: 16, tier, buf: Vec::new(), reply: Arc::new((Mutex::new(None), Condvar::new())) }
    }

    #[test]
    fn the_backlog_sweeps_on_from_the_head_then_wraps_to_the_lowest() {
        let mut backlog = vec![
            job(1, 100, NCQ_NORMAL),
            job(1, 900, NCQ_NORMAL),
            job(1, 500, NCQ_NORMAL),
            job(2, 0, NCQ_NORMAL),
            job(1, 300, NCQ_URGENT),
        ];
        sort_ncq_backlog_from(&mut backlog, Some((1, 400)));
        let popped: Vec<_> = std::iter::from_fn(|| backlog.pop()).map(|j| (j.tier, j.file_handle, j.offset)).collect();
        assert_eq!(
            popped,
            [(NCQ_URGENT, 1, 300), (NCQ_NORMAL, 1, 500), (NCQ_NORMAL, 1, 900), (NCQ_NORMAL, 2, 0), (NCQ_NORMAL, 1, 100)]
        );
    }

    #[test]
    fn a_read_exactly_at_the_head_goes_next() {
        let mut backlog = vec![job(1, 0, NCQ_NORMAL), job(1, 4096, NCQ_NORMAL), job(1, 8192, NCQ_NORMAL)];
        sort_ncq_backlog_from(&mut backlog, Some((1, 4096)));
        assert_eq!(backlog.pop().map(|j| j.offset), Some(4096));
    }
}
