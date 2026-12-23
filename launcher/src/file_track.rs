// --- Real-Time PE Version, Cached Hashing & Win32 Directory Watcher ---
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering as AtomOrd};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use windows::Win32::Foundation::{CloseHandle, ERROR_IO_PENDING, ERROR_NOTIFY_ENUM_DIR, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
    FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
    FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows::core::PCWSTR;

#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(lptstr_filename: *const u16, lpdw_handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(lptstr_filename: *const u16, dw_handle: u32, dw_len: u32, lp_data: *mut core::ffi::c_void) -> i32;
    fn VerQueryValueW(
        p_block: *const core::ffi::c_void,
        lp_sub_block: *const u16,
        lplp_buffer: *mut *mut core::ffi::c_void,
        pu_len: *mut u32,
    ) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VsFixedFileInfo {
    dw_signature: u32,
    dw_struc_version: u32,
    dw_file_version_ms: u32,
    dw_file_version_ls: u32,
    dw_product_version_ms: u32,
    dw_product_version_ls: u32,
    dw_file_flags_mask: u32,
    dw_file_flags: u32,
    dw_file_os: u32,
    dw_file_type: u32,
    dw_file_subtype: u32,
    dw_file_date_ms: u32,
    dw_file_date_ls: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeVersionInfo {
    pub file_version: String,
    pub product_version: String,
}

impl PeVersionInfo {
    /// Returns product version when present, otherwise file version.
    pub fn preferred(&self) -> &str {
        if !self.product_version.is_empty() {
            &self.product_version
        } else {
            &self.file_version
        }
    }
}

struct CachedMeta<T> {
    len: u64,
    modified: Option<SystemTime>,
    value: T,
}

static PE_CACHE: Mutex<BTreeMap<PathBuf, CachedMeta<Option<PeVersionInfo>>>> = Mutex::new(BTreeMap::new());
static SHA_CACHE: Mutex<BTreeMap<PathBuf, CachedMeta<String>>> = Mutex::new(BTreeMap::new());

/// Formats a Win32 version quad, dropping trailing zeros down to at least 2 parts.
pub fn format_quad(ms: u32, ls: u32) -> Option<String> {
    let mut parts = [ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF];
    if parts.iter().all(|&p| p == 0) {
        return None;
    }
    let mut len = 4usize;
    while len > 2 && parts[len - 1] == 0 {
        len -= 1;
    }
    let _ = &mut parts;
    Some(parts[..len].iter().map(u32::to_string).collect::<Vec<_>>().join("."))
}

/// Reads fixed PE file/product version info directly via Win32 `version.dll`.
pub fn read_pe_version(path: &Path) -> Option<PeVersionInfo> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok = unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) };
    if ok == 0 {
        return None;
    }
    let root: [u16; 2] = [b'\\' as u16, 0];
    let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let q_ok = unsafe { VerQueryValueW(buf.as_ptr().cast(), root.as_ptr(), &mut ptr, &mut len) };
    if q_ok == 0 || ptr.is_null() || (len as usize) < std::mem::size_of::<VsFixedFileInfo>() {
        return None;
    }
    let info = unsafe { std::ptr::read_unaligned(ptr.cast::<VsFixedFileInfo>()) };
    if info.dw_signature != 0xFEEF_04BD {
        return None;
    }
    let file_version = format_quad(info.dw_file_version_ms, info.dw_file_version_ls).unwrap_or_default();
    let product_version = format_quad(info.dw_product_version_ms, info.dw_product_version_ls).unwrap_or_default();
    if file_version.is_empty() && product_version.is_empty() {
        return None;
    }
    Some(PeVersionInfo { file_version, product_version })
}

