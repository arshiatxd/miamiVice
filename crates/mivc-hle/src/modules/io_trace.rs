//! Release-safe, low-overhead I/O trace (`MIVC_IO_TRACE=1`).
//!
//! Records DirectStorage and Win32/CRT file reads to `<cache>\io-trace.bin`
//! via a bounded channel and a below-normal priority background writer thread.
//! If the channel fills, events are dropped rather than blocking a reader.

use std::collections::HashMap;
use std::ffi::{CStr, c_char};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
};

pub(crate) const HEADER_MAGIC: &[u8; 8] = b"MIVCIOTR";
pub(crate) const HEADER_VERSION: u32 = 1;

pub(crate) const SOURCE_DSTORAGE: u8 = 0;
pub(crate) const SOURCE_WIN32_READFILE: u8 = 1;
pub(crate) const SOURCE_WIN32_FREAD: u8 = 2;

pub(crate) const SERVED_STORE: u8 = 0;
pub(crate) const SERVED_DISK: u8 = 1;
pub(crate) const SERVED_MEMORY: u8 = 2;
pub(crate) const SERVED_FAILED: u8 = 3;

pub(crate) const FLAG_REFUSED_SIZE: u8 = 1 << 0;
pub(crate) const FLAG_REFUSED_CAP: u8 = 1 << 1;
pub(crate) const FLAG_OVERLAPPED_PENDING: u8 = 1 << 2;

const CHANNEL_CAP: usize = 65_536;
const FLUSH_RECORDS: usize = 2048;
const FLUSH_INTERVAL: Duration = Duration::from_millis(250);

static ENABLED: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();
static SENDER: OnceLock<SyncSender<TraceMsg>> = OnceLock::new();
static PATHS: OnceLock<Mutex<PathTable>> = OnceLock::new();
static HANDLES: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();
static STREAMS: OnceLock<Mutex<HashMap<usize, u32>>> = OnceLock::new();

struct PathTable {
    next_id: u32,
    by_path: HashMap<String, u32>,
}

impl PathTable {
    fn new() -> Self {
        Self {
            next_id: 1,
            by_path: HashMap::new(),
        }
    }
}

