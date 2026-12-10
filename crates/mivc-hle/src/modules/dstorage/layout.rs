//! The HDD optimized layout (`MiamiViceRuntime hdd-layout`).
//!
//! The ranges the title read from disk before the world's first frame, as
//! the last run in HDD mode recorded them (`<cache>/load-prefetch.bin`),
//! copied one after another into `<cache>/hdd-layout/layout.bin`. A load then
//! reads one file front to back instead of seeking between the archives.
//!
//! The game's files are never written: undo deletes the folder. Each range
//! keeps a BLAKE3 hash for the check, each source file its size and write
//! time; the ranges of a source that changed are read from the archive
//! again. A build that stops resumes from its last checkpoint (every 64 MB).

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

/// The layout's folder in the cache.
pub const DIR_NAME: &str = "hdd-layout";
/// Free space a build leaves on the cache drive (the texture store's floor).
pub const FREE_FLOOR_BYTES: u64 = 6 << 30;

const INDEX_MAGIC: &[u8; 8] = b"MIVCLAYT";
const PROGRESS_MAGIC: &[u8; 8] = b"MIVCLAYP";
const VERSION: u32 = 1;
const DATA: &str = "layout.bin";
const PART: &str = "layout.part";
const INDEX: &str = "layout.idx";
const PROGRESS: &str = "layout.progress";
const STATUS: &str = "status.txt";
const RECORDING: &str = "load-prefetch.bin";
const CHECKPOINT_BYTES: u64 = 64 << 20;
const REPORT_EVERY: Duration = Duration::from_millis(500);
const SHARE_READ: u32 = 1;
const SHARE_ALL: u32 = 1 | 2 | 4;

