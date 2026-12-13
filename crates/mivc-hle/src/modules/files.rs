//! Virtual drives over host folders: on the console, title storage is a
//! drive of its own, and titles build paths on that assumption.
//!
//! Every title import that takes a path is bound here. A path on a virtual
//! drive (`X:\..`, `X:/..`, `X:`, `\\?\X:\..`) is rewritten to the host
//! folder behind it and handed to the host's own function; any other path
//! goes to the host unchanged. A rewritten narrow path goes to the host's
//! wide twin, so host folders outside the ANSI code page work; never to our
//! wide wrapper, which would rewrite the host path a second time when its
//! drive letter is mounted too. Letters are chosen among those the host
//! does not use, so no host drive is hidden.
#![allow(non_snake_case)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]
#![allow(clippy::too_many_arguments)]

use std::collections::HashSet;
use std::ffi::{CStr, c_char, c_void};
use std::fs::OpenOptions;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar};
use windows_sys::Win32::Storage::FileSystem::{CREATEFILE2_EXTENDED_PARAMETERS, GetLogicalDrives};

use crate::{HleExport, HleModule, hle_export};

/// The host's own function: what the import would have been bound to.
macro_rules! host {
    ($dll:literal, $name:literal: $ty:ty) => {{
        static ADDRESS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        let address = *ADDRESS.get_or_init(|| {
            crate::host::function($dll, $name)
                .unwrap_or_else(|| panic!("the host lacks {}!{}", $dll, $name))
        });
        // SAFETY: the host exports this function with this signature.
        unsafe { std::mem::transmute::<usize, $ty>(address) }
    }};
}
pub(crate) use host;

/// Mounted drives: upper-case letter and host root (UTF-16, no trailing
/// separator, no NUL).
static DRIVES: Mutex<Vec<(u16, Vec<u16>)>> = Mutex::new(Vec::new());

fn drives() -> MutexGuard<'static, Vec<(u16, Vec<u16>)>> {
    DRIVES.lock().unwrap_or_else(|e| e.into_inner())
}

/// Gives the host folder `root` a drive letter (the same one if it already
/// has one): the highest letter neither the host nor another mount uses.
pub fn mount(root: &Path) -> Option<char> {
    let wide = root_wide(root);
    let mut drives = drives();
    if let Some(&(letter, _)) = drives.iter().find(|(_, r)| *r == wide) {
        return char::from_u32(letter.into());
    }
    // SAFETY: no arguments.
    let host = unsafe { GetLogicalDrives() };
    let letter = (b'D'..=b'Z').rev().find(|&l| {
        host >> (l - b'A') & 1 == 0 && !drives.iter().any(|(m, _)| *m == u16::from(l))
    })?;
    tracing::debug!(drive = %char::from(letter), root = %root.display(), "virtual drive: mounted");
    drives.push((letter.into(), wide));
    Some(letter.into())
}

/// Gives the host folder `root` a drive letter the console fixes (titles
/// open their package as `G:\..` and temporary files as `T:\..`). A host
/// drive of that letter is hidden from the title.
pub fn mount_at(letter: char, root: &Path) {
    let letter = letter.to_ascii_uppercase();
    let Some(index) = u32::from(letter)
        .checked_sub(u32::from('A'))
        .filter(|i| *i < 26)
    else {
        return;
    };
    // SAFETY: no arguments.
    let hides_host_drive = unsafe { GetLogicalDrives() } >> index & 1 != 0;
    tracing::debug!(drive = %letter, root = %root.display(), hides_host_drive, "virtual drive: mounted");
    let mut drives = drives();
    drives.retain(|(l, _)| u32::from(*l) != u32::from(letter));
    drives.push((letter as u16, root_wide(root)));
}

/// `root` as UTF-16, absolute, without trailing separators (a drive root
/// keeps its own).
fn root_wide(root: &Path) -> Vec<u16> {
    let root = std::path::absolute(root).unwrap_or_else(|_| root.to_owned());
    let mut wide: Vec<u16> = root.as_os_str().encode_wide().collect();
    while wide.len() > 3 && wide.last().is_some_and(|c| SEPARATORS.contains(c)) {
        wide.pop();
    }
    wide
}

const SEPARATORS: [u16; 2] = [b'\\' as u16, b'/' as u16];
const VERBATIM: [u16; 4] = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];

/// Host paths from this length on take the `\\?\` form, which lifts the
/// host's MAX_PATH limit (248 characters for a directory, 260 for a file).
const LONG: usize = 248;
const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
const GENERIC_WRITE_ACCESS: u32 = 0x4000_0000;
const OPEN_EXISTING_DISP: u32 = 3;
const WARM_ARCHIVE_MAX_BYTES: u64 = 512 << 20;

static GAME_DIR_LOWER: OnceLock<String> = OnceLock::new();
static WARMED_ARCHIVES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Handles the title opened on an audio archive (0: empty), written round
/// robin: there is no close hook, so an old entry stays until overwritten
/// or its value is opened again on another file.
static AUDIO_HANDLES: [std::sync::atomic::AtomicUsize; 16] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 16];
static AUDIO_HANDLE_NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

static CUTSCENE_HANDLES: [std::sync::atomic::AtomicUsize; 16] =
    [const { std::sync::atomic::AtomicUsize::new(0) }; 16];
static CUTSCENE_HANDLE_NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn note_handle_slot(
    slots: &[std::sync::atomic::AtomicUsize],
    next: &std::sync::atomic::AtomicUsize,
    handle: usize,
    active: bool,
) {
    use std::sync::atomic::Ordering;
    if handle == 0 {
        return;
    }
    if active {
        if !has_handle_slot(slots, handle) {
            let i = next.fetch_add(1, Ordering::Relaxed) % slots.len();
            slots[i].store(handle, Ordering::Release);
        }
    } else {
        // A reused handle value no longer names the tracked archive.
        for slot in slots {
            let _ = slot.compare_exchange(handle, 0, Ordering::AcqRel, Ordering::Relaxed);
        }
    }
}

fn has_handle_slot(slots: &[std::sync::atomic::AtomicUsize], handle: usize) -> bool {
    handle != 0
        && slots
            .iter()
            .any(|s| s.load(std::sync::atomic::Ordering::Acquire) == handle)
}

fn note_audio_handle(handle: usize, audio: bool) {
    note_handle_slot(&AUDIO_HANDLES, &AUDIO_HANDLE_NEXT, handle, audio);
}

fn is_audio_handle(handle: usize) -> bool {
    has_handle_slot(&AUDIO_HANDLES, handle)
}