enum TraceMsg {
    Path { id: u32, path: String },
    Event(IoEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IoEvent {
    pub(crate) source: u8,
    pub(crate) served: u8,
    pub(crate) flags: u8,
    pub(crate) mono_ms: u32,
    pub(crate) path_id: u32,
    pub(crate) offset: u64,
    pub(crate) length: u32,
    pub(crate) dest_len: u32,
    pub(crate) us_spent: u32,
    pub(crate) options: u16,
}

#[inline]
pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub(crate) fn mono_ms() -> u32 {
    START
        .get()
        .map_or(0, |t0| t0.elapsed().as_millis().min(u128::from(u32::MAX)) as u32)
}

fn env_enabled() -> bool {
    mivc_core::env_os("MIVC_IO_TRACE").is_some_and(|v| v == "1")
        || std::env::var_os("LARP_IO_TRACE").is_some_and(|v| v == "1")
}

/// Initializes `<cache_dir>\io-trace.bin` and starts the background writer when `MIVC_IO_TRACE=1`.
pub fn init(cache_dir: &Path) {
    if !env_enabled() || START.get().is_some() {
        return;
    }
    let trace_path = cache_dir.join("io-trace.bin");
    let file = match File::create(&trace_path) {
        Ok(f) => f,
        Err(error) => {
            tracing::warn!(path = %trace_path.display(), %error, "io-trace: cannot open output file");
            return;
        }
    };
    let _ = START.set(Instant::now());
    let _ = PATHS.set(Mutex::new(PathTable::new()));
    let _ = HANDLES.set(Mutex::new(HashMap::new()));
    let _ = STREAMS.set(Mutex::new(HashMap::new()));
    let (tx, rx) = mpsc::sync_channel::<TraceMsg>(CHANNEL_CAP);
    if SENDER.set(tx).is_err() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("io-trace".into())
        .spawn(move || {
            // SAFETY: sets only the current writer thread priority.
            unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            let mut writer = BufWriter::with_capacity(256 * 1024, file);
            let mut hdr = [0u8; 16];
            encode_header(&mut hdr, 0);
            if writer.write_all(&hdr).is_err() || writer.flush().is_err() {
                return;
            }
            let mut pending = 0usize;
            let mut last_flush = Instant::now();
            loop {
                match rx.recv_timeout(FLUSH_INTERVAL) {
                    Ok(msg) => {
                        if write_msg(&mut writer, msg).is_err() {
                            return;
                        }
                        pending += 1;
                        while pending < FLUSH_RECORDS {
                            match rx.try_recv() {
                                Ok(more) => {
                                    if write_msg(&mut writer, more).is_err() {
                                        return;
                                    }
                                    pending += 1;
                                }
                                Err(_) => break,
                            }
                        }
                        if (pending >= FLUSH_RECORDS || last_flush.elapsed() >= FLUSH_INTERVAL)
                            && writer.flush().is_ok()
                        {
                            pending = 0;
                            last_flush = Instant::now();
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if pending > 0 && writer.flush().is_ok() {
                            pending = 0;
                            last_flush = Instant::now();
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        let _ = writer.flush();
                        return;
                    }
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "io-trace: failed to spawn background writer");
        return;
    }
    ENABLED.store(true, Ordering::Release);
    tracing::info!(path = %trace_path.display(), "io-trace: recording enabled (MIVC_IO_TRACE=1)");
}

fn encode_header(out: &mut [u8; 16], flags: u32) {
    out[..8].copy_from_slice(HEADER_MAGIC);
    out[8..12].copy_from_slice(&HEADER_VERSION.to_le_bytes());
    out[12..16].copy_from_slice(&flags.to_le_bytes());
}

fn encode_path(id: u32, path: &str, out: &mut Vec<u8>) {
    let raw = path.as_bytes();
    let len = raw.len().min(u16::MAX as usize);
    out.clear();
    out.reserve(7 + len);
    out.push(1);
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.extend_from_slice(&raw[..len]);
}

fn encode_event(ev: &IoEvent, out: &mut [u8; 36]) {
    out[0] = 2;
    out[1] = ev.source;
    out[2] = ev.served;
    out[3] = ev.flags;
    out[4..8].copy_from_slice(&ev.mono_ms.to_le_bytes());
    out[8..12].copy_from_slice(&ev.path_id.to_le_bytes());
    out[12..20].copy_from_slice(&ev.offset.to_le_bytes());
    out[20..24].copy_from_slice(&ev.length.to_le_bytes());
    out[24..28].copy_from_slice(&ev.dest_len.to_le_bytes());
    out[28..32].copy_from_slice(&ev.us_spent.to_le_bytes());
    out[32..34].copy_from_slice(&ev.options.to_le_bytes());
    out[34..36].copy_from_slice(&0u16.to_le_bytes());
}

fn write_msg(writer: &mut impl Write, msg: TraceMsg) -> std::io::Result<()> {
    match msg {
        TraceMsg::Path { id, path } => {
            let mut buf = Vec::new();
            encode_path(id, &path, &mut buf);
            writer.write_all(&buf)
        }
        TraceMsg::Event(ev) => {
            let mut buf = [0u8; 36];
            encode_event(&ev, &mut buf);
            writer.write_all(&buf)
        }
    }
}

fn send_nonblocking(tx: &SyncSender<TraceMsg>, msg: TraceMsg) {
    match tx.try_send(msg) {
        Ok(()) => {}
        Err(TrySendError::Full(_)) => {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
        Err(TrySendError::Disconnected(_)) => {}
    }
}

pub(crate) fn intern_path(path: &str) -> u32 {
    if !enabled() || path.is_empty() {
        return 0;
    }
    let Some(table) = PATHS.get() else {
        return 0;
    };
    let (id, is_new) = {
        let mut guard = table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&id) = guard.by_path.get(path) {
            (id, false)
        } else {
            let id = guard.next_id;
            guard.next_id = guard.next_id.saturating_add(1).max(1);
            guard.by_path.insert(path.to_owned(), id);
            (id, true)
        }
    };
    if is_new && let Some(tx) = SENDER.get() {
        send_nonblocking(
            tx,
            TraceMsg::Path {
                id,
                path: path.to_owned(),
            },
        );
    }
    id
}

#[inline]
pub(crate) fn record(event: IoEvent) {
    if !enabled() {
        return;
    }
    if let Some(tx) = SENDER.get() {
        send_nonblocking(tx, TraceMsg::Event(event));
    }
}

unsafe fn string_from_wide(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < 4096 {
        // SAFETY: caller provides a readable NUL-terminated UTF-16 path.
        if unsafe { *ptr.add(len) } == 0 {
            break;
        }
        len += 1;
    }
    // SAFETY: bounded slice up to the NUL terminator.
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    Some(String::from_utf16_lossy(slice))
}

unsafe fn string_from_narrow(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller provides a NUL-terminated narrow path.
    let s = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    Some(s)
}

pub(crate) fn register_handle(handle: usize, path_wide: *const u16) {
    if !enabled() || handle == 0 || handle == usize::MAX {
        return;
    }
    // SAFETY: `path_wide` is NUL-terminated UTF-16 from Win32 file open.
    let Some(path) = (unsafe { string_from_wide(path_wide) }) else {
        return;
    };
    let id = intern_path(&path);
    if let Some(map) = HANDLES.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).insert(handle, id);
    }
}

pub(crate) fn register_handle_narrow(handle: usize, path_narrow: *const c_char) {
    if !enabled() || handle == 0 || handle == usize::MAX {
        return;
    }
    // SAFETY: `path_narrow` is NUL-terminated ANSI from Win32 CreateFileA.
    let Some(path) = (unsafe { string_from_narrow(path_narrow) }) else {
        return;
    };
    let id = intern_path(&path);
    if let Some(map) = HANDLES.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).insert(handle, id);
    }
}

#[inline]
pub(crate) fn lookup_handle(handle: usize) -> u32 {
    if !enabled() {
        return 0;
    }
    HANDLES
        .get()
        .and_then(|m| m.lock().unwrap_or_else(|e| e.into_inner()).get(&handle).copied())
        .unwrap_or(0)
}

pub(crate) fn register_stream(stream: usize, path_wide: *const u16) {
    if !enabled() || stream == 0 {
        return;
    }
    // SAFETY: `path_wide` is NUL-terminated UTF-16 from CRT file open.
    let Some(path) = (unsafe { string_from_wide(path_wide) }) else {
        return;
    };
    let id = intern_path(&path);
    if let Some(map) = STREAMS.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).insert(stream, id);
    }
}