/// What `hdd-layout` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Space needed and free, nothing written but the status.
    Plan,
    /// Build, or resume a build that stopped.
    Build,
    /// Check every range's hash against the layout and the game files.
    Verify,
    /// Delete the layout.
    Undo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    path: String,
    size: u64,
    time: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Piece {
    source: u32,
    offset: u64,
    length: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    piece: Piece,
    at: u64,
    hash: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
struct Index {
    recording: [u8; 32],
    data_len: u64,
    sources: Vec<Source>,
    entries: Vec<Entry>,
}

struct Plan {
    recording: [u8; 32],
    sources: Vec<Source>,
    pieces: Vec<Piece>,
    total: u64,
}

fn mb(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

/// Runs `action` on the layout in `cache`; `report` gets the progress lines.
/// Returns the line that sums up the result.
pub fn run(cache: &Path, action: Action, report: &mut dyn FnMut(String)) -> Result<String, String> {
    let dir = cache.join(DIR_NAME);
    let res = match action {
        Action::Plan => plan_report(cache, &dir),
        Action::Build => build(cache, &dir, FREE_FLOOR_BYTES, report),
        Action::Verify => verify(&dir, report),
        Action::Undo => undo(&dir),
    };
    if let Err(why) = &res
        && action != Action::Undo
    {
        update_status(&dir, &[("state", "failed".into()), ("note", why.clone())]);
    }
    res
}

fn plan(cache: &Path) -> Result<Plan, String> {
    let bytes = std::fs::read(cache.join(RECORDING))
        .map_err(|_| "no load is recorded yet: play once to the world with the HDD Sequential I/O Reader on".to_owned())?;
    let (paths, ranges) = super::prefetch::decode_prefetch(&bytes)
        .ok_or_else(|| "the recorded load (load-prefetch.bin) could not be read".to_owned())?;
    let recording = *blake3::hash(&bytes).as_bytes();
    let mut ids: Vec<Option<u32>> = vec![None; paths.len()];
    let mut sources = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        if let Ok(m) = std::fs::metadata(p)
            && m.is_file()
        {
            ids[i] = Some(sources.len() as u32);
            sources.push(Source {
                path: p.clone(),
                size: m.file_size(),
                time: m.last_write_time(),
            });
        }
    }
    let mut pieces = Vec::new();
    let mut total = 0u64;
    for r in ranges {
        let Some(source) = ids.get(r.path_idx as usize).copied().flatten() else {
            continue;
        };
        let size = sources[source as usize].size;
        if r.length == 0 || r.offset >= size {
            continue;
        }
        let length = u64::from(r.length).min(size - r.offset) as u32;
        total += u64::from(length);
        pieces.push(Piece {
            source,
            offset: r.offset,
            length,
        });
    }
    if pieces.is_empty() {
        return Err("the recorded load has no ranges from files that still exist".into());
    }
    Ok(Plan {
        recording,
        sources,
        pieces,
        total,
    })
}

fn plan_report(cache: &Path, dir: &Path) -> Result<String, String> {
    let plan = plan(cache)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    let index = read_index(dir);
    let built = index.as_ref().is_some_and(|i| i.recording == plan.recording);
    let written = if built { plan.total } else { resumable_bytes(dir, &plan) };
    let needed = plan.total.saturating_sub(written);
    // A build removes an older layout first.
    let reclaim = index.as_ref().filter(|_| !built).map_or(0, |i| i.data_len);
    let free = free_bytes(dir).unwrap_or(0);
    let fits = free.saturating_add(reclaim) >= needed.saturating_add(FREE_FLOOR_BYTES);
    let state = if built {
        "built"
    } else if index.is_some() {
        "outdated"
    } else if written > 0 {
        "partial"
    } else {
        "planned"
    };
    let note = match state {
        "built" => "the layout matches the last recorded load".to_owned(),
        "outdated" => "a newer load was recorded; build again to include it".to_owned(),
        _ if !fits => format!(
            "not enough space: {} MB more is needed and 6 GB stays free; {} MB is free",
            mb(needed),
            mb(free)
        ),
        "partial" => "a build stopped part way; Build resumes it".to_owned(),
        _ => "ready to build".to_owned(),
    };
    update_status(
        dir,
        &[
            ("state", state.into()),
            ("total_mb", mb(plan.total).to_string()),
            ("needed_mb", mb(needed).to_string()),
            ("built_mb", mb(written).to_string()),
            ("ranges", plan.pieces.len().to_string()),
            ("files", plan.sources.len().to_string()),
            ("note", note.clone()),
        ],
    );
    Ok(format!(
        "hdd layout plan: {} MB in {} ranges from {} files, {} MB still to write, {} MB free on the cache drive; {note}",
        mb(plan.total),
        plan.pieces.len(),
        plan.sources.len(),
        mb(needed),
        mb(free)
    ))
}

fn build(cache: &Path, dir: &Path, floor: u64, report: &mut dyn FnMut(String)) -> Result<String, String> {
    let plan = plan(cache)?;
    let io = |what: &str, e: std::io::Error| format!("{what}: {e}");
    std::fs::create_dir_all(dir).map_err(|e| io("creating the layout folder", e))?;
    // An older layout stops being used before its files change.
    remove_if_present(&dir.join(INDEX)).map_err(|e| io("removing the old index (close the game first)", e))?;
    remove_if_present(&dir.join(DATA)).map_err(|e| io("removing the old layout (close the game first)", e))?;

    let mut hashes = read_progress(dir, &plan.recording).unwrap_or_default();
    if hashes.len() > plan.pieces.len() {
        hashes.clear();
    }
    let mut done: u64 = plan.pieces[..hashes.len()].iter().map(|p| u64::from(p.length)).sum();
    let mut part = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(PART))
        .map_err(|e| io("opening the layout file", e))?;
    let part_len = part.metadata().map_err(|e| io("reading the layout file", e))?.len();
    if part_len < done {
        hashes.clear();
        done = 0;
    }
    part.set_len(done).map_err(|e| io("trimming the layout file", e))?;
    part.seek(SeekFrom::Start(done)).map_err(|e| io("seeking the layout file", e))?;

    let needed = plan.total - done;
    let free = free_bytes(dir).ok_or_else(|| "the cache drive's free space could not be read".to_owned())?;
    if free < needed.saturating_add(floor) {
        return Err(format!(
            "not enough space: the layout needs {} MB more and {} GB stays free; the cache drive has {} MB free",
            mb(needed),
            floor >> 30,
            mb(free)
        ));
    }
    let (ranges, files, total) = (plan.pieces.len(), plan.sources.len(), plan.total);
    let start = hashes.len();
    if start > 0 {
        report(format!("hdd layout: resuming at {} of {} MB", mb(done), mb(total)));
    }
    update_status(
        dir,
        &[
            ("state", "building".into()),
            ("total_mb", mb(total).to_string()),
            ("needed_mb", mb(needed).to_string()),
            ("built_mb", mb(done).to_string()),
            ("ranges", ranges.to_string()),
            ("files", files.to_string()),
            ("note", "building".into()),
        ],
    );

    let mut source: Option<(u32, File)> = None;
    let mut buf = Vec::new();
    let mut since_checkpoint = 0u64;
    let mut last_report = Instant::now();
    for piece in &plan.pieces[start..] {
        if source.as_ref().map(|(i, _)| *i) != Some(piece.source) {
            let s = &plan.sources[piece.source as usize];
            let f = OpenOptions::new()
                .read(true)
                .share_mode(SHARE_ALL)
                .open(&s.path)
                .map_err(|e| format!("opening {}: {e}", s.path))?;
            source = Some((piece.source, f));
        }
        let Some((_, file)) = source.as_ref() else {
            continue;
        };
        buf.resize(piece.length as usize, 0);
        read_exact_at(file, &mut buf, piece.offset).map_err(|e| {
            format!("reading {} at {}: {e}", plan.sources[piece.source as usize].path, piece.offset)
        })?;
        part.write_all(&buf).map_err(|e| io("writing the layout", e))?;
        hashes.push(*blake3::hash(&buf).as_bytes());
        done += u64::from(piece.length);
        since_checkpoint += u64::from(piece.length);
        if since_checkpoint >= CHECKPOINT_BYTES {
            part.sync_data().map_err(|e| io("flushing the layout", e))?;
            write_progress(dir, &plan.recording, &hashes).map_err(|e| io("saving the build checkpoint", e))?;
            since_checkpoint = 0;
        }
        if last_report.elapsed() >= REPORT_EVERY {
            report(format!("hdd layout: building {} of {} MB", mb(done), mb(total)));
            last_report = Instant::now();
        }
    }
    part.sync_data().map_err(|e| io("flushing the layout", e))?;
    drop(part);
    report(format!("hdd layout: building {} of {} MB", mb(done), mb(total)));

    let mut at = 0u64;
    let entries: Vec<Entry> = plan
        .pieces
        .iter()
        .zip(&hashes)
        .map(|(p, h)| {
            let e = Entry {
                piece: *p,
                at,
                hash: *h,
            };
            at += u64::from(p.length);
            e
        })
        .collect();
    std::fs::rename(dir.join(PART), dir.join(DATA)).map_err(|e| io("finishing the layout file", e))?;
    let index = Index {
        recording: plan.recording,
        data_len: done,
        sources: plan.sources,
        entries,
    };
    write_atomic(&dir.join(INDEX), &encode_index(&index)).map_err(|e| io("writing the index", e))?;
    let _ = remove_if_present(&dir.join(PROGRESS));
    update_status(
        dir,
        &[
            ("state", "built".into()),
            ("needed_mb", "0".into()),
            ("built_mb", mb(done).to_string()),
            ("note", "the layout matches the last recorded load".into()),
        ],
    );
    Ok(format!("hdd layout: built, {} MB in {ranges} ranges from {files} files", mb(done)))
}