fn note_cutscene_handle(handle: usize, cutscene: bool) {
    note_handle_slot(&CUTSCENE_HANDLES, &CUTSCENE_HANDLE_NEXT, handle, cutscene);
}

fn is_cutscene_handle(handle: usize) -> bool {
    has_handle_slot(&CUTSCENE_HANDLES, handle)
}

fn normalize_lower_path(path: &Path) -> String {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let s = abs.to_string_lossy().replace('/', "\\");
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.trim_end_matches('\\').to_ascii_lowercase()
}

/// Registers the title game directory so HDD archive reads can coordinate
/// with DirectStorage and keep small archives in Windows Standby cache.
pub fn set_game_dir(dir: &Path) {
    let norm = normalize_lower_path(dir);
    let _ = GAME_DIR_LOWER.set(norm);
    let _ = WARMED_ARCHIVES.set(Mutex::new(HashSet::new()));
}

pub(crate) fn game_dir() -> Option<PathBuf> {
    GAME_DIR_LOWER.get().map(PathBuf::from)
}

pub(crate) fn host_path_for_wide(path: *const u16) -> String {
    let p = wide(path);
    // SAFETY: `p.ptr()` is NUL-terminated UTF-16.
    unsafe { utf16_to_string(p.ptr()) }.unwrap_or_default()
}

unsafe fn utf16_to_string(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < 4096 {
        // SAFETY: caller provides readable NUL-terminated UTF-16 string.
        if unsafe { *ptr.add(len) } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: slice up to terminating NUL.
    Some(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }))
}

fn classify_game_path(raw: &str) -> (bool, bool, String) {
    let Some(base) = GAME_DIR_LOWER.get() else {
        return (false, false, String::new());
    };
    let norm = normalize_lower_path(Path::new(raw));
    let in_game_dir = norm == *base
        || norm
            .strip_prefix(base.as_str())
            .is_some_and(|rest| rest.starts_with('\\'));
    if !in_game_dir {
        return (false, false, norm);
    }
    let is_archive = norm.ends_with(".rpf") || norm.ends_with(".ttpf") || norm.ends_with(".bik");
    (true, is_archive, norm)
}

/// Starts a single below-normal sequential read of `path` to warm OS Standby cache.
pub(crate) fn warm_archive_sequential(path: &Path) {
    // The shader copy is on the cache drive: the original is not read.
    if shader_copy_active() && path.file_name().is_some_and(|n| n.eq_ignore_ascii_case("shaders.rpf")) {
        return;
    }
    if !super::dstorage::hdd_mode() {
        return;
    }
    let norm = normalize_lower_path(path);
    let set = WARMED_ARCHIVES.get_or_init(|| Mutex::new(HashSet::new()));
    {
        let mut guard = set.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.insert(norm.clone()) {
            return;
        }
    }
    let path_buf = PathBuf::from(&norm);
    let Ok(meta) = std::fs::metadata(&path_buf) else {
        return;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > WARM_ARCHIVE_MAX_BYTES {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("archive-warm".into())
        .spawn(move || {
            // SAFETY: lowers priority on this background cache-warming thread only.
            unsafe {
                windows_sys::Win32::System::Threading::SetThreadPriority(
                    windows_sys::Win32::System::Threading::GetCurrentThread(),
                    windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
                );
            }
            let Ok(mut file) = OpenOptions::new()
                .read(true)
                .share_mode(1 | 2 | 4)
                .custom_flags(FILE_FLAG_SEQUENTIAL_SCAN)
                .open(&path_buf)
            else {
                return;
            };
            // Low I/O priority: the title's own reads go first on the same disk.
            super::dstorage::lower_io_priority(&file);
            let t0 = std::time::Instant::now();
            let mut buf = vec![0u8; 4 << 20];
            let mut total = 0u64;
            loop {
                let n = {
                    // The world is in: the warm read stops, play reads go first.
                    if super::dstorage::hdd_play_phase() {
                        break;
                    }
                    while super::dstorage::audio_streaming() || super::dstorage::cutscene_streaming() {
                        if super::dstorage::hdd_play_phase() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(25));
                    }
                    if super::dstorage::hdd_play_phase() {
                        break;
                    }
                    let _permit = super::dstorage::HddIoPermit::acquire();
                    match file.read(&mut buf) {
                        Ok(n) => n,
                        Err(_) => break,
                    }
                };
                if n == 0 {
                    break;
                }
                total += n as u64;
            }
            tracing::info!(
                path = %path_buf.display(),
                mb = total >> 20,
                ms = t0.elapsed().as_millis() as u64,
                "hdd archive warm: sequential OS standby fill done"
            );
        });
}

/// Whether an open of one of the title's archives drops
/// `FILE_FLAG_NO_BUFFERING` in HDD mode, so its reads go through the OS
/// cache. Not the audio archives: the title streams sound from them with
/// overlapped reads, and through the cache a read that misses can complete
/// synchronously, holding the title's streaming thread for a whole HDD
/// seek behind the other reads. That was heard as noise and lag with HDD
/// sequential order on, and not with it off.
fn keeps_os_cache(in_game_dir: bool, is_archive: bool, read_only: bool, norm: &str, flags: u32) -> bool {
    if !(in_game_dir && is_archive && read_only) {
        return false;
    }
    if (flags & FILE_FLAG_OVERLAPPED) != 0 {
        return false;
    }
    if super::dstorage::is_audio_archive(norm) {
        static SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SEEN.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::info!(
                path = norm,
                flags = format_args!("{flags:#x}"),
                "hdd mode: audio archive opened with its flags kept (not through the OS cache)"
            );
        }
        return false;
    }
    true
}

fn adjust_hdd_open_flags(
    in_game_dir: bool,
    is_archive: bool,
    read_only: bool,
    norm: &str,
    flags: u32,
) -> (u32, bool) {
    let is_cutscene = in_game_dir && read_only && super::dstorage::is_cutscene_archive(norm);
    // Cutscene archives (movies.rpf / *.bik / cuts*.rpf) keep OS read-ahead even
    // if `MIVC_HDD_LOAD_ONLY` is forced on during play phase.
    let strip_no_buffering = keeps_os_cache(in_game_dir, is_archive, read_only, norm, flags)
        && (!super::dstorage::hdd_play_phase() || is_cutscene);
    let mut out_flags = flags;
    if strip_no_buffering {
        out_flags &= !FILE_FLAG_NO_BUFFERING;
        if is_cutscene {
            out_flags |= FILE_FLAG_SEQUENTIAL_SCAN;
        }
    }
    let warm_candidate = strip_no_buffering && norm.ends_with("\\shaders.rpf");
    (out_flags, warm_candidate)
}

