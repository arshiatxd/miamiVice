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
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

use mivc_formats::bcpack::{self, Tables};
use mivc_gpu::mips::Destination;

mod destinations;
mod prefetch;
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

pub(crate) fn hdd_mode() -> bool {
    static HDD: OnceLock<bool> = OnceLock::new();
    *HDD.get_or_init(|| {
        ["MIVC_DSTORAGE_HDD_MODE", "MIAMIVICE_DSTORAGE_HDD_MODE", "LARP_DSTORAGE_HDD_MODE", "LARP_DSTORAGE_HDD_ELEVATOR"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .any(|v| v.trim() == "1")
    })
}

fn hdd_concurrency() -> usize {
    static CONC: OnceLock<usize> = OnceLock::new();
    *CONC.get_or_init(|| {
        ["MIVC_DSTORAGE_HDD_CONCURRENCY", "LARP_DSTORAGE_HDD_CONCURRENCY"]
            .into_iter()
            .filter_map(|k| std::env::var(k).ok())
            .find_map(|s| s.trim().parse::<usize>().ok())
            .map(|n| n.clamp(1, 8))
            .unwrap_or(4)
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
            Some("none" | "0" | "off") => 0,
            _ => FILE_FLAG_SEQUENTIAL_SCAN,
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
            .unwrap_or(16)
    })
}

static HDD_IO_LOCK: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
static HDD_IO_ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn hdd_io_active() -> bool {
    HDD_IO_ACTIVE.load(Ordering::Acquire) > 0
}

pub(crate) struct HddIoPermit;
impl HddIoPermit {
    pub(crate) fn acquire() -> Option<Self> {
        if !hdd_mode() {
            return None;
        }
        let limit = hdd_concurrency();
        let (mtx, cv) = HDD_IO_LOCK.get_or_init(|| (Mutex::new(0), Condvar::new()));
        let mut active = mtx.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= limit {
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
            cv.notify_one();
        }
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
    let flags = if hdd_mode() { hdd_open_flags() } else { 0 };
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
    // SAFETY: the title passes a NUL-terminated path.
    let name = unsafe {
        let len = (0..).take_while(|&i| *path.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(path, len))
    };
    if handle as isize == -1 {
        let error = std::io::Error::last_os_error();
        tracing::warn!(path = name, %error, "dstorage: opening a file failed");
        return from_win32(&error);
    }
    tracing::debug!(path = name, iid = iid_text(iid), "dstorage: file opened");
    let host_path = super::files::host_path_for_wide(path);
    let overlapped = (hdd_mode() && hdd_overlapped_qd() > 0 && !host_path.is_empty())
        .then(|| {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1 | 2 | 4)
                .custom_flags(FILE_FLAG_OVERLAPPED | flags)
                .open(&host_path)
                .ok()
        })
        .flatten();
    // SAFETY: a handle we just opened and nobody else owns.
    let file = unsafe { std::fs::File::from_raw_handle(handle) };
    let id = store::FileId::of(&name, &file);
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
            overlapped,
            host_path,
            id,
            trace_path_id,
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
    overlapped: Option<std::fs::File>,
    host_path: String,
    /// What the decoded-result store knows it by (`None`: its size and
    /// time could not be read; nothing of it is stored).
    id: Option<store::FileId>,
    trace_path_id: u32,
}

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
    state: Mutex<MergedState>,
    ready: Condvar,
}

impl MergedRead {
    fn copy_slice(&self, full: &[u8], req_offset: u64, out: &mut [u8]) -> Option<Result<(), HRESULT>> {
        let rel = usize::try_from(req_offset.checked_sub(self.offset)?).ok()?;
        let end = rel.checked_add(out.len())?;
        let src = full.get(rel..end)?;
        out.copy_from_slice(src);
        Some(Ok(()))
    }