fn verify(dir: &Path, report: &mut dyn FnMut(String)) -> Result<String, String> {
    let index = read_index(dir).ok_or_else(|| "no layout is built".to_owned())?;
    let data = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(dir.join(DATA))
        .map_err(|e| format!("opening the layout file: {e}"))?;
    let len = data.metadata().map_err(|e| format!("reading the layout file: {e}"))?.len();
    if len != index.data_len {
        drop(data);
        disable(dir);
        return Err(format!(
            "the layout file is {} MB and its index expects {} MB; the layout is off until it is built again",
            mb(len),
            mb(index.data_len)
        ));
    }
    let (mut bad, mut changed) = (0usize, 0usize);
    let mut buf = Vec::new();
    let mut source: Option<(u32, File)> = None;
    let mut done = 0u64;
    let mut last_report = Instant::now();
    for e in &index.entries {
        buf.resize(e.piece.length as usize, 0);
        if read_exact_at(&data, &mut buf, e.at).is_err() || *blake3::hash(&buf).as_bytes() != e.hash {
            bad += 1;
        }
        // The archive must still hold the same bytes.
        if source.as_ref().map(|(i, _)| *i) != Some(e.piece.source) {
            source = OpenOptions::new()
                .read(true)
                .share_mode(SHARE_ALL)
                .open(&index.sources[e.piece.source as usize].path)
                .ok()
                .map(|f| (e.piece.source, f));
        }
        let same = source.as_ref().is_some_and(|(_, f)| {
            read_exact_at(f, &mut buf, e.piece.offset).is_ok() && *blake3::hash(&buf).as_bytes() == e.hash
        });
        if !same {
            changed += 1;
        }
        done += u64::from(e.piece.length);
        if last_report.elapsed() >= REPORT_EVERY {
            report(format!("hdd layout: checking {} of {} MB", mb(done), mb(index.data_len)));
            last_report = Instant::now();
        }
    }
    report(format!("hdd layout: checking {} of {} MB", mb(done), mb(index.data_len)));
    drop(data);
    if bad + changed > 0 {
        disable(dir);
        return Err(format!(
            "{bad} ranges in the layout and {changed} in the game files no longer match; the layout is off until it is built again"
        ));
    }
    update_status(
        dir,
        &[("state", "checked".into()), ("note", format!("hash check passed for {} ranges", index.entries.len()))],
    );
    Ok(format!(
        "hdd layout: check passed, {} ranges, {} MB",
        index.entries.len(),
        mb(index.data_len)
    ))
}