/// The game's shaders.rpf (normalized) and its copy in the cache folder
/// (NUL-terminated), when the title's opens read the copy.
static SHADER_COPY: std::sync::OnceLock<(String, Vec<u16>)> = std::sync::OnceLock::new();

/// From the next open on, the title's read-only opens of `original` read `copy`.
pub(crate) fn set_shader_copy(original: &Path, copy: &Path) {
    let wide: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(copy.as_os_str()).chain([0]).collect();
    let key = super::dstorage::unpacked::norm(&original.to_string_lossy());
    if SHADER_COPY.set((key, wide)).is_ok() {
        tracing::info!(
            copy = %copy.display(),
            "mivc: shaders.rpf is read from its copy in the cache folder; no HDD warm-up (MIVC_SHADERS_COPY=0 turns this off)"
        );
    }
}

/// The shader copy's path when `host` is the game's shaders.rpf.
pub(crate) fn shader_copy_for(host: &str) -> Option<String> {
    let (original, copy) = SHADER_COPY.get()?;
    (super::dstorage::unpacked::norm(host) == *original)
        .then(|| String::from_utf16_lossy(&copy[..copy.len().saturating_sub(1)]))
}

pub(crate) fn shader_copy_active() -> bool {
    SHADER_COPY.get().is_some()
}

/// `p`, or the shader copy when `p` is the game's shaders.rpf opened to read.
fn redirect_shaders(p: Wide, access: u32, disposition: u32) -> Wide {
    let Some((original, copy)) = SHADER_COPY.get() else {
        return p;
    };
    if access & GENERIC_WRITE_ACCESS != 0 || disposition != OPEN_EXISTING_DISP {
        return p;
    }
    // SAFETY: `p.ptr()` is NUL-terminated UTF-16.
    let Some(s) = (unsafe { utf16_to_string(p.ptr()) }) else {
        return p;
    };
    if super::dstorage::unpacked::norm(&s) != *original {
        return p;
    }
    Wide(p.0, Some(copy.clone()))
}

fn prepare_open_wide(path: *const u16, access: u32, disposition: u32, flags: u32) -> (u32, bool, String) {
    if !super::dstorage::hdd_mode() || path.is_null() {
        return (flags, false, String::new());
    }
    // SAFETY: `path` is NUL-terminated UTF-16.
    let Some(s) = (unsafe { utf16_to_string(path) }) else {
        return (flags, false, String::new());
    };
    let (in_game_dir, is_archive, norm) = classify_game_path(&s);
    let read_only = (access & GENERIC_WRITE_ACCESS) == 0 && disposition == OPEN_EXISTING_DISP;
    let (out_flags, warm_candidate) =
        adjust_hdd_open_flags(in_game_dir, is_archive, read_only, &norm, flags);
    (out_flags, warm_candidate, norm)
}

fn record_game_handle(handle: Handle, warm_candidate: bool, norm: &str) {
    if handle as isize == -1 || handle.is_null() {
        return;
    }
    if !norm.is_empty() {
        note_audio_handle(handle as usize, super::dstorage::is_audio_archive(norm));
        note_cutscene_handle(handle as usize, super::dstorage::is_cutscene_archive(norm));
    }
    if warm_candidate {
        warm_archive_sequential(Path::new(norm));
    }
}

/// `root` and the title's `tail` as a `\\?\` path. That form turns off the
/// host's own clean-up, so `/` becomes `\` and `.` and `..` are resolved
/// here (`..` stops at the root).
fn verbatim(root: &[u16], tail: &[u16]) -> Vec<u16> {
    let backslash = u16::from(b'\\');
    let mut out = if root.starts_with(&VERBATIM) {
        root.to_vec()
    } else if let Some(unc) = root.strip_prefix(&[backslash; 2][..]) {
        let mut out = VERBATIM.to_vec();
        out.extend("UNC\\".encode_utf16());
        out.extend_from_slice(unc);
        out
    } else {
        [&VERBATIM[..], root].concat()
    };
    while out.last() == Some(&backslash) {
        out.pop();
    }
    let dot = u16::from(b'.');
    let mut parts: Vec<&[u16]> = Vec::new();
    for part in tail.split(|c| SEPARATORS.contains(c)) {
        match part {
            [] => {}
            [d] if *d == dot => {}
            [d, e] if [*d, *e] == [dot; 2] => drop(parts.pop()),
            _ => parts.push(part),
        }
    }
    for part in parts {
        out.push(backslash);
        out.extend_from_slice(part);
    }
    out
}

/// The host path, NUL-terminated, for `path` (without its NUL) if it is on
/// a virtual drive.
pub(crate) fn translate(path: &[u16]) -> Option<Vec<u16>> {
    let (prefix, rest) = match path.strip_prefix(&VERBATIM[..]) {
        Some(rest) => (&VERBATIM[..], rest),
        None => (&[][..], path),
    };
    let &[letter, colon, ..] = rest else {
        return None;
    };
    if colon != u16::from(b':') {
        return None;
    }
    let letter = u8::try_from(letter).ok().filter(u8::is_ascii_alphabetic)?;
    let letter = u16::from(letter.to_ascii_uppercase());
    let drives = drives();
    let (_, root) = drives.iter().find(|(l, _)| *l == letter)?;
    let tail = &rest[2..];
    if prefix.is_empty() && root.len() + tail.len() >= LONG {
        let mut out = verbatim(root, tail);
        out.push(0);
        return Some(out);
    }
    let mut out = prefix.to_vec();
    out.extend_from_slice(root);
    // `X:` and `X:name` are relative to the root.
    if !tail.first().is_some_and(|c| SEPARATORS.contains(c)) {
        out.push(b'\\'.into());
    }
    let verbatim = !prefix.is_empty();
    out.extend(tail.iter().map(|&c| {
        if verbatim && c == u16::from(b'/') {
            b'\\'.into()
        } else {
            c
        }
    }));
    out.push(0);
    Some(out)
}

/// A title's wide path: the host path when it is on a virtual drive, else
/// the title's own pointer.
struct Wide(*const u16, Option<Vec<u16>>);

impl Wide {
    fn ptr(&self) -> *const u16 {
        self.1.as_ref().map_or(self.0, |p| p.as_ptr())
    }
}

