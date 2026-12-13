//! Idle boot/menu RAM prefetcher and load-range recorder for HDD mode.
//!
//! Records file ranges read from disk (outside the SSD store) before 3D world
//! entry, coalesces and sorts them into `<cache>\load-prefetch.bin`, and warms
//! Windows Standby RAM sequentially during the idle boot/menu window on the
//! next run without growing process private RAM or SSD usage.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

const PREFETCH_MAGIC: &[u8; 8] = b"MIVCPREF";
const PREFETCH_VERSION: u32 = 1;
const COALESCE_GAP: u64 = 256 << 10;
const COALESCE_MAX_SPAN: u64 = 8 << 20;
const EXTRA_RAM_MARGIN_BYTES: u64 = 512 << 20;
const DEFAULT_RAM_FLOOR_MB: u64 = 768;

static CACHE_ROOT: OnceLock<PathBuf> = OnceLock::new();
static ENTERED_3D: AtomicBool = AtomicBool::new(false);
static RECORDED: Mutex<Vec<(String, u64, u32)>> = Mutex::new(Vec::new());
static STARTED: OnceLock<Instant> = OnceLock::new();
static LOAD_READ_BYTES: AtomicU64 = AtomicU64::new(0);

/// The time from the runtime's start to the world's first frame, with the
/// DirectStorage bytes read from disk on the way, to compare loads with the
/// HDD sequential order and the HDD layout on and off.
fn log_load_time() {
    let Some(t0) = STARTED.get() else {
        return;
    };
    tracing::info!(
        ms = t0.elapsed().as_millis() as u64,
        hdd = super::hdd_mode(),
        layout = super::layout::active(),
        read_mb = LOAD_READ_BYTES.load(Ordering::Relaxed) >> 20,
        "load: world entered"
    );
    if let Some(root) = CACHE_ROOT.get() {
        append_load_time(
            &root.join(LOAD_TIMES),
            t0.elapsed().as_millis() as u64,
            super::hdd_mode(),
            super::layout::active(),
            LOAD_READ_BYTES.load(Ordering::Relaxed) >> 20,
        );
    }
}

/// `<cache>/load-times.txt`: one line per load, the last 50, for the launcher.
const LOAD_TIMES: &str = "load-times.txt";
const LOAD_TIMES_KEPT: usize = 50;

fn append_load_time(path: &Path, ms: u64, hdd: bool, layout: bool, read_mb: u64) {
    let when = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let old = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines: Vec<&str> = old.lines().filter(|l| !l.trim().is_empty()).collect();
    let line = format!("{when} ms={ms} hdd={} layout={} read_mb={read_mb}", u8::from(hdd), u8::from(layout));
    lines.push(&line);
    let skip = lines.len().saturating_sub(LOAD_TIMES_KEPT);
    let text: String = lines[skip..].iter().map(|l| format!("{l}\n")).collect();
    let _ = std::fs::write(path, text);
}

pub(crate) fn enabled() -> bool {
    if !super::hdd_mode() {
        return false;
    }
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let raw = mivc_core::env("MIVC_HDD_PREFETCH").ok();
        raw.as_deref()
            .map(str::trim)
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true"))
    })
}

#[inline]
pub(crate) fn record_disk_read(path: &str, offset: u64, length: u32) {
    if ENTERED_3D.load(Ordering::Relaxed) {
        return;
    }
    LOAD_READ_BYTES.fetch_add(u64::from(length), Ordering::Relaxed);
    if !super::hdd_mode() || length == 0 || path.is_empty() {
        return;
    }
    let lower = path.to_ascii_lowercase();
    if lower.ends_with("shaders.rpf") {
        return;
    }
    let mut guard = RECORDED.lock().unwrap_or_else(|e| e.into_inner());
    if guard.len() < 200_000 {
        guard.push((path.to_owned(), offset, length));
    }
}

/// Signals first 3D world entry and flushes `<cache>\load-prefetch.bin` asynchronously.
pub fn mark_3d_entered() {
    if ENTERED_3D.swap(true, Ordering::AcqRel) {
        return;
    }
    log_load_time();
    super::enter_play_phase();
    if !super::hdd_mode() {
        return;
    }
    let Some(cache_root) = CACHE_ROOT.get().cloned() else {
        return;
    };
    let raw = std::mem::take(&mut *RECORDED.lock().unwrap_or_else(|e| e.into_inner()));
    if raw.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("hdd-prefetch-save".into())
        .spawn(move || {
            let (paths, ranges) = coalesce_ranges(raw, COALESCE_GAP, COALESCE_MAX_SPAN);
            let out_path = cache_root.join("load-prefetch.bin");
            if let Err(error) = write_prefetch_file(&out_path, &paths, &ranges) {
                tracing::debug!(%error, "hdd prefetch: failed to write load-prefetch.bin");
            } else {
                tracing::debug!(
                    paths = paths.len(),
                    ranges = ranges.len(),
                    path = %out_path.display(),
                    "hdd prefetch: saved load-prefetch.bin"
                );
            }
        });
}