fn undo(dir: &Path) -> Result<String, String> {
    if !dir.exists() {
        return Ok("hdd layout: nothing to remove".into());
    }
    let freed: u64 = std::fs::read_dir(dir)
        .map(|it| it.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0);
    std::fs::remove_dir_all(dir).map_err(|e| format!("removing {}: {e} (close the game first)", dir.display()))?;
    Ok(format!("hdd layout: removed, {} MB freed; the game files were not changed", mb(freed)))
}

/// Turns the layout off: without its index nothing reads it.
fn disable(dir: &Path) {
    let _ = remove_if_present(&dir.join(INDEX));
    update_status(dir, &[("state", "off".into())]);
}

fn resumable_bytes(dir: &Path, plan: &Plan) -> u64 {
    let Some(hashes) = read_progress(dir, &plan.recording) else {
        return 0;
    };
    if hashes.len() > plan.pieces.len() {
        return 0;
    }
    let done: u64 = plan.pieces[..hashes.len()].iter().map(|p| u64::from(p.length)).sum();
    let part = std::fs::metadata(dir.join(PART)).map_or(0, |m| m.len());
    if part >= done { done } else { 0 }
}

fn read_exact_at(file: &File, out: &mut [u8], offset: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < out.len() {
        match file.seek_read(&mut out[done..], offset + done as u64) {
            Ok(0) => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => done += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Free bytes on the volume holding `path` (which must exist).
pub fn free_bytes(path: &Path) -> Option<u64> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: a NUL-terminated path and a valid output; the totals are not asked for.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    let tmp = PathBuf::from(name);
    let mut f = File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_data()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

/// Sets `keys` in `status.txt` (`key=value` lines the launcher reads), keeping the others.
fn update_status(dir: &Path, keys: &[(&str, String)]) {
    let path = dir.join(STATUS);
    let mut lines: Vec<(String, String)> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    for (k, v) in keys {
        let v = v.replace(['\r', '\n'], " ");
        match lines.iter_mut().find(|(lk, _)| lk.as_str() == *k) {
            Some(slot) => slot.1 = v,
            None => lines.push(((*k).to_owned(), v)),
        }
    }
    let text: String = lines.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(path, text);
}

fn write_progress(dir: &Path, recording: &[u8; 32], hashes: &[[u8; 32]]) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(44 + hashes.len() * 32);
    out.extend_from_slice(PROGRESS_MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(recording);
    for h in hashes {
        out.extend_from_slice(h);
    }
    write_atomic(&dir.join(PROGRESS), &out)
}

fn read_progress(dir: &Path, recording: &[u8; 32]) -> Option<Vec<[u8; 32]>> {
    let b = std::fs::read(dir.join(PROGRESS)).ok()?;
    if b.len() < 44 || &b[..8] != PROGRESS_MAGIC || b[8..12] != VERSION.to_le_bytes() || b[12..44] != recording[..] {
        return None;
    }
    let rest = &b[44..];
    if rest.len() % 32 != 0 {
        return None;
    }
    Some(
        rest.chunks_exact(32)
            .map(|c| {
                let mut h = [0u8; 32];
                h.copy_from_slice(c);
                h
            })
            .collect(),
    )
}

fn encode_index(index: &Index) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(INDEX_MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&index.recording);
    out.extend_from_slice(&index.data_len.to_le_bytes());
    out.extend_from_slice(&(index.sources.len() as u32).to_le_bytes());
    for s in &index.sources {
        let b = s.path.as_bytes();
        let n = b.len().min(usize::from(u16::MAX));
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&b[..n]);
        out.extend_from_slice(&s.size.to_le_bytes());
        out.extend_from_slice(&s.time.to_le_bytes());
    }
    out.extend_from_slice(&(index.entries.len() as u32).to_le_bytes());
    for e in &index.entries {
        out.extend_from_slice(&e.piece.source.to_le_bytes());
        out.extend_from_slice(&e.piece.offset.to_le_bytes());
        out.extend_from_slice(&e.piece.length.to_le_bytes());
        out.extend_from_slice(&e.at.to_le_bytes());
        out.extend_from_slice(&e.hash);
    }
    out
}

struct Cursor<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u16(&mut self) -> Option<u16> {
        self.take(2)?.try_into().ok().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take(4)?.try_into().ok().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take(8)?.try_into().ok().map(u64::from_le_bytes)
    }
    fn hash(&mut self) -> Option<[u8; 32]> {
        self.take(32)?.try_into().ok()
    }
}