fn wide(path: *const u16) -> Wide {
    if path.is_null() {
        return Wide(path, None);
    }
    // SAFETY: the title passes a NUL-terminated path.
    let path_slice = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        std::slice::from_raw_parts(path, len)
    };
    let host = translate(path_slice);
    trace(path_slice, host.as_deref());
    Wide(path, host)
}

/// Every title path at trace level, with the host path if rewritten.
fn trace(path: &[u16], host: Option<&[u16]>) {
    tracing::trace!(
        path = %String::from_utf16_lossy(path),
        host = host.map(|h| String::from_utf16_lossy(&h[..h.len() - 1])),
        "title path: passed to the host"
    );
}

/// A narrow path (ANSI code page, as the host decodes it) on a virtual
/// drive, as a wide host path.
fn narrow(path: *const c_char) -> Option<Vec<u16>> {
    if path.is_null() {
        return None;
    }
    // SAFETY: the title passes a NUL-terminated path.
    let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
    // The drive part is ASCII in every code page; decode only candidates.
    match bytes.strip_prefix(br"\\?\").unwrap_or(bytes) {
        [letter, b':', ..] if letter.is_ascii_alphabetic() => {}
        _ => {
            tracing::trace!(path = %String::from_utf8_lossy(bytes), "title path: passed to the host");
            return None;
        }
    }
    let len = i32::try_from(bytes.len()).ok()?;
    // SAFETY: sizing call, then a call with room for `n` units.
    let wide = unsafe {
        let n = MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        let mut wide = vec![0u16; usize::try_from(n).ok()?];
        MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), n);
        wide
    };
    let host = translate(&wide);
    trace(&wide, host.as_deref());
    host
}

/// An ASCII mode string (`"rb"`, `"w, ccs=UTF-8"`) for a wide CRT call.
fn widen(mode: *const c_char) -> Vec<u16> {
    if mode.is_null() {
        return vec![0];
    }
    // SAFETY: a NUL-terminated mode string.
    let bytes = unsafe { CStr::from_ptr(mode) }.to_bytes();
    bytes.iter().map(|&b| u16::from(b)).chain([0]).collect()
}

type Handle = *mut c_void;
type File = *mut c_void;

// kernel32 and its file API sets.

pub extern "system" fn CreateFileW(
    path: *const u16,
    access: u32,
    share: u32,
    security: *const c_void,
    disposition: u32,
    flags: u32,
    template: Handle,
) -> Handle {
    let p = wide(path);
    let (adj_flags, warm_candidate, norm) =
        prepare_open_wide(p.ptr(), access, disposition, flags);
    let p = redirect_shaders(p, access, disposition);
    let handle = host!("kernel32.dll", "CreateFileW": extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, Handle) -> Handle)(
        p.ptr(),
        access,
        share,
        security,
        disposition,
        adj_flags,
        template,
    );
    record_game_handle(handle, warm_candidate, &norm);
    super::io_trace::register_handle(handle as usize, p.ptr());
    handle
}

pub extern "system" fn CreateFileA(
    path: *const c_char,
    access: u32,
    share: u32,
    security: *const c_void,
    disposition: u32,
    flags: u32,
    template: Handle,
) -> Handle {
    match narrow(path) {
        Some(p) => {
            let (adj_flags, warm_candidate, norm) =
                prepare_open_wide(p.as_ptr(), access, disposition, flags);
            let handle = host!("kernel32.dll", "CreateFileW": extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, Handle) -> Handle)(
                p.as_ptr(),
                access,
                share,
                security,
                disposition,
                adj_flags,
                template,
            );
            record_game_handle(handle, warm_candidate, &norm);
            super::io_trace::register_handle(handle as usize, p.as_ptr());
            handle
        }
        None => {
            let mut warm_candidate = false;
            let mut norm = String::new();
            let mut adj_flags = flags;
            if super::dstorage::hdd_mode() && !path.is_null() {
                // SAFETY: `path` is NUL-terminated ANSI.
                let s = unsafe { CStr::from_ptr(path) }.to_string_lossy();
                let (ig, isa, n) = classify_game_path(&s);
                let ro = (access & GENERIC_WRITE_ACCESS) == 0 && disposition == OPEN_EXISTING_DISP;
                let (out_flags, warm) = adjust_hdd_open_flags(ig, isa, ro, &n, flags);
                adj_flags = out_flags;
                warm_candidate = warm;
                norm = n;
            }
            let handle = host!("kernel32.dll", "CreateFileA": extern "system" fn(*const c_char, u32, u32, *const c_void, u32, u32, Handle) -> Handle)(
                path,
                access,
                share,
                security,
                disposition,
                adj_flags,
                template,
            );
            record_game_handle(handle, warm_candidate, &norm);
            super::io_trace::register_handle_narrow(handle as usize, path);
            handle
        }
    }
}

/// Used by Bink.
pub extern "system" fn CreateFile2(
    path: *const u16,
    access: u32,
    share: u32,
    disposition: u32,
    params: *const c_void,
) -> Handle {
    let p = wide(path);
    let (mut local_params, has_params) = if !params.is_null() {
        // SAFETY: caller provides a valid `CREATEFILE2_EXTENDED_PARAMETERS`.
        (unsafe { *params.cast::<CREATEFILE2_EXTENDED_PARAMETERS>() }, true)
    } else {
        // SAFETY: zero-initialized POD struct, used only if `has_params`.
        (unsafe { std::mem::zeroed::<CREATEFILE2_EXTENDED_PARAMETERS>() }, false)
    };
    let in_flags = if has_params { local_params.dwFileFlags } else { 0 };
    let (adj_flags, warm_candidate, norm) =
        prepare_open_wide(p.ptr(), access, disposition, in_flags);
    let p = redirect_shaders(p, access, disposition);
    let eff_params = if has_params && adj_flags != in_flags {
        local_params.dwFileFlags = adj_flags;
        (&local_params as *const CREATEFILE2_EXTENDED_PARAMETERS).cast()
    } else {
        params
    };
    let handle = host!("kernel32.dll", "CreateFile2": extern "system" fn(*const u16, u32, u32, u32, *const c_void) -> Handle)(
        p.ptr(),
        access,
        share,
        disposition,
        eff_params,
    );
    record_game_handle(handle, warm_candidate, &norm);
    super::io_trace::register_handle(handle as usize, p.ptr());
    handle
}

pub extern "system" fn DeleteFileA(path: *const c_char) -> i32 {
    match narrow(path) {
        Some(p) => {
            host!("kernel32.dll", "DeleteFileW": extern "system" fn(*const u16) -> i32)(p.as_ptr())
        }
        None => {
            host!("kernel32.dll", "DeleteFileA": extern "system" fn(*const c_char) -> i32)(path)
        }
    }
}