    fn read_slice(&self, file: &File, req_offset: u64, out: &mut [u8], urgent: bool) -> Result<(), HRESULT> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            match &*guard {
                MergedState::Pending => {
                    *guard = MergedState::Reading;
                    drop(guard);
                    let mut buf = vec![0u8; self.length as usize];
                    let res = read_raw_range(file, self.offset, &mut buf, urgent).map(|()| buf);
                    let slice_res = match &res {
                        Ok(full) => self.copy_slice(full, req_offset, out),
                        Err(_) => None,
                    };
                    let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
                    *g = MergedState::Ready(res);
                    self.ready.notify_all();
                    drop(g);
                    return match slice_res {
                        Some(r) => r,
                        None => read_raw_range(file, req_offset, out, urgent),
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
                        None => read_raw_range(file, req_offset, out, urgent),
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
const COST: [u64; 3] = [100, 10, 1];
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
    clock: [u64; 3],
    now: u64,
    lane_now: [u64; 3],
    hdd_urgent_streak: u8,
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
    reads: VecDeque<(u64, Request, Stamp, Option<Destination>, Option<Arc<MergedRead>>)>,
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

/// The scheduler, with its workers started on first use; `None` if not
/// even one worker could start.
fn scheduler() -> Option<&'static Scheduler> {
    static SCHEDULER: OnceLock<Option<Scheduler>> = OnceLock::new();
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
                    staging: staging_override().unwrap_or_else(|| if hdd_mode() { 64 << 20 } else { STAGING }),
                    starved: false,
                    blocked: None,
                    clock: [0; 3],
                    now: 0,
                    lane_now: [0; 3],
                    hdd_urgent_streak: 0,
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
        tracing::debug!(workers = started, "dstorage: workers");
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
    if hdd_mode()
        && let Some(gd) = super::files::game_dir()
    {
        super::files::warm_archive_sequential(&gd.join("shaders.rpf"));
    }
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
        let result = execute(&job.request, job.into.as_ref(), job.merged.as_deref());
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

fn lane_has_urgent_read(lane: &Lane) -> bool {
    lane.class == 2 || matches!(lane.reads.front(), Some((_, _, _, Some(Destination::Buffer(_)), _)))
}

fn pick_lane_id(
    lanes: &HashMap<u64, Lane>,
    clock: &[u64; 3],
    hdd: bool,
    streak: &mut u8,
) -> Option<u64> {
    let busy = || lanes.iter().filter(|(_, l)| !l.reads.is_empty());
    if hdd && *streak < HDD_URGENT_STREAK_MAX {
        if let Some((_, _, id)) = busy()
            .filter(|(_, l)| lane_has_urgent_read(l))
            .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.0, id)))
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
        .filter_map(|(&id, l)| Some((l.clock, l.reads.front()?.0, id)))
        .min()?;
    Some(id)
}

/// Sorts contiguous non-overlapping file-read spans within each status barrier by `(source, offset)`,
/// then links consecutive runs on the same file within `gap_bytes` (capped at `HDD_MERGE_MAX_SPAN`)
/// via a shared [`MergedRead`].
fn sort_and_merge_hdd_batches(commands: &mut [Command], gap_bytes: u64) {
    let mut start = 0;
    while start < commands.len() {
        while start < commands.len() && matches!(commands[start], Command::Status(_)) {
            start += 1;
        }
        let mut end = start;
        while end < commands.len() && matches!(commands[end], Command::Read(..)) {
            end += 1;
        }
        let span = &mut commands[start..end];
        let mut sorted = false;
        if span.len() > 1 {
            let mut ranges = Vec::with_capacity(span.len());
            let mut sortable = true;
            for cmd in span.iter() {
                let Command::Read(req, _, _) = cmd else {
                    sortable = false;
                    break;
                };
                if req.options & MEMORY_SOURCE != 0 {
                    sortable = false;
                    break;
                }
                let Some((addr, len)) = req.address_destination() else {
                    sortable = false;
                    break;
                };
                let Some(stop) = addr.checked_add(len) else {
                    sortable = false;
                    break;
                };
                ranges.push((addr, stop));
            }
            if sortable {
                ranges.sort_unstable_by_key(|r| r.0);
                if ranges.windows(2).all(|w| w[0].1 <= w[1].0) {
                    span.sort_by_key(|cmd| match cmd {
                        Command::Read(req, _, _) => (req.source as usize, req.offset),
                        Command::Status(_) => (usize::MAX, u64::MAX),
                    });
                    sorted = true;
                }
            }
        }
        if sorted && gap_bytes > 0 && span.len() > 1 {
            let mut i = 0;
            while i < span.len() {
                let Command::Read(first_req, _, _) = &span[i] else {
                    i += 1;
                    continue;
                };
                if (first_req.options & MEMORY_SOURCE != 0)
                    || first_req.source.is_null()
                    || first_req.source_size == 0
                {
                    i += 1;
                    continue;
                }
                let source = first_req.source as usize;
                let run_start = first_req.offset;
                let mut run_end = run_start.saturating_add(u64::from(first_req.source_size));
                let mut j = i + 1;
                while j < span.len() {
                    let Command::Read(next_req, _, _) = &span[j] else {
                        break;
                    };
                    if (next_req.options & MEMORY_SOURCE != 0)
                        || next_req.source as usize != source
                        || next_req.source_size == 0
                    {
                        break;
                    }
                    let next_end = next_req.offset.saturating_add(u64::from(next_req.source_size));
                    if next_req.offset > run_end.saturating_add(gap_bytes) {
                        break;
                    }
                    let cand_end = run_end.max(next_end);
                    if cand_end.saturating_sub(run_start) > HDD_MERGE_MAX_SPAN {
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
                            state: Mutex::new(MergedState::Pending),
                            ready: Condvar::new(),
                        });
                        for cmd in &mut span[i..j] {
                            if let Command::Read(_, _, merged) = cmd {
                                *merged = Some(Arc::clone(&shared));
                            }
                        }
                    }
                }
                i = j;
            }
        }
        start = end;
    }
}