/// Returns cached PE version info invalidated automatically when file size or mtime changes.
pub fn cached_pe_version(path: &Path) -> Option<PeVersionInfo> {
    let meta = std::fs::metadata(path).ok()?;
    let len = meta.len();
    let modified = meta.modified().ok();
    if let Some(hit) = PE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        && hit.len == len
        && hit.modified == modified
    {
        return hit.value.clone();
    }
    let value = read_pe_version(path);
    PE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(
        path.to_path_buf(),
        CachedMeta { len, modified, value: value.clone() },
    );
    value
}

/// Returns cached SHA-256 invalidated automatically when file size or mtime changes.
pub fn cached_sha256(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let len = meta.len();
    let modified = meta.modified().ok();
    if let Some(hit) = SHA_CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(path)
        && hit.len == len
        && hit.modified == modified
    {
        return Ok(hit.value.clone());
    }
    let value = crate::modmanifest::sha256_file(path).map_err(|e| e.to_string())?;
    SHA_CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(
        path.to_path_buf(),
        CachedMeta { len, modified, value: value.clone() },
    );
    Ok(value)
}

/// Clears cached PE version and SHA-256 metadata.
pub fn clear_caches() {
    PE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
    SHA_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

// --- Version-Aware Tag Comparator & Age Formatting ---
fn extract_digits(s: &str) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur: Option<u64> = None;
    for b in s.bytes() {
        if b.is_ascii_digit() {
            let d = (b - b'0') as u64;
            cur = Some(cur.unwrap_or(0).saturating_mul(10).saturating_add(d));
        } else if let Some(n) = cur.take() {
            out.push(n);
        }
    }
    if let Some(n) = cur {
        out.push(n);
    }
    out
}

fn parse_version_key(raw: &str) -> (Vec<u64>, bool, bool, Vec<u64>, String) {
    let trimmed = raw.trim();
    let start = trimmed.find(|c: char| c.is_ascii_digit()).unwrap_or(trimmed.len());
    let rest = &trimmed[start..];
    let (core, suffix) = match rest.find(['-', '+']) {
        Some(idx) => (&rest[..idx], rest[idx + 1..].trim().to_ascii_lowercase()),
        None => (rest, String::new()),
    };
    let mut nums = Vec::new();
    for seg in core.split('.') {
        if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = seg.parse::<u64>() {
                nums.push(n);
            }
        } else {
            break;
        }
    }
    while nums.len() > 1 && nums.last() == Some(&0) {
        nums.pop();
    }
    let is_pre = suffix.starts_with("alpha")
        || suffix.starts_with("beta")
        || suffix.starts_with("rc")
        || suffix.starts_with("pre");
    let is_post = !suffix.is_empty()
        && !is_pre
        && (suffix.starts_with("bugfix") || suffix.starts_with("hotfix") || suffix.starts_with("patch"));
    let suf_nums = if suffix.is_empty() { Vec::new() } else { extract_digits(&suffix) };
    (nums, is_pre, is_post, suf_nums, suffix)
}

fn cmp_num_slices(a: &[u64], b: &[u64]) -> Ordering {
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let av = a.get(i).copied().unwrap_or(0);
        let bv = b.get(i).copied().unwrap_or(0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    Ordering::Equal
}

/// Compares release tags numerically, handling prefixes, prereleases, and bugfix suffixes.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (na, pre_a, post_a, sfa, sa) = parse_version_key(a);
    let (nb, pre_b, post_b, sfb, sb) = parse_version_key(b);
    if na.is_empty() || nb.is_empty() {
        return a.trim().to_ascii_lowercase().cmp(&b.trim().to_ascii_lowercase());
    }
    match cmp_num_slices(&na, &nb) {
        Ordering::Equal => {}
        ord => return ord,
    }
    let rank = |is_pre: bool, is_post: bool| -> u8 {
        if is_pre { 0 } else if is_post { 2 } else { 1 }
    };
    match rank(pre_a, post_a).cmp(&rank(pre_b, post_b)) {
        Ordering::Equal => {}
        ord => return ord,
    }
    if sa == sb {
        return Ordering::Equal;
    }
    match cmp_num_slices(&sfa, &sfb) {
        Ordering::Equal => sa.cmp(&sb),
        ord => ord,
    }
}