pub extern "system" fn DeleteFileW(path: *const u16) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "DeleteFileW": extern "system" fn(*const u16) -> i32)(p.ptr())
}

pub extern "system" fn RemoveDirectoryW(path: *const u16) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "RemoveDirectoryW": extern "system" fn(*const u16) -> i32)(p.ptr())
}

pub extern "system" fn SetFileAttributesW(path: *const u16, attributes: u32) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "SetFileAttributesW": extern "system" fn(*const u16, u32) -> i32)(
        p.ptr(),
        attributes,
    )
}

pub extern "system" fn GetFileAttributesA(path: *const c_char) -> u32 {
    match narrow(path) {
        Some(p) => {
            host!("kernel32.dll", "GetFileAttributesW": extern "system" fn(*const u16) -> u32)(
                p.as_ptr(),
            )
        }
        None => {
            host!("kernel32.dll", "GetFileAttributesA": extern "system" fn(*const c_char) -> u32)(
                path,
            )
        }
    }
}

pub extern "system" fn CreateDirectoryW(path: *const u16, security: *const c_void) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "CreateDirectoryW": extern "system" fn(*const u16, *const c_void) -> i32)(
        p.ptr(),
        security,
    )
}

pub extern "system" fn GetFileAttributesExW(
    path: *const u16,
    level: i32,
    info: *mut c_void,
) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "GetFileAttributesExW": extern "system" fn(*const u16, i32, *mut c_void) -> i32)(
        p.ptr(),
        level,
        info,
    )
}

pub extern "system" fn GetFileAttributesW(path: *const u16) -> u32 {
    let p = wide(path);
    host!("kernel32.dll", "GetFileAttributesW": extern "system" fn(*const u16) -> u32)(p.ptr())
}

pub extern "system" fn GetDiskFreeSpaceExW(
    path: *const u16,
    available: *mut u64,
    total: *mut u64,
    free: *mut u64,
) -> i32 {
    let p = wide(path);
    host!("kernel32.dll", "GetDiskFreeSpaceExW": extern "system" fn(*const u16, *mut u64, *mut u64, *mut u64) -> i32)(
        p.ptr(),
        available,
        total,
        free,
    )
}

/// Wants a volume root: a virtual drive answers for the host volume its
/// folder is on.
pub extern "system" fn GetDiskFreeSpaceW(
    root: *const u16,
    sectors_per_cluster: *mut u32,
    bytes_per_sector: *mut u32,
    free_clusters: *mut u32,
    clusters: *mut u32,
) -> i32 {
    let mut p = wide(root);
    if let Some(host) = &mut p.1
        && let [letter, colon, sep, ..] = host[..]
        && colon == u16::from(b':')
        && SEPARATORS.contains(&sep)
    {
        *host = vec![letter, colon, sep, 0];
    }
    host!("kernel32.dll", "GetDiskFreeSpaceW": extern "system" fn(*const u16, *mut u32, *mut u32, *mut u32, *mut u32) -> i32)(
        p.ptr(),
        sectors_per_cluster,
        bytes_per_sector,
        free_clusters,
        clusters,
    )
}

pub extern "system" fn FindFirstFileW(path: *const u16, data: *mut c_void) -> Handle {
    let p = wide(path);
    host!("kernel32.dll", "FindFirstFileW": extern "system" fn(*const u16, *mut c_void) -> Handle)(
        p.ptr(),
        data,
    )
}

pub extern "system" fn FindFirstFileExW(
    path: *const u16,
    level: i32,
    data: *mut c_void,
    search: i32,
    filter: *mut c_void,
    flags: u32,
) -> Handle {
    let p = wide(path);
    host!("kernel32.dll", "FindFirstFileExW": extern "system" fn(*const u16, i32, *mut c_void, i32, *mut c_void, u32) -> Handle)(
        p.ptr(),
        level,
        data,
        search,
        filter,
        flags,
    )
}

pub extern "system" fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32 {
    let (from, to) = (wide(from), wide(to));
    host!("kernel32.dll", "MoveFileExW": extern "system" fn(*const u16, *const u16, u32) -> i32)(
        from.ptr(),
        to.ptr(),
        flags,
    )
}

pub extern "system" fn SetCurrentDirectoryA(path: *const c_char) -> i32 {
    match narrow(path) {
        Some(p) => {
            host!("kernel32.dll", "SetCurrentDirectoryW": extern "system" fn(*const u16) -> i32)(
                p.as_ptr(),
            )
        }
        None => {
            host!("kernel32.dll", "SetCurrentDirectoryA": extern "system" fn(*const c_char) -> i32)(
                path,
            )
        }
    }
}

// The C runtime (ucrtbase, which the title's CRT imports bind to).

pub extern "C" fn _wfopen(path: *const u16, mode: *const u16) -> File {
    let p = wide(path);
    let stream = host!("ucrtbase.dll", "_wfopen": extern "C" fn(*const u16, *const u16) -> File)(p.ptr(), mode);
    super::io_trace::register_stream(stream as usize, p.ptr());
    stream
}

pub extern "C" fn _wfopen_s(out: *mut File, path: *const u16, mode: *const u16) -> i32 {
    let p = wide(path);
    let rc = host!("ucrtbase.dll", "_wfopen_s": extern "C" fn(*mut File, *const u16, *const u16) -> i32)(
        out,
        p.ptr(),
        mode,
    );
    if rc == 0 && !out.is_null() {
        // SAFETY: host wrote opened stream into non-null `out`.
        let stream = unsafe { *out };
        super::io_trace::register_stream(stream as usize, p.ptr());
    }
    rc
}

pub extern "C" fn _wfsopen(path: *const u16, mode: *const u16, share: i32) -> File {
    let p = wide(path);
    let stream = host!("ucrtbase.dll", "_wfsopen": extern "C" fn(*const u16, *const u16, i32) -> File)(
        p.ptr(),
        mode,
        share,
    );
    super::io_trace::register_stream(stream as usize, p.ptr());
    stream
}

// Kernel reads into title memory. The GPU side leaves blocks of title GPU
// buffers read-only to see the title's next write, and the kernel's writes
// fail there instead of faulting into its handler; the title's
// synchronous reads (title+0x313fc0) read straight into 4 KiB-aligned
// destinations and retry a failed `ReadFile` forever. So the destination
// is opened first. A block guarded again before the kernel writes it (the
// guard over all the views of a page protects other views from other
// threads) fails that `ReadFile`, and the title's retry opens it again;
// `fread` has no such retry and reads beside instead (see there).