pub(crate) fn start(dstorage_dir: &Path) {
    let root = dstorage_dir.parent().unwrap_or(dstorage_dir).to_path_buf();
    let _ = STARTED.set(Instant::now());
    let _ = CACHE_ROOT.set(root.clone());
    mivc_gpu::on_3d_entry(mark_3d_entered);
    if !enabled() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("hdd prefetch".into())
        .spawn(move || run_prefetch(&root));
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RangeEntry {
    pub(super) path_idx: u32,
    pub(super) offset: u64,
    pub(super) length: u32,
}

fn coalesce_ranges(
    mut raw: Vec<(String, u64, u32)>,
    gap_max: u64,
    max_span: u64,
) -> (Vec<String>, Vec<RangeEntry>) {
    raw.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut path_ids: HashMap<String, u32> = HashMap::new();
    let mut paths: Vec<String> = Vec::new();
    let mut out: Vec<RangeEntry> = Vec::new();
    for (p, off, len) in raw {
        if len == 0 {
            continue;
        }
        let pid = if let Some(&id) = path_ids.get(&p) {
            id
        } else {
            let id = paths.len() as u32;
            paths.push(p.clone());
            path_ids.insert(p, id);
            id
        };
        let end = off.saturating_add(u64::from(len));
        if let Some(last) = out.last_mut()
            && last.path_idx == pid
        {
            let last_end = last.offset.saturating_add(u64::from(last.length));
            if off <= last_end.saturating_add(gap_max) {
                let merged_end = last_end.max(end);
                let merged_len = merged_end.saturating_sub(last.offset);
                if merged_len <= max_span {
                    last.length = merged_len as u32;
                    continue;
                }
            }
        }
        out.push(RangeEntry {
            path_idx: pid,
            offset: off,
            length: len,
        });
    }
    (paths, out)
}

fn encode_prefetch(paths: &[String], ranges: &[RangeEntry]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(20 + paths.len() * 48 + ranges.len() * 16);
    buf.extend_from_slice(PREFETCH_MAGIC);
    buf.extend_from_slice(&PREFETCH_VERSION.to_le_bytes());
    buf.extend_from_slice(&(paths.len() as u32).to_le_bytes());
    buf.extend_from_slice(&(ranges.len() as u32).to_le_bytes());
    for p in paths {
        let raw = p.as_bytes();
        let n = raw.len().min(u16::MAX as usize);
        buf.extend_from_slice(&(n as u16).to_le_bytes());
        buf.extend_from_slice(&raw[..n]);
    }
    for r in ranges {
        buf.extend_from_slice(&r.path_idx.to_le_bytes());
        buf.extend_from_slice(&r.offset.to_le_bytes());
        buf.extend_from_slice(&r.length.to_le_bytes());
    }
    buf
}

pub(super) fn decode_prefetch(data: &[u8]) -> Option<(Vec<String>, Vec<RangeEntry>)> {
    if data.len() < 20 || &data[..8] != PREFETCH_MAGIC {
        return None;
    }
    let ver = u32::from_le_bytes(data[8..12].try_into().ok()?);
    if ver != PREFETCH_VERSION {
        return None;
    }
    let num_paths = u32::from_le_bytes(data[12..16].try_into().ok()?) as usize;
    let num_ranges = u32::from_le_bytes(data[16..20].try_into().ok()?) as usize;
    let mut pos = 20usize;
    let mut paths = Vec::with_capacity(num_paths.min(4096));
    for _ in 0..num_paths {
        if pos + 2 > data.len() {
            return None;
        }
        let n = u16::from_le_bytes(data[pos..pos + 2].try_into().ok()?) as usize;
        pos += 2;
        if pos + n > data.len() {
            return None;
        }
        paths.push(String::from_utf8_lossy(&data[pos..pos + n]).into_owned());
        pos += n;
    }
    if pos + num_ranges.checked_mul(16)? > data.len() {
        return None;
    }
    let mut ranges = Vec::with_capacity(num_ranges.min(200_000));
    for _ in 0..num_ranges {
        let path_idx = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?);
        let offset = u64::from_le_bytes(data[pos + 4..pos + 12].try_into().ok()?);
        let length = u32::from_le_bytes(data[pos + 12..pos + 16].try_into().ok()?);
        pos += 16;
        if (path_idx as usize) < paths.len() && length > 0 {
            ranges.push(RangeEntry {
                path_idx,
                offset,
                length,
            });
        }
    }
    Some((paths, ranges))
}