fn read_index(dir: &Path) -> Option<Index> {
    decode_index(&std::fs::read(dir.join(INDEX)).ok()?)
}

fn decode_index(b: &[u8]) -> Option<Index> {
    let mut c = Cursor { b, at: 0 };
    if c.take(8)? != INDEX_MAGIC || c.u32()? != VERSION {
        return None;
    }
    let recording = c.hash()?;
    let data_len = c.u64()?;
    let n = c.u32()? as usize;
    let mut sources = Vec::with_capacity(n.min(65_536));
    for _ in 0..n {
        let len = usize::from(c.u16()?);
        let path = String::from_utf8(c.take(len)?.to_vec()).ok()?;
        sources.push(Source {
            path,
            size: c.u64()?,
            time: c.u64()?,
        });
    }
    let n = c.u32()? as usize;
    let mut entries = Vec::with_capacity(n.min(1 << 20));
    for _ in 0..n {
        let piece = Piece {
            source: c.u32()?,
            offset: c.u64()?,
            length: c.u32()?,
        };
        let at = c.u64()?;
        let hash = c.hash()?;
        if piece.source as usize >= sources.len() || at.checked_add(u64::from(piece.length))? > data_len {
            return None;
        }
        entries.push(Entry { piece, at, hash });
    }
    (c.at == b.len()).then_some(Index {
        recording,
        data_len,
        sources,
        entries,
    })
}