pub extern "system" fn ReadFile(
    file: *mut c_void,
    buffer: *mut u8,
    len: u32,
    read: *mut u32,
    overlapped: *mut c_void,
) -> i32 {
    use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, GetLastError, SetLastError};
    use windows_sys::Win32::System::IO::OVERLAPPED;

    let tracing_io = super::io_trace::enabled();
    let trace_offset = if tracing_io {
        if !overlapped.is_null() {
            // SAFETY: caller passed valid OVERLAPPED struct pointer.
            let ov = unsafe { &*overlapped.cast::<OVERLAPPED>() };
            // SAFETY: union holds Offset/OffsetHigh for file I/O.
            unsafe {
                (u64::from(ov.Anonymous.Anonymous.OffsetHigh) << 32)
                    | u64::from(ov.Anonymous.Anonymous.Offset)
            }
        } else {
            let mut pos = 0i64;
            let ok = host!("kernel32.dll", "SetFilePointerEx": extern "system" fn(*mut c_void, i64, *mut i64, u32) -> i32)(
                file,
                0,
                &mut pos,
                1,
            );
            if ok != 0 && pos >= 0 { pos as u64 } else { u64::MAX }
        }
    } else {
        0
    };
    let trace_t0 = tracing_io.then(std::time::Instant::now);

    // Sound and cutscene reads on an HDD hold back competing disk reads
    // while their stream runs.
    let hdd = super::dstorage::hdd_mode();
    let _audio_read = (hdd && is_audio_handle(file as usize))
        .then(super::dstorage::AudioRead::begin);
    let _cutscene_read = (hdd && is_cutscene_handle(file as usize))
        .then(super::dstorage::CutsceneRead::begin);
    // Opened before the read; the consumers of the bytes are told once they
    // are in, whether the read succeeded or failed (part may be written).
    mivc_gpu::kernel_write_begins(buffer as usize, len as usize);
    let (done, error) = {
        // The kernel's write into a page that is not mapped fails the read
        // with no fault a handler could wait out: no change of the runtime's
        // takes a view under these bytes away meanwhile (a view is taken
        // away whole and mapped again to change one page of it, `xmem.rs`).
        // A read that completes later (overlapped) is not held.
        let _held = mivc_gpu::title_memory_reading(buffer as usize, len as usize);
        let done = host!("kernel32.dll", "ReadFile": extern "system" fn(*mut c_void, *mut u8, u32, *mut u32, *mut c_void) -> i32)(
            file, buffer, len, read, overlapped,
        );
        // SAFETY: plain call.
        (done, unsafe { GetLastError() })
    };
    if let Some(t0) = trace_t0 {
        let us_spent = t0.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
        let is_pending = done == 0 && error == ERROR_IO_PENDING;
        let actual_len = if done != 0 && !read.is_null() {
            // SAFETY: host wrote byte count to non-null `read` before returning non-zero.
            unsafe { *read }
        } else if is_pending {
            len
        } else {
            0
        };
        let (served, flags) = if done != 0 {
            (super::io_trace::SERVED_DISK, 0)
        } else if is_pending {
            (super::io_trace::SERVED_DISK, super::io_trace::FLAG_OVERLAPPED_PENDING)
        } else {
            (super::io_trace::SERVED_FAILED, 0)
        };
        super::io_trace::record(super::io_trace::IoEvent {
            source: super::io_trace::SOURCE_WIN32_READFILE,
            served,
            flags,
            mono_ms: super::io_trace::mono_ms(),
            path_id: super::io_trace::lookup_handle(file as usize),
            offset: trace_offset,
            length: actual_len,
            dest_len: actual_len,
            us_spent,
            options: 0,
        });
    }
    // An overlapped read still under way gets its bytes later, and nothing
    // here sees it end: its consumers are told now, before the bytes are in.
    // The title's callers read synchronously, so any such read says that
    // premise is wrong (said with their count, at each power of two).
    if done == 0 && error == ERROR_IO_PENDING {
        static PENDING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = PENDING.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::warn!(
                n,
                len,
                buffer = format_args!("{:#x}", buffer as usize),
                "ReadFile: an overlapped read into title memory completes later; its consumers are told before its bytes are in"
            );
        }
    }
    mivc_gpu::kernel_wrote(buffer as usize, len as usize);
    // The title reads the read's own error, not one of the telling's.
    // SAFETY: plain call.
    unsafe { SetLastError(error) };
    done
}

/// The bytes a `fread` of `count` items of `size` asks for, or `None`
/// where the product overflows `usize`.
fn fread_total(size: usize, count: usize) -> Option<usize> {
    size.checked_mul(count)
}