impl Lanes {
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
                .is_some_and(|(seq, ..)| *seq == blocked.seq);
            if !still_front {
                self.blocked = None;
            }
        }

        let clock = self.clock;
        let staged = self.staged;
        let staging = self.staging;
        let fits = |bytes: u64| staged == 0 || staged.saturating_add(bytes) <= staging;

        let mut next_streak = self.hdd_urgent_streak;
        let winner_id = pick_lane_id(&self.lanes, &clock, hdd_mode(), &mut next_streak)?;
        let &(winner_seq, ref winner_req, ..) = self.lanes.get(&winner_id)?.reads.front()?;
        let winner_staging = staging_bytes(winner_req);

        let id = if fits(winner_staging) {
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
                .filter_map(|(&id, l)| {
                    let (seq, req, ..) = l.reads.front()?;
                    fits(staging_bytes(req)).then_some(((clock[l.class], l.class, l.clock, *seq), id))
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
            if hdd_mode() && self.lanes.get(&bypass_id).is_some_and(lane_has_urgent_read) {
                self.hdd_urgent_streak = self.hdd_urgent_streak.saturating_add(1);
            } else {
                self.hdd_urgent_streak = 0;
            }
            bypass_id
        };
        let lane = self.lanes.get_mut(&id)?;
        let class = lane.class;
        let (seq, request, queued, into, merged) = lane.reads.pop_front()?;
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
        })
    }

    fn release_staging(&mut self, job: &mut Job) {
        self.staged -= std::mem::take(&mut job.staging);
    }

    fn finish(&mut self, job: &Job, result: Result<(), HRESULT>) {
        self.staged -= job.staging;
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
        let mut unsubmitted = std::mem::take(&mut lane.unsubmitted);
        if hdd_mode() {
            sort_and_merge_hdd_batches(&mut unsubmitted, hdd_merge_gap_bytes());
        }
        let now = Stamp::now();
        for command in unsubmitted {
            let seq = self.next_seq;
            self.next_seq += 1;
            match command {
                Command::Read(request, into, merged) => lane.reads.push_back((seq, request, now, into, merged)),
                Command::Status(mut status) => {
                    status.submitted = now;
                    lane.statuses.push_back((seq, status));
                }
            }
        }
        lane.flush();
        stats::depth(self.lanes.values().map(|l| l.reads.len()).sum());
    }
}