pub(crate) fn register_stream_narrow(stream: usize, path_narrow: *const c_char) {
    if !enabled() || stream == 0 {
        return;
    }
    // SAFETY: `path_narrow` is NUL-terminated narrow path from CRT fopen.
    let Some(path) = (unsafe { string_from_narrow(path_narrow) }) else {
        return;
    };
    let id = intern_path(&path);
    if let Some(map) = STREAMS.get() {
        map.lock().unwrap_or_else(|e| e.into_inner()).insert(stream, id);
    }
}

#[inline]
pub(crate) fn lookup_stream(stream: usize) -> u32 {
    if !enabled() {
        return 0;
    }
    STREAMS
        .get()
        .and_then(|m| m.lock().unwrap_or_else(|e| e.into_inner()).get(&stream).copied())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_layout_roundtrip_matches_spec() {
        let mut out = Vec::new();
        let mut hdr = [0u8; 16];
        encode_header(&mut hdr, 0);
        out.extend_from_slice(&hdr);

        let mut pbuf = Vec::new();
        encode_path(7, r"F:\ggs\videogame2\levels.rpf", &mut pbuf);
        out.extend_from_slice(&pbuf);

        let ev = IoEvent {
            source: SOURCE_DSTORAGE,
            served: SERVED_DISK,
            flags: FLAG_REFUSED_SIZE,
            mono_ms: 12345,
            path_id: 7,
            offset: 0x1_2345_6789,
            length: 65536,
            dest_len: 131072,
            us_spent: 8420,
            options: 0x05,
        };
        let mut ebuf = [0u8; 36];
        encode_event(&ev, &mut ebuf);
        out.extend_from_slice(&ebuf);

        assert_eq!(&out[..8], HEADER_MAGIC);
        assert_eq!(u32::from_le_bytes(out[8..12].try_into().unwrap()), HEADER_VERSION);
        let p_off = 16;
        assert_eq!(out[p_off], 1);
        assert_eq!(u32::from_le_bytes(out[p_off + 1..p_off + 5].try_into().unwrap()), 7);
        let plen = u16::from_le_bytes(out[p_off + 5..p_off + 7].try_into().unwrap()) as usize;
        assert_eq!(
            std::str::from_utf8(&out[p_off + 7..p_off + 7 + plen]).unwrap(),
            r"F:\ggs\videogame2\levels.rpf"
        );
        let e_off = p_off + 7 + plen;
        assert_eq!(out.len() - e_off, 36);
        assert_eq!(out[e_off], 2);
        assert_eq!(out[e_off + 1], SOURCE_DSTORAGE);
        assert_eq!(out[e_off + 2], SERVED_DISK);
        assert_eq!(out[e_off + 3], FLAG_REFUSED_SIZE);
        assert_eq!(u32::from_le_bytes(out[e_off + 4..e_off + 8].try_into().unwrap()), 12345);
        assert_eq!(u32::from_le_bytes(out[e_off + 8..e_off + 12].try_into().unwrap()), 7);
        assert_eq!(u64::from_le_bytes(out[e_off + 12..e_off + 20].try_into().unwrap()), 0x1_2345_6789);
        assert_eq!(u32::from_le_bytes(out[e_off + 20..e_off + 24].try_into().unwrap()), 65536);
        assert_eq!(u32::from_le_bytes(out[e_off + 24..e_off + 28].try_into().unwrap()), 131072);
        assert_eq!(u32::from_le_bytes(out[e_off + 28..e_off + 32].try_into().unwrap()), 8420);
        assert_eq!(u16::from_le_bytes(out[e_off + 32..e_off + 34].try_into().unwrap()), 0x05);
    }

    #[test]
    fn full_channel_drops_without_blocking() {
        let (tx, _rx) = mpsc::sync_channel::<TraceMsg>(1);
        let ev = IoEvent {
            source: SOURCE_WIN32_READFILE,
            served: SERVED_DISK,
            flags: 0,
            mono_ms: 1,
            path_id: 1,
            offset: 0,
            length: 4096,
            dest_len: 4096,
            us_spent: 100,
            options: 0,
        };
        let before = DROPPED.load(Ordering::Relaxed);
        send_nonblocking(&tx, TraceMsg::Event(ev));
        send_nonblocking(&tx, TraceMsg::Event(ev));
        assert!(DROPPED.load(Ordering::Relaxed) >= before + 1);
    }
}