/// The host CRT reads large requests straight into the caller's buffer
/// through the kernel, whose write fails on a guarded block instead of
/// faulting into the guard. So the bytes are read beside, a chunk at a time
/// (a caller may ask for far more than the file holds), and copied in from
/// user mode, where a guarded block faults into the guard like the title's
/// own writes. Returns the items read, as the CRT does; the bytes of a
/// partial last item are copied too, as the CRT leaves them.
pub extern "C" fn fread(buffer: *mut u8, size: usize, count: usize, stream: File) -> usize {
    let read = host!("ucrtbase.dll", "fread": extern "C" fn(*mut u8, usize, usize, File) -> usize);
    // An overflowing request goes to the CRT as-is, like the null-buffer
    // case below, never through the chunked copy with a saturated total:
    // saturating to `usize::MAX` would stream the whole file past the
    // caller's buffer where the CRT's own arithmetic wraps instead.
    let Some(total) = fread_total(size, count) else {
        return read(buffer, size, count, stream);
    };
    if buffer.is_null() || total == 0 {
        // The CRT's own checks and answer (EINVAL, or nothing to read).
        return read(buffer, size, count, stream);
    }
    let tracing_io = super::io_trace::enabled();
    let trace_offset = if tracing_io {
        let pos = host!("ucrtbase.dll", "_ftelli64": extern "C" fn(File) -> i64)(stream);
        if pos >= 0 { pos as u64 } else { u64::MAX }
    } else {
        0
    };
    let trace_t0 = tracing_io.then(std::time::Instant::now);
    const CHUNK: usize = 1 << 20;
    thread_local! {
        static BESIDE: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let cap = total.min(CHUNK);
    let read_into = |beside: &mut Vec<u8>| {
        if beside.len() < cap {
            if beside.capacity() < cap {
                let extra = cap - beside.len();
                beside.reserve_exact(extra);
            }
            beside.resize(cap, 0);
        }
        let mut done = 0;
        while done < total {
            let want = (total - done).min(CHUNK);
            let n = read(beside.as_mut_ptr(), 1, want, stream);
            if n > 0 {
                // Opened before the copy; the consumers are told once the bytes
                // are in.
                mivc_gpu::kernel_write_begins(buffer as usize + done, n);
                // SAFETY: the caller's buffer holds `size * count` bytes, and
                // `done + n` is at most that.
                unsafe { std::ptr::copy_nonoverlapping(beside.as_ptr(), buffer.add(done), n) };
                mivc_gpu::kernel_wrote(buffer as usize + done, n);
                done += n;
            }
            if n < want {
                break;
            }
        }
        if beside.capacity() > CHUNK {
            beside.clear();
            beside.shrink_to(CHUNK);
        }
        (done, done / size)
    };
    let (done_bytes, items) = BESIDE
        .try_with(|cell| match cell.try_borrow_mut() {
            Ok(mut beside) => read_into(&mut beside),
            Err(_) => read_into(&mut vec![0u8; cap]),
        })
        .unwrap_or_else(|_| read_into(&mut vec![0u8; cap]));
    if let Some(t0) = trace_t0 {
        let len_u32 = done_bytes.min(u32::MAX as usize) as u32;
        super::io_trace::record(super::io_trace::IoEvent {
            source: super::io_trace::SOURCE_WIN32_FREAD,
            served: if done_bytes > 0 {
                super::io_trace::SERVED_DISK
            } else {
                super::io_trace::SERVED_FAILED
            },
            flags: 0,
            mono_ms: super::io_trace::mono_ms(),
            path_id: super::io_trace::lookup_stream(stream as usize),
            offset: trace_offset,
            length: len_u32,
            dest_len: len_u32,
            us_spent: t0.elapsed().as_micros().min(u128::from(u32::MAX)) as u32,
            options: 0,
        });
    }
    items
}

pub extern "C" fn fopen(path: *const c_char, mode: *const c_char) -> File {
    match narrow(path) {
        Some(p) => {
            let stream = host!("ucrtbase.dll", "_wfopen": extern "C" fn(*const u16, *const u16) -> File)(
                p.as_ptr(),
                widen(mode).as_ptr(),
            );
            super::io_trace::register_stream(stream as usize, p.as_ptr());
            stream
        }
        None => {
            let stream = host!("ucrtbase.dll", "fopen": extern "C" fn(*const c_char, *const c_char) -> File)(
                path, mode,
            );
            super::io_trace::register_stream_narrow(stream as usize, path);
            stream
        }
    }
}

pub extern "C" fn fopen_s(out: *mut File, path: *const c_char, mode: *const c_char) -> i32 {
    match narrow(path) {
        Some(p) => {
            let rc = host!("ucrtbase.dll", "_wfopen_s": extern "C" fn(*mut File, *const u16, *const u16) -> i32)(
                out,
                p.as_ptr(),
                widen(mode).as_ptr(),
            );
            if rc == 0 && !out.is_null() {
                // SAFETY: host wrote opened stream into non-null `out`.
                let stream = unsafe { *out };
                super::io_trace::register_stream(stream as usize, p.as_ptr());
            }
            rc
        }
        None => {
            let rc = host!("ucrtbase.dll", "fopen_s": extern "C" fn(*mut File, *const c_char, *const c_char) -> i32)(
                out, path, mode,
            );
            if rc == 0 && !out.is_null() {
                // SAFETY: host wrote opened stream into non-null `out`.
                super::io_trace::register_stream_narrow(unsafe { *out } as usize, path);
            }
            rc
        }
    }
}

/// `_open(path, flags[, mode])` is variadic; on x64 the optional integer
/// travels in the same register either way, so it is passed on as is.
pub extern "C" fn _open(path: *const c_char, flags: i32, mode: i32) -> i32 {
    match narrow(path) {
        Some(p) => host!("ucrtbase.dll", "_wopen": extern "C" fn(*const u16, i32, i32) -> i32)(
            p.as_ptr(),
            flags,
            mode,
        ),
        None => host!("ucrtbase.dll", "_open": extern "C" fn(*const c_char, i32, i32) -> i32)(
            path, flags, mode,
        ),
    }
}

/// See [`_open`]; used by libHttpClient.
pub extern "C" fn _wopen(path: *const u16, flags: i32, mode: i32) -> i32 {
    let p = wide(path);
    host!("ucrtbase.dll", "_wopen": extern "C" fn(*const u16, i32, i32) -> i32)(
        p.ptr(),
        flags,
        mode,
    )
}

pub extern "C" fn _wstat64(path: *const u16, stat: *mut c_void) -> i32 {
    let p = wide(path);
    host!("ucrtbase.dll", "_wstat64": extern "C" fn(*const u16, *mut c_void) -> i32)(p.ptr(), stat)
}

pub extern "C" fn _stat64i32(path: *const c_char, stat: *mut c_void) -> i32 {
    match narrow(path) {
        Some(p) => {
            host!("ucrtbase.dll", "_wstat64i32": extern "C" fn(*const u16, *mut c_void) -> i32)(
                p.as_ptr(),
                stat,
            )
        }
        None => {
            host!("ucrtbase.dll", "_stat64i32": extern "C" fn(*const c_char, *mut c_void) -> i32)(
                path, stat,
            )
        }
    }
}

pub extern "C" fn remove(path: *const c_char) -> i32 {
    match narrow(path) {
        Some(p) => host!("ucrtbase.dll", "_wremove": extern "C" fn(*const u16) -> i32)(p.as_ptr()),
        None => host!("ucrtbase.dll", "remove": extern "C" fn(*const c_char) -> i32)(path),
    }
}

pub extern "C" fn _wchmod(path: *const u16, mode: i32) -> i32 {
    let p = wide(path);
    host!("ucrtbase.dll", "_wchmod": extern "C" fn(*const u16, i32) -> i32)(p.ptr(), mode)
}

pub extern "C" fn _wutime64(path: *const u16, times: *mut c_void) -> i32 {
    let p = wide(path);
    host!("ucrtbase.dll", "_wutime64": extern "C" fn(*const u16, *mut c_void) -> i32)(
        p.ptr(),
        times,
    )
}

// The C++ library: `std::basic_filebuf::open` goes through `_Fiopen`.

const FIOPEN: &str = "?_Fiopen@std@@YAPEAU_iobuf@@PEBDHH@Z";
const FIOPEN_WIDE: &str = "?_Fiopen@std@@YAPEAU_iobuf@@PEB_WHH@Z";

/// `_Fiopen(const wchar_t* path, ios_base::openmode, int protection)`.
extern "C" fn fiopen_wide(path: *const u16, mode: i32, protection: i32) -> File {
    let p = wide(path);
    host!("msvcp140.dll", "?_Fiopen@std@@YAPEAU_iobuf@@PEB_WHH@Z": extern "C" fn(*const u16, i32, i32) -> File)(
        p.ptr(),
        mode,
        protection,
    )
}

/// `_Fiopen(const char* path, ios_base::openmode, int protection)`.
extern "C" fn fiopen(path: *const c_char, mode: i32, protection: i32) -> File {
    match narrow(path) {
        Some(p) => {
            host!("msvcp140.dll", "?_Fiopen@std@@YAPEAU_iobuf@@PEB_WHH@Z": extern "C" fn(*const u16, i32, i32) -> File)(
                p.as_ptr(),
                mode,
                protection,
            )
        }
        None => {
            host!("msvcp140.dll", "?_Fiopen@std@@YAPEAU_iobuf@@PEBDHH@Z": extern "C" fn(*const c_char, i32, i32) -> File)(
                path, mode, protection,
            )
        }
    }
}

pub(crate) fn module() -> HleModule {
    HleModule {
        name: "files",
        dlls: &[
            "kernel32.dll",
            "kernelbase.dll",
            "api-ms-win-core-file-*",
            "api-ms-win-core-processenvironment-*",
            "ucrtbase.dll",
            "api-ms-win-crt-stdio-*",
            "api-ms-win-crt-filesystem-*",
            "api-ms-win-crt-time-*",
            "msvcp140.dll",
        ],
        exports: vec![
            hle_export!(ReadFile),
            hle_export!(fread),
            hle_export!(CreateFileW),
            hle_export!(CreateFileA),
            hle_export!(CreateFile2),
            hle_export!(DeleteFileA),
            hle_export!(DeleteFileW),
            hle_export!(RemoveDirectoryW),
            hle_export!(SetFileAttributesW),
            hle_export!(GetFileAttributesA),
            hle_export!(CreateDirectoryW),
            hle_export!(GetFileAttributesW),
            hle_export!(GetFileAttributesExW),
            hle_export!(GetDiskFreeSpaceExW),
            hle_export!(GetDiskFreeSpaceW),
            hle_export!(FindFirstFileW),
            hle_export!(FindFirstFileExW),
            hle_export!(MoveFileExW),
            hle_export!(SetCurrentDirectoryA),
            hle_export!(_wfopen),
            hle_export!(_wfopen_s),
            hle_export!(_wfsopen),
            hle_export!(fopen),
            hle_export!(fopen_s),
            hle_export!(_open),
            hle_export!(_wopen),
            hle_export!(_wstat64),
            hle_export!(_stat64i32),
            hle_export!(remove),
            hle_export!(_wchmod),
            hle_export!(_wutime64),
            HleExport {
                name: FIOPEN,
                address: fiopen as *const () as usize,
            },
            HleExport {
                name: FIOPEN_WIDE,
                address: fiopen_wide as *const () as usize,
            },
        ],
    }
}

#[cfg(test)]
mod fread_tests {
    #[test]
    fn an_overflowing_fread_request_has_no_total() {
        assert_eq!(super::fread_total(4, 1024), Some(4096));
        assert_eq!(super::fread_total(0, usize::MAX), Some(0));
        assert_eq!(super::fread_total(usize::MAX, 2), None);
        assert_eq!(super::fread_total(usize::MAX / 2 + 1, 2), None);
    }
}

#[cfg(test)]
mod audio_open_tests {
    use super::{
        adjust_hdd_open_flags, is_audio_handle, is_cutscene_handle, keeps_os_cache,
        note_audio_handle, note_cutscene_handle, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED,
        FILE_FLAG_SEQUENTIAL_SCAN,
    };

    #[test]
    fn audio_handles_are_tracked_until_reused() {
        note_audio_handle(0x7a40, true);
        note_audio_handle(0x7a44, true);
        assert!(is_audio_handle(0x7a40));
        assert!(is_audio_handle(0x7a44));
        note_audio_handle(0x7a40, false);
        assert!(!is_audio_handle(0x7a40));
        assert!(is_audio_handle(0x7a44));
        assert!(!is_audio_handle(0));
    }

    #[test]
    fn cutscene_handles_are_tracked_separately_until_reused() {
        note_cutscene_handle(0x8b10, true);
        note_cutscene_handle(0x8b14, true);
        assert!(is_cutscene_handle(0x8b10));
        assert!(!is_audio_handle(0x8b10));
        note_cutscene_handle(0x8b10, false);
        assert!(!is_cutscene_handle(0x8b10));
        assert!(is_cutscene_handle(0x8b14));
        assert!(!is_cutscene_handle(0));
    }

    #[test]
    fn audio_archives_keep_no_buffering_while_cutscenes_get_os_readahead() {
        assert!(keeps_os_cache(true, true, true, "f:\\game\\x64a.rpf", FILE_FLAG_NO_BUFFERING));
        assert!(keeps_os_cache(true, true, true, "f:\\game\\movies.rpf", FILE_FLAG_NO_BUFFERING));
        assert!(keeps_os_cache(true, true, true, "f:\\game\\movies\\intro.bik", FILE_FLAG_NO_BUFFERING));
        assert!(!keeps_os_cache(true, true, true, "f:\\game\\x64a.rpf", FILE_FLAG_OVERLAPPED));
        assert!(!keeps_os_cache(true, true, true, "f:\\game\\audio.rpf", FILE_FLAG_NO_BUFFERING));
        assert!(!keeps_os_cache(true, true, true, "f:\\game\\update\\audio_rel.rpf", 0));
        assert!(!keeps_os_cache(false, true, true, "f:\\other\\x64a.rpf", 0));
        assert!(!keeps_os_cache(true, true, false, "f:\\game\\x64a.rpf", 0));
        assert!(!keeps_os_cache(true, false, true, "f:\\game\\settings.ini", 0));

        let (movie_flags, warm_movie) = adjust_hdd_open_flags(
            true,
            true,
            true,
            "f:\\game\\movies.rpf",
            FILE_FLAG_NO_BUFFERING,
        );
        assert_eq!(movie_flags & FILE_FLAG_NO_BUFFERING, 0);
        assert_ne!(movie_flags & FILE_FLAG_SEQUENTIAL_SCAN, 0);
        assert!(!warm_movie);
    }
}