/// Returns true when `remote` is strictly newer than `current`.
pub fn is_newer_tag(remote: &str, current: &str) -> bool {
    compare_versions(remote, current) == Ordering::Greater
}

/// Formats elapsed time since `since` for compact live-status labels.
pub fn human_age(since: Instant) -> String {
    let secs = since.elapsed().as_secs();
    if secs < 15 {
        "just now".to_owned()
    } else if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else {
        format!("{}h ago", secs / 3600)
    }
}

// --- Live Runtime Binary Tracker ---
#[derive(Clone, Debug, Default)]
pub struct RuntimeBinaryInfo {
    pub path: PathBuf,
    pub exists: bool,
    pub size_bytes: u64,
    pub modified_secs: u64,
    pub sha256_short: String,
    pub pe_version: Option<String>,
}

/// Inspects the runtime executable for live size, mtime, short SHA-256, and PE version.
pub fn inspect_runtime_binary(path: &Path) -> RuntimeBinaryInfo {
    let Ok(meta) = std::fs::metadata(path) else {
        return RuntimeBinaryInfo { path: path.to_path_buf(), ..Default::default() };
    };
    if !meta.is_file() {
        return RuntimeBinaryInfo { path: path.to_path_buf(), ..Default::default() };
    }
    let modified_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let sha256_short = cached_sha256(path)
        .map(|h| h.chars().take(8).collect())
        .unwrap_or_default();
    let pe_version = cached_pe_version(path).map(|v| v.preferred().to_owned());
    RuntimeBinaryInfo {
        path: path.to_path_buf(),
        exists: true,
        size_bytes: meta.len(),
        modified_secs,
        sha256_short,
        pe_version,
    }
}

// --- Win32 Overlapped Directory Watcher ---
pub const BIT_SDKS: u32 = 1 << 0;
pub const BIT_MODS: u32 = 1 << 1;
pub const BIT_SAVES: u32 = 1 << 2;
pub const BIT_CACHES: u32 = 1 << 3;
pub const BIT_GAME: u32 = 1 << 4;
pub const BIT_RUNTIME: u32 = 1 << 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FsDirtyFlags {
    pub sdks: bool,
    pub mods: bool,
    pub saves: bool,
    pub caches: bool,
    pub game: bool,
    pub runtime: bool,
}