impl Lane {
    fn new(priority: i8, capacity: u16) -> Lane {
        Lane {
            class: priority.clamp(-1, 1).wrapping_add(1) as usize,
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
            let waiting = self.reads.front().map(|r| r.0);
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

/// Ends a queue: what was not started is dropped, and this waits for the
/// reads already running (they write title memory).
fn close_lane(id: u64) {
    let Some(scheduler) = scheduler() else {
        return;
    };
    let mut lanes = scheduler.lock();
    let Lanes { lanes: queues, destinations, .. } = &mut *lanes;
    let Some(lane) = queues.get_mut(&id) else {
        return;
    };
    lane.closed = true;
    for command in lane.unsubmitted.drain(..) {
        if let Command::Read(r, _, _) = command { destinations.remove(r.address_destination()); }
    }
    for (_, r, ..) in lane.reads.drain(..) { destinations.remove(r.address_destination()); }
    lane.statuses.clear(); // releases their arrays
    while lanes.lanes.get(&id).is_some_and(|l| !l.running.is_empty()) {
        lanes = scheduler
            .finished
            .wait(lanes)
            .unwrap_or_else(|e| e.into_inner());
    }
    lanes.lanes.remove(&id);
    scheduler.finished.notify_all();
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
        return;
    };
    let mut lanes = scheduler.lock();
    loop {
        let Some(lane) = lanes.lanes.get(&id).filter(|l| !l.closed) else {
            return; // closed: dropped (a status releases its array)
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
        "dstorage: request failed: {why}"
    );
    hr
}

/// Reads, inflates and/or unpacks, and writes one request; how it was
/// served.
fn execute(request: &Request, into: Option<&Destination>, merged: Option<&MergedRead>) -> Result<Served, HRESULT> {
    if !super::io_trace::enabled() {
        return execute_inner(request, into, merged);
    }
    let t0 = std::time::Instant::now();
    let res = execute_inner(request, into, merged);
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

fn execute_inner(request: &Request, into: Option<&Destination>, merged: Option<&MergedRead>) -> Result<Served, HRESULT> {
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
    let urgent = matches!(into, Some(Destination::Buffer(_)));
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
            read_into(request, &mut data, merged, urgent).map_err(|hr| fail(hr, "reading the plain source"))?;
            Some(data)
        } else { None };
        let kept = match (&wanted, &bytes) {
            (Some(w), Some(data)) => stats::timed(Phase::Store, || w.keep(data)),
            _ => None,
        };
        let write_result = stats::timed(Phase::Write, || {
            into_destination(request, into, size, |out| {
                if let Some(data) = &bytes { out.copy_from_slice(data); }
                else { read_into(request, out, None, urgent)?; }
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
    let wanted = store::wanted(request, file_id(request));
    if store::stores_raw_source(request) {
        let stored = wanted.as_ref().and_then(|w| stats::timed(Phase::Store, || w.get()));
        if let (Some(wanted), Some(stored)) = (&wanted, stored) {
            let bytes = stored.bytes();
            if store::check() {
                let raw = read_source(request, None, false).ok();
                wanted.checked(request, bytes, raw.as_deref());
            }
            stats::timed(Phase::Write, || {
                into_destination(request, into, size, |out| unpack(request, 0, None, bytes, out))
            })?;
            return Ok(Served::Stored);
        }
        let source = read_source(request, merged, urgent).map_err(|hr| fail(hr, "reading the source"))?;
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
            let n = unpacked_source(request, bc, None, false)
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
    let source = unpacked_source(request, bc, merged, urgent)?;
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
    urgent: bool,
) -> Result<Cow<'static, [u8]>, HRESULT> {
    let source = read_source(request, merged, urgent).map_err(|hr| fail(request, hr, "reading the source"))?;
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

/// The tables larp ships with.
fn load_bcpack_tables() -> Result<Tables, String> {
    Tables::builtin().map_err(|e| format!("the built-in BCPack tables: {e}"))
}

/// A compressed request's source: borrowed from memory, or read from the
/// file.
fn read_source(
    request: &Request,
    merged: Option<&MergedRead>,
    urgent: bool,
) -> Result<Cow<'static, [u8]>, HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: read the source");
    let size = request.source_size as usize;
    if request.options & MEMORY_SOURCE != 0 {
        // SAFETY: the title's source holds `size` bytes until completion.
        let bytes = unsafe { std::slice::from_raw_parts(request.source.cast(), size) };
        return Ok(Cow::Borrowed(bytes));
    }
    let mut bytes = vec![0; size];
    read_into(request, &mut bytes, merged, urgent)?;
    Ok(Cow::Owned(bytes))
}

/// Fills `out` (the source size) from the request's file or memory.
fn read_into(
    request: &Request,
    out: &mut [u8],
    merged: Option<&MergedRead>,
    urgent: bool,
) -> Result<(), HRESULT> {
    let _zone = mivc_tracy::zone!("dstorage: read");
    stats::timed(Phase::Read, || read_from(request, out, merged, urgent))
}

fn read_raw_range(file: &File, offset: u64, out: &mut [u8], urgent: bool) -> Result<(), HRESULT> {
    let res = if hdd_mode()
        && hdd_overlapped_qd() > 0
        && let Some(ov_file) = file.overlapped.as_ref()
    {
        ncq_read(ov_file.as_raw_handle() as usize, offset, out, urgent)
    } else {
        let _hdd_permit = HddIoPermit::acquire();
        let mut done = 0;
        loop {
            if done == out.len() {
                break Ok(());
            }
            match file.file.seek_read(&mut out[done..], offset + done as u64) {
                Ok(0) => break Err(END_OF_FILE),
                Ok(n) => done += n,
                Err(error) => break Err(from_win32(&error)),
            }
        }
    };
    if res.is_ok() {
        prefetch::record_disk_read(&file.host_path, offset, out.len().min(u32::MAX as usize) as u32);
    }
    res
}

fn read_from(
    request: &Request,
    out: &mut [u8],
    merged: Option<&MergedRead>,
    urgent: bool,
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
        return batch.read_slice(file, request.offset, out, urgent);
    }
    read_raw_range(file, request.offset, out, urgent)
}

type NcqReply = Arc<(Mutex<Option<Result<Vec<u8>, HRESULT>>>, Condvar)>;

struct NcqJob {
    file_handle: usize,
    offset: u64,
    len: u32,
    urgent: bool,
    reply: NcqReply,
}

fn sort_ncq_backlog(backlog: &mut [NcqJob]) {
    backlog.sort_unstable_by(|a, b| {
        a.urgent
            .cmp(&b.urgent)
            .then_with(|| (b.file_handle, b.offset).cmp(&(a.file_handle, a.offset)))
    });
}

struct NcqDispatcher {
    wake_event: usize,
    pending: Arc<Mutex<Vec<NcqJob>>>,
}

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

        // 3. Keep backlog ordered so `.pop()` issues urgent reads first,
        //    and ascending `(file_handle, offset)` within each priority tier.
        if !backlog.is_empty() {
            sort_ncq_backlog(&mut backlog);
        }

        // 4. Issue up to `effective_qd` overlapped reads concurrently for HDD NCQ.
        while in_flight.len() < effective_qd {
            let Some(job) = backlog.pop() else {
                break;
            };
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
            let mut slot = Box::new(InFlightSlot {
                file_handle: job.file_handle,
                event: ev,
                ov,
                buf: vec![0u8; job.len as usize],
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
        let need_wait = backlog.is_empty() || in_flight.len() >= effective_qd;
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

fn ncq_read(raw_handle: usize, offset: u64, out: &mut [u8], urgent: bool) -> Result<(), HRESULT> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::Threading::SetEvent;
    let Some(disp) = ncq_dispatcher() else {
        return Err(E_OUTOFMEMORY);
    };
    let _active = NcqActiveGuard::new();
    let mut done = 0usize;
    while done < out.len() {
        let want = (out.len() - done).min(i32::MAX as usize) as u32;
        let reply: NcqReply = Arc::new((Mutex::new(None), Condvar::new()));
        {
            let mut q = disp.pending.lock().unwrap_or_else(|e| e.into_inner());
            q.push(NcqJob {
                file_handle: raw_handle,
                offset: offset + done as u64,
                len: want,
                urgent,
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
            let out = unsafe { std::slice::from_raw_parts_mut(request.destination.cast::<u8>(), len) };
            return fill(out).map(drop);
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
    use super::*;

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
        let mut cmds = vec![
            Command::Read(req(300, 0, src_b), Some(Destination::Title), None),
            Command::Read(req(200, 16, src_a), Some(Destination::Title), None),
            Command::Read(req(100, 32, src_a), Some(Destination::Title), None),
            Command::Status(Status { array: status_array, index: 0, submitted: Stamp::now() }),
            Command::Read(req(900, 48, src_a), Some(Destination::Title), None),
            Command::Read(req(400, 64, src_a), Some(Destination::Title), None),
        ];
        sort_and_merge_hdd_batches(&mut cmds, 256 << 10);
        let offsets: Vec<Option<u64>> = cmds
            .iter()
            .map(|c| match c {
                Command::Read(r, _, _) => Some(r.offset),
                Command::Status(_) => None,
            })
            .collect();
        assert_eq!(offsets, [Some(100), Some(200), Some(300), None, Some(400), Some(900)]);

        let mut overlap = vec![
            Command::Read(req(500, 0, src_a), Some(Destination::Title), None),
            Command::Read(req(100, 8, src_a), Some(Destination::Title), None),
        ];
        sort_and_merge_hdd_batches(&mut overlap, 256 << 10);
        let overlap_offsets: Vec<u64> = overlap
            .iter()
            .filter_map(|c| match c {
                Command::Read(r, _, _) => Some(r.offset),
                _ => None,
            })
            .collect();
        assert_eq!(overlap_offsets, [500, 100]);
    }

    #[test]
    fn hdd_merge_boundaries_and_fallback_work() {
        let gap_limit = 256 << 10;
        let src_a = 0x1000usize as *const c_void;
        let src_b = 0x2000usize as *const c_void;
        let mut dst = vec![0u8; 4096];
        let base = dst.as_mut_ptr();
        let make_cmd = |off: u64, src_len: u32, dst_off: usize, src: *const c_void| {
            Command::Read(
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
                Some(Destination::Title),
                None,
            )
        };

        // (a) Exact gap == 256 KiB merges, (b) overlapping source offsets merge,
        // (c) gap > 256 KiB splits, (d) span > 8 MiB splits.
        let mut cmds = vec![
            make_cmd(0, 64, 0, src_a),
            // Exact boundary: 64 + 256 KiB
            make_cmd(64 + gap_limit, 64, 32, src_a),
            // Source overlap with previous range
            make_cmd(64 + gap_limit + 32, 128, 64, src_a),
            // Exceeds 256 KiB gap -> new run
            make_cmd(64 + gap_limit + 160 + gap_limit + 1, 64, 96, src_a),
            // Exceeds 8 MiB max span when combined with previous (starts at ~1 MiB, ends past 9 MiB)
            make_cmd(10 << 20, 4 << 20, 128, src_b),
            make_cmd((14 << 20) + 1024, (4 << 20) + 1024, 160, src_b),
        ];
        sort_and_merge_hdd_batches(&mut cmds, gap_limit);

        let merged_ptr = |i: usize| match &cmds[i] {
            Command::Read(_, _, Some(m)) => Some((Arc::as_ptr(m) as usize, m.offset, m.length)),
            _ => None,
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
            overlapped: None,
            host_path: String::new(),
            id: None,
            trace_path_id: 0,
        };
        let batch = MergedRead {
            source: 0x1234,
            offset: 0,
            length: 220, // extends past 160-byte EOF
            state: Mutex::new(MergedState::Pending),
            ready: Condvar::new(),
        };
        let mut bad_out = [0u8; 80];
        let mut good_out = [0u8; 64];
        // Second member hits EOF -> fails with END_OF_FILE
        assert_eq!(batch.read_slice(&file, 140, &mut bad_out, false), Err(END_OF_FILE));
        // Valid sibling [16..80) still succeeds via fallback individual read
        batch.read_slice(&file, 16, &mut good_out, true).expect("valid sibling falls back cleanly");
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
        bg.reads.push_back((1, req, Stamp::now(), Some(Destination::Title), None));
        urgent.reads.push_back((2, req, Stamp::now(), Some(Destination::Title), None));
        lanes.insert(10, bg);
        lanes.insert(20, urgent);
        let mut clock = [0u64; 3];
        clock[2] = 1_000_000;
        let mut streak = 0;
        for expected_streak in 1..=HDD_URGENT_STREAK_MAX {
            assert_eq!(pick_lane_id(&lanes, &clock, true, &mut streak), Some(20));
            assert_eq!(streak, expected_streak);
        }
        assert_eq!(pick_lane_id(&lanes, &clock, true, &mut streak), Some(10));
        assert_eq!(streak, 0);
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
            clock: [0; 3],
            now: 0,
            lane_now: [0; 3],
            hdd_urgent_streak: 0,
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
    fn ncq_backlog_pops_urgent_jobs_first_and_orders_offsets_ascending() {
        let reply = || Arc::new((Mutex::new(None), Condvar::new()));
        let mut backlog = vec![
            NcqJob { file_handle: 1, offset: 500, len: 16, urgent: false, reply: reply() },
            NcqJob { file_handle: 2, offset: 200, len: 16, urgent: true, reply: reply() },
            NcqJob { file_handle: 1, offset: 100, len: 16, urgent: false, reply: reply() },
            NcqJob { file_handle: 1, offset: 900, len: 16, urgent: true, reply: reply() },
            NcqJob { file_handle: 1, offset: 300, len: 16, urgent: true, reply: reply() },
        ];
        sort_ncq_backlog(&mut backlog);
        let mut popped = Vec::new();
        while let Some(job) = backlog.pop() {
            popped.push((job.urgent, job.file_handle, job.offset));
        }
        assert_eq!(
            popped,
            [
                (true, 1, 300),
                (true, 1, 900),
                (true, 2, 200),
                (false, 1, 100),
                (false, 1, 500),
            ]
        );
    }
}