/// The layout as a run reads it: its file and, per source path (lower
/// case), the ranges it holds sorted by offset: `(offset, length, at)`.
struct Loaded {
    data: File,
    by_path: HashMap<String, Vec<(u64, u32, u64)>>,
}

static LOADED: OnceLock<Option<Loaded>> = OnceLock::new();

/// Opens the layout for this run, if one is built and not turned off
/// (`MIVC_HDD_LAYOUT=0`).
pub(crate) fn open(cache: &Path) {
    let _ = LOADED.get_or_init(|| {
        if mivc_core::env("MIVC_HDD_LAYOUT").ok().is_some_and(|v| v.trim() == "0") {
            tracing::info!("hdd layout: off (MIVC_HDD_LAYOUT=0)");
            return None;
        }
        load(cache)
    });
}

/// Whether this run reads from a layout.
pub(crate) fn active() -> bool {
    matches!(LOADED.get(), Some(Some(_)))
}

/// Fills `out` with the bytes at `offset` of `path` from the layout, if one
/// range there holds all of them.
pub(crate) fn read(path: &str, offset: u64, out: &mut [u8]) -> bool {
    match LOADED.get() {
        Some(Some(l)) => read_from(l, path, offset, out),
        _ => false,
    }
}

fn source_unchanged(s: &Source) -> bool {
    std::fs::metadata(&s.path).is_ok_and(|m| m.file_size() == s.size && m.last_write_time() == s.time)
}

fn load(cache: &Path) -> Option<Loaded> {
    let dir = cache.join(DIR_NAME);
    let index = read_index(&dir)?;
    let data = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(dir.join(DATA))
        .ok()?;
    if data.metadata().ok()?.len() != index.data_len {
        tracing::warn!("hdd layout: the layout file does not match its index; not used");
        return None;
    }
    let fresh: Vec<bool> = index.sources.iter().map(source_unchanged).collect();
    let mut by_path: HashMap<String, Vec<(u64, u32, u64)>> = HashMap::new();
    let (mut ranges, mut bytes) = (0usize, 0u64);
    for e in &index.entries {
        let i = e.piece.source as usize;
        if !fresh[i] {
            continue;
        }
        by_path
            .entry(index.sources[i].path.to_lowercase())
            .or_default()
            .push((e.piece.offset, e.piece.length, e.at));
        ranges += 1;
        bytes += u64::from(e.piece.length);
    }
    for list in by_path.values_mut() {
        list.sort_unstable_by_key(|e| e.0);
    }
    let changed_files = fresh.iter().filter(|f| !**f).count();
    tracing::info!(
        ranges,
        mb = bytes >> 20,
        files = by_path.len(),
        changed_files,
        "hdd layout: in use"
    );
    (!by_path.is_empty()).then_some(Loaded { data, by_path })
}