impl FsDirtyFlags {
    pub fn any(self) -> bool {
        self.sdks || self.mods || self.saves || self.caches || self.game || self.runtime
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WatchDomain {
    Runtime,
    Saves,
    Caches,
    Game,
}

/// Maps a path relative to the runtime folder to dirty bits, ignoring noisy logs and stamps.
pub fn classify_runtime_path(rel: &str) -> u32 {
    let norm = rel.replace('\\', "/").trim_start_matches('/').to_ascii_lowercase();
    if norm.is_empty() {
        return 0;
    }
    if matches!(
        norm.as_str(),
        "miamivice_launcher.json" | "miamivice_sdk_check.stamp" | "miamivice_mod_check.stamp"
    ) {
        return 0;
    }
    if norm.ends_with(".log")
        || norm.ends_with(".tmp")
        || norm.ends_with(".mivc-new")
        || norm.ends_with(".part")
    {
        return 0;
    }
    const SDK_PREFIXES: &[&str] = &[
        "dlss/",
        "streamline/",
        "mfg/",
        "fsr/",
        "xess/",
        "dlss-nr/",
        "dlss-nr-compat/",
        "nvidia-sdk/",
        "amd-sdk/",
    ];
    if SDK_PREFIXES.iter().any(|p| norm.starts_with(p))
        || matches!(norm.as_str(), "sdl3.dll" | "sdl3-license.txt" | "miamivice_sdk_versions.json")
    {
        return BIT_SDKS;
    }
    const MOD_PREFIXES: &[&str] = &["mods/", "plugins/", "scripts/", "scripthook/", "vi_emotes/"];
    if MOD_PREFIXES.iter().any(|p| norm.starts_with(p))
        || matches!(
            norm.as_str(),
            "xinput1_4.dll"
                | "xinput1_4.dll.disabled"
                | "vise_core.dll"
                | "vise-bundle.json"
                | "vise.ini"
                | "miamivice_mod_versions.json"
        )
    {
        return BIT_MODS;
    }
    if matches!(
        norm.as_str(),
        "miamiviceruntime.exe" | "miamiviceruntime-diag.exe" | "victory.exe" | "miamivice.exe"
    ) {
        return BIT_RUNTIME;
    }
    0
}

fn classify_domain_path(domain: WatchDomain, rel: &str) -> u32 {
    match domain {
        WatchDomain::Runtime => classify_runtime_path(rel),
        WatchDomain::Saves => BIT_SAVES,
        WatchDomain::Caches => BIT_CACHES,
        WatchDomain::Game => BIT_GAME,
    }
}

fn fallback_bits(domain: WatchDomain) -> u32 {
    match domain {
        WatchDomain::Runtime => BIT_SDKS | BIT_MODS | BIT_RUNTIME,
        WatchDomain::Saves => BIT_SAVES,
        WatchDomain::Caches => BIT_CACHES,
        WatchDomain::Game => BIT_GAME,
    }
}

struct SendHandle(HANDLE);
unsafe impl Send for SendHandle {}

struct WatchSlot {
    path: Option<PathBuf>,
    stop_event: Option<HANDLE>,
    thread: Option<JoinHandle<()>>,
}

impl WatchSlot {
    fn empty() -> Self {
        Self { path: None, stop_event: None, thread: None }
    }

    fn stop(&mut self) {
        if let Some(ev) = self.stop_event {
            unsafe {
                let _ = SetEvent(ev);
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        if let Some(ev) = self.stop_event.take() {
            unsafe {
                let _ = CloseHandle(ev);
            }
        }
        self.path = None;
    }
}

pub struct FsWatcher {
    dirty: Arc<AtomicU32>,
    generation: Arc<AtomicU64>,
    active_watches: Arc<AtomicUsize>,
    slots: [WatchSlot; 4],
    preview_mode: bool,
}

impl FsWatcher {
    pub fn new() -> Self {
        Self {
            dirty: Arc::new(AtomicU32::new(0)),
            generation: Arc::new(AtomicU64::new(0)),
            active_watches: Arc::new(AtomicUsize::new(0)),
            slots: [WatchSlot::empty(), WatchSlot::empty(), WatchSlot::empty(), WatchSlot::empty()],
            preview_mode: std::env::var_os("MIVC_PREVIEW_STATE").is_some(),
        }
    }

    /// Synchronizes watched directory roots, restarting only slots whose path changed.
    pub fn sync_paths(&mut self, runtime_dir: &str, cache_root: &str, data_root: &str, game_exe: &str) {
        if self.preview_mode {
            return;
        }
        let non_empty_dir = |raw: &str| {
            let t = raw.trim();
            (!t.is_empty()).then(|| PathBuf::from(t))
        };
        let game_dir = {
            let t = game_exe.trim();
            if t.is_empty() {
                None
            } else {
                let p = Path::new(t);
                if p.is_dir() {
                    Some(p.to_path_buf())
                } else {
                    p.parent().filter(|d| !d.as_os_str().is_empty()).map(Path::to_path_buf)
                }
            }
        };
        let targets = [
            (non_empty_dir(runtime_dir), WatchDomain::Runtime, true),
            (non_empty_dir(data_root), WatchDomain::Saves, true),
            (non_empty_dir(cache_root), WatchDomain::Caches, true),
            (game_dir, WatchDomain::Game, false),
        ];
        for (slot, (target, domain, recursive)) in self.slots.iter_mut().zip(targets) {
            if slot.path == target {
                continue;
            }
            slot.stop();
            let Some(dir) = target else {
                continue;
            };
            let Ok(stop_ev) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
                continue;
            };
            let dirty = Arc::clone(&self.dirty);
            let generation = Arc::clone(&self.generation);
            let active = Arc::clone(&self.active_watches);
            let stop_send = SendHandle(stop_ev);
            let dir_c = dir.clone();
            let thread = std::thread::Builder::new()
                .name(format!("mv-watch-{domain:?}"))
                .spawn(move || {
                    watch_loop(dir_c, domain, recursive, stop_send, dirty, generation, active);
                })
                .ok();
            if thread.is_some() {
                slot.stop_event = Some(stop_ev);
                slot.thread = thread;
                slot.path = Some(dir);
            } else {
                unsafe {
                    let _ = CloseHandle(stop_ev);
                }
            }
        }
    }

    /// Consumes and clears accumulated dirty flags from all watched directories.
    pub fn take_dirty(&self) -> FsDirtyFlags {
        let bits = self.dirty.swap(0, AtomOrd::AcqRel);
        FsDirtyFlags {
            sdks: (bits & BIT_SDKS) != 0,
            mods: (bits & BIT_MODS) != 0,
            saves: (bits & BIT_SAVES) != 0,
            caches: (bits & BIT_CACHES) != 0,
            game: (bits & BIT_GAME) != 0,
            runtime: (bits & BIT_RUNTIME) != 0,
        }
    }

    /// True when at least one directory watcher handle is actively listening.
    pub fn is_active(&self) -> bool {
        self.active_watches.load(AtomOrd::Relaxed) > 0
    }

    #[allow(dead_code)]
    pub fn generation(&self) -> u64 {
        self.generation.load(AtomOrd::Acquire)
    }
}

impl Default for FsWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for FsWatcher {
    fn drop(&mut self) {
        for slot in &mut self.slots {
            slot.stop();
        }
    }
}

fn watch_loop(
    dir: PathBuf,
    domain: WatchDomain,
    recursive: bool,
    stop_send: SendHandle,
    dirty: Arc<AtomicU32>,
    generation: Arc<AtomicU64>,
    active: Arc<AtomicUsize>,
) {
    let stop_event = stop_send.0;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let mut buf = vec![0u32; 4096];

    loop {
        let dir_handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        let Ok(hdir) = dir_handle else {
            let wait = unsafe { WaitForMultipleObjects(&[stop_event], false, 2000) };
            if wait == WAIT_OBJECT_0 {
                return;
            }
            continue;
        };
        let Ok(io_event) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
            unsafe {
                let _ = CloseHandle(hdir);
            }
            return;
        };

        active.fetch_add(1, AtomOrd::Relaxed);
        let mut pending_mask = 0u32;
        let mut first_event: Option<Instant> = None;
        let mut last_event: Option<Instant> = None;
        let mut stop_now = false;

        'inner: loop {
            let mut ov = OVERLAPPED::default();
            ov.hEvent = io_event;
            let mut bytes_returned = 0u32;
            let issued = unsafe {
                ReadDirectoryChangesW(
                    hdir,
                    buf.as_mut_ptr().cast(),
                    (buf.len() * std::mem::size_of::<u32>()) as u32,
                    recursive,
                    filter,
                    Some(&mut bytes_returned),
                    Some(&mut ov),
                    None,
                )
            };
            if let Err(err) = issued {
                let code = err.code().0 as u32;
                if code != ERROR_IO_PENDING.0 {
                    if code == ERROR_NOTIFY_ENUM_DIR.0 {
                        pending_mask |= fallback_bits(domain);
                        flush_pending(&mut pending_mask, &mut first_event, &mut last_event, &dirty, &generation);
                    }
                    break 'inner;
                }
            }

            loop {
                let timeout = if pending_mask == 0 { INFINITE } else { 50 };
                let wait = unsafe { WaitForMultipleObjects(&[stop_event, io_event], false, timeout) };
                if wait == WAIT_OBJECT_0 {
                    unsafe {
                        let _ = CancelIoEx(hdir, Some(&ov));
                        let mut ignored = 0u32;
                        let _ = GetOverlappedResult(hdir, &ov, &mut ignored, true);
                    }
                    stop_now = true;
                    break 'inner;
                }
                if wait.0 == WAIT_OBJECT_0.0 + 1 {
                    let mut n = 0u32;
                    let ok = unsafe { GetOverlappedResult(hdir, &ov, &mut n, false) };
                    if ok.is_err() {
                        break 'inner;
                    }
                    let mask = parse_notify_buffer(&buf, n as usize, domain);
                    if mask != 0 {
                        let now = Instant::now();
                        if first_event.is_none() {
                            first_event = Some(now);
                        }
                        last_event = Some(now);
                        pending_mask |= mask;
                    }
                    if should_flush(first_event, last_event) {
                        flush_pending(&mut pending_mask, &mut first_event, &mut last_event, &dirty, &generation);
                    }
                    break;
                }
                if pending_mask != 0 && should_flush(first_event, last_event) {
                    flush_pending(&mut pending_mask, &mut first_event, &mut last_event, &dirty, &generation);
                }
            }
        }

        if pending_mask != 0 {
            flush_pending(&mut pending_mask, &mut first_event, &mut last_event, &dirty, &generation);
        }
        active.fetch_sub(1, AtomOrd::Relaxed);
        unsafe {
            let _ = CloseHandle(io_event);
            let _ = CloseHandle(hdir);
        }
        if stop_now {
            return;
        }
        let wait = unsafe { WaitForMultipleObjects(&[stop_event], false, 2000) };
        if wait == WAIT_OBJECT_0 {
            return;
        }
    }
}

fn should_flush(first: Option<Instant>, last: Option<Instant>) -> bool {
    let (Some(f), Some(l)) = (first, last) else {
        return false;
    };
    l.elapsed() >= Duration::from_millis(150) || f.elapsed() >= Duration::from_millis(350)
}

fn flush_pending(
    pending_mask: &mut u32,
    first_event: &mut Option<Instant>,
    last_event: &mut Option<Instant>,
    dirty: &Arc<AtomicU32>,
    generation: &Arc<AtomicU64>,
) {
    let mask = *pending_mask;
    *pending_mask = 0;
    *first_event = None;
    *last_event = None;
    if mask != 0 {
        dirty.fetch_or(mask, AtomOrd::Release);
        generation.fetch_add(1, AtomOrd::Release);
        crate::download::request_repaint();
    }
}

fn parse_notify_buffer(buf: &[u32], bytes: usize, domain: WatchDomain) -> u32 {
    if bytes == 0 {
        return fallback_bits(domain);
    }
    let raw = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), bytes.min(buf.len() * 4)) };
    let hdr_size = std::mem::size_of::<FILE_NOTIFY_INFORMATION>();
    let mut offset = 0usize;
    let mut mask = 0u32;
    while offset + hdr_size <= raw.len() {
        let entry_ptr = unsafe { raw.as_ptr().add(offset).cast::<FILE_NOTIFY_INFORMATION>() };
        let next_off = unsafe { std::ptr::addr_of!((*entry_ptr).NextEntryOffset).read_unaligned() } as usize;
        let name_bytes = unsafe { std::ptr::addr_of!((*entry_ptr).FileNameLength).read_unaligned() } as usize;
        let name_start = offset + std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
        let name_end = name_start.saturating_add(name_bytes);
        if name_bytes % 2 == 0 && name_end <= raw.len() {
            let units: Vec<u16> = raw[name_start..name_end]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let rel = String::from_utf16_lossy(&units);
            mask |= classify_domain_path(domain, &rel);
        }
        if next_off == 0 || offset.saturating_add(next_off) <= offset {
            break;
        }
        offset += next_off;
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_handles_tags_and_prereleases() {
        assert_eq!(compare_versions("310.7", "310.7.0"), Ordering::Equal);
        assert!(is_newer_tag("v310.10.0", "310.9.16"));
        assert!(is_newer_tag("release-3.4.22", "3.4.20"));
        assert!(is_newer_tag("NR-v0.10.16", "NR-v0.10.11"));
        assert!(is_newer_tag("0.4.3-bugfix2", "0.4.3-bugfix1"));
        assert!(is_newer_tag("0.4.3-bugfix1", "0.4.3"));
        assert!(!is_newer_tag("v310.10.0-beta", "310.10.0"));
        assert!(is_newer_tag("310.10.0", "v310.10.0-rc1"));
        assert_eq!(format_quad((310 << 16) | 7, 0).as_deref(), Some("310.7"));
        assert_eq!(format_quad((310 << 16) | 9, 16 << 16).as_deref(), Some("310.9.16"));
        assert_eq!(format_quad((1 << 16) | 7, (3 << 16) | 5).as_deref(), Some("1.7.3.5"));
    }

    #[test]
    fn classify_runtime_paths_routes_and_ignores_noise() {
        assert_eq!(classify_runtime_path("dlss\\nvngx_dlss.dll"), BIT_SDKS);
        assert_eq!(classify_runtime_path("SDL3.dll"), BIT_SDKS);
        assert_eq!(classify_runtime_path("miamivice_sdk_versions.json"), BIT_SDKS);
        assert_eq!(classify_runtime_path("mods\\Kerosene.asi"), BIT_MODS);
        assert_eq!(classify_runtime_path("plugins\\vise-menu.asi"), BIT_MODS);
        assert_eq!(classify_runtime_path("xinput1_4.dll.disabled"), BIT_MODS);
        assert_eq!(classify_runtime_path("vise-bundle.json"), BIT_MODS);
        assert_eq!(classify_runtime_path("MiamiViceRuntime.exe"), BIT_RUNTIME);
        assert_eq!(classify_runtime_path("miamivice_launcher.json"), 0);
        assert_eq!(classify_runtime_path("miamivice_sdk_check.stamp"), 0);
        assert_eq!(classify_runtime_path("vise.log"), 0);
        assert_eq!(classify_runtime_path("dlss\\nvngx_dlss.dll.mivc-new"), 0);
    }

    #[test]
    fn pe_version_reads_system_dll() {
        let info = read_pe_version(Path::new(r"C:\Windows\System32\kernel32.dll"))
            .expect("kernel32.dll should carry PE version info");
        assert!(!info.preferred().is_empty());
    }

    #[test]
    fn fs_watcher_detects_sdk_and_mod_file_changes_in_realtime() {
        let root = std::env::temp_dir().join(format!("mivc-watch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("dlss")).unwrap();
        std::fs::create_dir_all(root.join("mods")).unwrap();

        let mut watcher = FsWatcher::new();
        watcher.preview_mode = false;
        watcher.sync_paths(&root.display().to_string(), "", "", "");
        let wait_active = Instant::now();
        while !watcher.is_active() && wait_active.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(watcher.is_active(), "watcher failed to activate");

        std::fs::write(root.join("dlss").join("nvngx_dlss.dll"), b"fake-dlss").unwrap();
        std::fs::write(root.join("mods").join("sample.asi"), b"fake-mod").unwrap();

        let mut seen_sdk = false;
        let mut seen_mod = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !(seen_sdk && seen_mod) {
            let d = watcher.take_dirty();
            seen_sdk |= d.sdks;
            seen_mod |= d.mods;
            if !(seen_sdk && seen_mod) {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        drop(watcher);
        let _ = std::fs::remove_dir_all(&root);
        assert!(seen_sdk && seen_mod, "expected both sdk={seen_sdk} and mod={seen_mod} events");
    }
}