pub(super) fn write_prefetch_file(path: &Path, paths: &[String], ranges: &[RangeEntry]) -> std::io::Result<()> {
    let tmp = path.with_extension("bin.tmp");
    let encoded = encode_prefetch(paths, ranges);
    let mut file = File::create(&tmp)?;
    file.write_all(&encoded)?;
    file.sync_data()?;
    drop(file);
    std::fs::rename(&tmp, path)
}

fn ram_floor_bytes() -> u64 {
    let mb = mivc_core::env("MIVC_HOST_RAM_FLOOR_MB")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_RAM_FLOOR_MB);
    mb.saturating_mul(1 << 20).saturating_add(EXTRA_RAM_MARGIN_BYTES)
}

fn has_ram_headroom(min_avail_bytes: u64) -> bool {
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `dwLength` initialized to exact struct size.
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        mem.ullAvailPhys >= min_avail_bytes
    } else {
        true
    }
}

fn run_prefetch(cache_root: &Path) {
    // SAFETY: keeps idle prefetcher below title & worker threads.
    unsafe {
        windows_sys::Win32::System::Threading::SetThreadPriority(
            windows_sys::Win32::System::Threading::GetCurrentThread(),
            windows_sys::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL,
        );
    }
    let t0 = Instant::now();
    if let Some(gd) = super::super::files::game_dir() {
        super::super::files::warm_archive_sequential(&gd.join("shaders.rpf"));
    }
    let ram_min = ram_floor_bytes();
    let in_path = cache_root.join("load-prefetch.bin");
    let Ok(bytes) = std::fs::read(&in_path) else {
        return;
    };
    let Some((paths, ranges)) = decode_prefetch(&bytes) else {
        return;
    };
    let mut scratch = vec![0u8; 2 << 20];
    let mut open_idx: Option<(u32, File)> = None;
    let (mut done_ranges, mut done_bytes) = (0usize, 0u64);

    for r in ranges {
        if ENTERED_3D.load(Ordering::Acquire) || !has_ram_headroom(ram_min) {
            break;
        }
        while super::hdd_io_active() || super::should_yield_background_io() {
            if ENTERED_3D.load(Ordering::Acquire) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if ENTERED_3D.load(Ordering::Acquire) {
            break;
        }
        let open_match = open_idx.as_ref().is_some_and(|(idx, _)| *idx == r.path_idx);
        if !open_match {
            let p = Path::new(&paths[r.path_idx as usize]);
            open_idx = OpenOptions::new()
                .read(true)
                .share_mode(1 | 2 | 4)
                .open(p)
                .ok()
                .map(|f| {
                    // Low I/O priority: the title's own reads go first.
                    super::lower_io_priority(&f);
                    (r.path_idx, f)
                });
        }
        let Some((_, file)) = &open_idx else {
            continue;
        };
        let mut off = r.offset;
        let mut left = r.length as usize;
        let _permit = super::HddIoPermit::acquire();
        while left > 0 {
            let want = left.min(scratch.len());
            use std::os::windows::fs::FileExt;
            match file.seek_read(&mut scratch[..want], off) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    off += n as u64;
                    left -= n;
                    done_bytes += n as u64;
                }
            }
        }
        done_ranges += 1;
    }
    tracing::info!(
        ranges = done_ranges,
        mb = done_bytes >> 20,
        ms = t0.elapsed().as_millis() as u64,
        "hdd prefetch: done"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesce_and_roundtrip_prefetch_file() {
        let dir = std::env::temp_dir().join(format!("mivc-prefetch-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let raw = vec![
            (r"F:\game\b.rpf".to_owned(), 4096, 4096),
            // Gap 100 KiB <= 256 KiB -> merges with first range on a.rpf
            (r"F:\game\a.rpf".to_owned(), 1024 + (110 << 10), 8192),
            (r"F:\game\a.rpf".to_owned(), 1024, 4096),
            // Gap > 256 KiB -> stays separate
            (r"F:\game\a.rpf".to_owned(), 10 << 20, 4096),
        ];
        let (paths, ranges) = coalesce_ranges(raw, 256 << 10, 8 << 20);
        assert_eq!(paths, vec![r"F:\game\a.rpf", r"F:\game\b.rpf"]);
        assert_eq!(ranges.len(), 3);
        assert_eq!(ranges[0].offset, 1024);
        assert_eq!(ranges[0].length, (110 << 10) + 8192);
        assert_eq!(ranges[1].offset, 10 << 20);
        assert_eq!(ranges[2].path_idx, 1);

        let file = dir.join("load-prefetch.bin");
        write_prefetch_file(&file, &paths, &ranges).unwrap();
        let (dpaths, dranges) = decode_prefetch(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(dpaths, paths);
        assert_eq!(dranges, ranges);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