fn read_from(l: &Loaded, path: &str, offset: u64, out: &mut [u8]) -> bool {
    if out.is_empty() {
        return false;
    }
    let Some(list) = l.by_path.get(&path.to_lowercase()) else {
        return false;
    };
    let i = list.partition_point(|e| e.0 <= offset);
    let Some(&(start, len, at)) = i.checked_sub(1).and_then(|i| list.get(i)) else {
        return false;
    };
    let Some(end) = offset.checked_add(out.len() as u64) else {
        return false;
    };
    if end > start + u64::from(len) {
        return false;
    }
    read_exact_at(&l.data, out, at + (offset - start)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::prefetch::{RangeEntry, write_prefetch_file};
    use super::*;

    fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf, Vec<u8>) {
        let root = std::env::temp_dir().join(format!("mivc-layout-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let src = root.join("a.rpf");
        let content: Vec<u8> = (0..(1u32 << 20)).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        std::fs::write(&src, &content).unwrap();
        let paths = vec![src.to_string_lossy().into_owned()];
        let ranges = vec![
            RangeEntry {
                path_idx: 0,
                offset: 4096,
                length: 8192,
            },
            RangeEntry {
                path_idx: 0,
                offset: 600_000,
                length: 100_000,
            },
        ];
        write_prefetch_file(&cache.join(RECORDING), &paths, &ranges).unwrap();
        (root, cache, src, content)
    }

    fn expected(content: &[u8]) -> Vec<u8> {
        let mut want = content[4096..4096 + 8192].to_vec();
        want.extend_from_slice(&content[600_000..700_000]);
        want
    }

    #[test]
    fn build_check_resume_and_undo() {
        let (root, cache, _, content) = setup("build");
        let dir = cache.join(DIR_NAME);
        let want = expected(&content);
        let msg = build(&cache, &dir, 0, &mut |_: String| {}).unwrap();
        assert!(msg.contains("built"), "{msg}");
        assert_eq!(std::fs::read(dir.join(DATA)).unwrap(), want);
        assert!(verify(&dir, &mut |_: String| {}).is_ok());

        // A build that stopped after the first range resumes from there.
        let index = read_index(&dir).unwrap();
        std::fs::remove_file(dir.join(INDEX)).unwrap();
        std::fs::remove_file(dir.join(DATA)).unwrap();
        std::fs::write(dir.join(PART), &want[..8192]).unwrap();
        write_progress(&dir, &index.recording, &[index.entries[0].hash]).unwrap();
        let mut lines = Vec::new();
        build(&cache, &dir, 0, &mut |l: String| lines.push(l)).unwrap();
        assert!(lines.iter().any(|l| l.contains("resuming")), "{lines:?}");
        assert_eq!(std::fs::read(dir.join(DATA)).unwrap(), want);
        assert_eq!(read_index(&dir).unwrap(), index);

        // A changed byte fails the check and turns the layout off.
        let mut bad = want.clone();
        bad[10] ^= 0xff;
        std::fs::write(dir.join(DATA), &bad).unwrap();
        assert!(verify(&dir, &mut |_: String| {}).is_err());
        assert!(read_index(&dir).is_none());

        assert!(undo(&dir).unwrap().contains("removed"));
        assert!(!dir.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn build_refuses_without_room_above_the_floor() {
        let (root, cache, _, _) = setup("floor");
        let dir = cache.join(DIR_NAME);
        let err = build(&cache, &dir, u64::MAX / 2, &mut |_: String| {}).unwrap_err();
        assert!(err.contains("not enough space"), "{err}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn runtime_reads_only_ranges_the_layout_holds() {
        let (root, cache, src, content) = setup("read");
        let dir = cache.join(DIR_NAME);
        build(&cache, &dir, 0, &mut |_: String| {}).unwrap();
        let l = load(&cache).unwrap();
        let path = src.to_string_lossy().to_uppercase();
        let mut out = vec![0u8; 100];
        assert!(read_from(&l, &path, 4106, &mut out));
        assert_eq!(out, content[4106..4206]);
        assert!(read_from(&l, &path, 650_000, &mut out));
        assert_eq!(out, content[650_000..650_100]);
        assert!(!read_from(&l, &path, 4096 + 8150, &mut out), "crosses the range's end");
        assert!(!read_from(&l, &path, 0, &mut out), "before every range");
        assert!(!read_from(&l, "c:/other.rpf", 4106, &mut out));
        drop(l);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn index_round_trips_and_rejects_damage() {
        let index = Index {
            recording: [7; 32],
            data_len: 30,
            sources: vec![Source {
                path: "f:/game/a.rpf".into(),
                size: 100,
                time: 5,
            }],
            entries: vec![Entry {
                piece: Piece {
                    source: 0,
                    offset: 10,
                    length: 30,
                },
                at: 0,
                hash: [9; 32],
            }],
        };
        let bytes = encode_index(&index);
        assert_eq!(decode_index(&bytes).unwrap(), index);
        assert!(decode_index(&bytes[..bytes.len() - 1]).is_none());
        let mut long = bytes.clone();
        long.push(0);
        assert!(decode_index(&long).is_none());
    }
}
