//! Unpacked archives (`MiamiViceRuntime zlib-unpack`).
//!
//! Every run records the zlib requests the title sends through DirectStorage,
//! per archive (`<cache>/zlib-reads.bin`, merged across runs, with a summary
//! for the launcher in `zlib-reads.txt`). `zlib-unpack build` inflates the
//! recorded ranges of the archives picked in the launcher into a folder the
//! user chose: per archive a data file (`.unz`) and an index (`.uzi`) that
//! keeps the archive's size and write time. With `MIVC_ZLIB_UNPACK_DIR`
//! naming that folder, a zlib request whose source range is in an index is
//! served from the data file: no read of the archive and no inflate. The
//! ranges of an archive that changed since the build are read as before.
//!
//! `--shaders <shaders.rpf>` also copies the shader archive into
//! `<cache>/ssd-shaders` (the cache folder, normally on an SSD). The title's
//! opens of `shaders.rpf` then read the copy, and the HDD warm-up of the
//! original is skipped (`MIVC_SHADERS_COPY=0` turns that off).
//!
//! The game's files are never written. `delete` removes the unpacked files.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::os::windows::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The shader copy's folder in the cache.
pub const SHADER_DIR: &str = "ssd-shaders";
const SHADER_FILE: &str = "shaders.rpf";
const SHADER_SOURCE: &str = "source.txt";
const RECORDING: &str = "zlib-reads.bin";
const SUMMARY: &str = "zlib-reads.txt";
const STATUS: &str = "status.txt";
const REC_MAGIC: &[u8; 8] = b"MIVCZREC";
const IDX_MAGIC: &[u8; 8] = b"MIVCUNZI";
const VERSION: u32 = 1;
/// Distinct requests recorded at most (about 80 MB of memory).
const MAX_RECORDED: usize = 4_000_000;
const FLUSH_EVERY: Duration = Duration::from_secs(20);
/// A build reads the archive in spans of up to this much.
const READ_WINDOW: u64 = 8 << 20;
/// Free space a build leaves on the target drive.
const FREE_MARGIN: u64 = 1 << 30;
const REPORT_BYTES: u64 = 64 << 20;
const SHARE_READ: u32 = 1;

/// What `zlib-unpack` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Inflate the recorded reads of the given archives (and copy shaders.rpf).
    Build,
    /// Remove the given archives' files, or all of them.
    Delete,
    /// Rewrite and print the folder's status.
    Status,
}

/// A path as the runtime compares it: no `\\?\`, backslashes, lower case.
pub fn norm(path: &str) -> String {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    p.replace('/', "\\").to_lowercase()
}

fn mb(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

fn io(what: &str, e: std::io::Error) -> String {
    format!("zlib unpack: {what}: {e}")
}

fn read_exact_at(file: &File, out: &mut [u8], offset: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < out.len() {
        match file.seek_read(&mut out[done..], offset + done as u64)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => done += n,
        }
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{name}.tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A file's size and write time.
fn stamp(path: &Path) -> Option<(u64, u64)> {
    std::fs::metadata(path).ok().map(|m| (m.file_size(), m.last_write_time()))
}

/// The file name the unpacked files of an archive get: its name and a
/// short hash of its full path (two archives can share a name).
fn safe_name(key: &str) -> String {
    let file = key.rsplit('\\').next().unwrap_or(key);
    let hash = blake3::hash(key.as_bytes());
    let hex: String = hash.as_bytes()[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{file}-{hex}")
}

fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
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
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }
    fn text(&mut self) -> Option<String> {
        let n = usize::from(self.u16()?);
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
    fn left(&self) -> usize {
        self.b.len() - self.at
    }
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    let b = s.as_bytes();
    let n = b.len().min(usize::from(u16::MAX));
    out.extend((n as u16).to_le_bytes());
    out.extend(&b[..n]);
}

// The recording.

/// One recorded request: path index, source offset, source size, and the
/// size it inflates into (the destination, or with BCPack the size between
/// the stages).
type Rec = (u32, u64, u32, u32);

fn encode_recording(paths: &[String], entries: &[Rec]) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + entries.len() * 20);
    out.extend(REC_MAGIC);
    out.extend(VERSION.to_le_bytes());
    out.extend((paths.len() as u32).to_le_bytes());
    for p in paths {
        put_text(&mut out, p);
    }
    out.extend((entries.len() as u64).to_le_bytes());
    for &(p, offset, src, size) in entries {
        out.extend(p.to_le_bytes());
        out.extend(offset.to_le_bytes());
        out.extend(src.to_le_bytes());
        out.extend(size.to_le_bytes());
    }
    out
}

fn decode_recording(b: &[u8]) -> Option<(Vec<String>, Vec<Rec>)> {
    let mut c = Cursor { b, at: 0 };
    if c.take(8)? != REC_MAGIC || c.u32()? != VERSION {
        return None;
    }
    let n = c.u32()? as usize;
    let mut paths = Vec::with_capacity(n.min(4096));
    for _ in 0..n {
        paths.push(c.text()?);
    }
    let count = usize::try_from(c.u64()?).ok()?;
    if count > c.left() / 20 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let e = (c.u32()?, c.u64()?, c.u32()?, c.u32()?);
        if e.0 as usize >= paths.len() {
            return None;
        }
        entries.push(e);
    }
    Some((paths, entries))
}

#[derive(Default)]
struct Recorder {
    paths: Vec<String>,
    by_path: HashMap<String, u32>,
    seen: HashSet<Rec>,
}

impl Recorder {
    fn from_parts(paths: Vec<String>, entries: Vec<Rec>) -> Self {
        let by_path = paths.iter().enumerate().map(|(i, p)| (p.clone(), i as u32)).collect();
        Self { paths, by_path, seen: entries.into_iter().collect() }
    }

    fn add(&mut self, key: String, offset: u64, src: u32, size: u32) -> bool {
        if self.seen.len() >= MAX_RECORDED {
            return false;
        }
        let idx = match self.by_path.get(&key) {
            Some(&i) => i,
            None => {
                let i = self.paths.len() as u32;
                self.paths.push(key.clone());
                self.by_path.insert(key, i);
                i
            }
        };
        self.seen.insert((idx, offset, src, size))
    }

    fn snapshot(&self) -> (Vec<String>, Vec<Rec>) {
        let mut entries: Vec<Rec> = self.seen.iter().copied().collect();
        entries.sort_unstable();
        (self.paths.clone(), entries)
    }
}

static RECORDING_ON: AtomicBool = AtomicBool::new(false);
static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);
static ADDED: AtomicU64 = AtomicU64::new(0);

/// Notes one zlib request from a file.
pub(crate) fn record(path: &str, offset: u64, src: u32, size: u32) {
    if !RECORDING_ON.load(Ordering::Relaxed) || src == 0 || size == 0 || path.is_empty() {
        return;
    }
    let key = norm(path);
    let mut guard = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(r) = guard.as_mut()
        && r.add(key, offset, src, size)
    {
        ADDED.fetch_add(1, Ordering::Relaxed);
    }
}

fn summary_text(paths: &[String], entries: &[Rec]) -> String {
    let mut per = vec![(0u64, 0u64, 0u64); paths.len()];
    for &(p, _, src, size) in entries {
        let s = &mut per[p as usize];
        s.0 += 1;
        s.1 += u64::from(src);
        s.2 += u64::from(size);
    }
    let mut text = String::from("# path\trequests\tsource bytes\tunpacked bytes\n");
    for (p, (n, src, size)) in paths.iter().zip(per) {
        if n > 0 {
            text.push_str(&format!("{p}\t{n}\t{src}\t{size}\n"));
        }
    }
    text
}

fn flush(cache: &Path) {
    let (paths, entries) = {
        let guard = RECORDER.lock().unwrap_or_else(|e| e.into_inner());
        let Some(r) = guard.as_ref() else {
            return;
        };
        r.snapshot()
    };
    if let Err(error) = write_atomic(&cache.join(RECORDING), &encode_recording(&paths, &entries)) {
        tracing::debug!(%error, "mivc: zlib unpack: writing the recording failed");
        return;
    }
    let _ = write_atomic(&cache.join(SUMMARY), summary_text(&paths, &entries).as_bytes());
}

/// Starts recording (merged with earlier runs) and opens the unpacked
/// folder, if one is set.
pub(crate) fn start(cache: &Path) {
    open_unpacked();
    if mivc_core::env("MIVC_ZLIB_RECORD").ok().is_some_and(|v| v.trim() == "0") {
        tracing::info!("mivc: zlib unpack: recording off (MIVC_ZLIB_RECORD=0)");
        return;
    }
    let recorder = std::fs::read(cache.join(RECORDING))
        .ok()
        .and_then(|b| decode_recording(&b))
        .map_or_else(Recorder::default, |(p, e)| Recorder::from_parts(p, e));
    *RECORDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(recorder);
    RECORDING_ON.store(true, Ordering::Relaxed);
    let cache = cache.to_path_buf();
    let _ = std::thread::Builder::new().name("zlib-record".into()).spawn(move || {
        loop {
            std::thread::sleep(FLUSH_EVERY);
            if ADDED.swap(0, Ordering::Relaxed) > 0 {
                flush(&cache);
            }
        }
    });
}

// The index.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IdxEntry {
    offset: u64,
    src: u32,
    out: u32,
    at: u64,
}

#[derive(Debug, PartialEq, Eq)]
struct Index {
    source: String,
    size: u64,
    time: u64,
    data_len: u64,
    entries: Vec<IdxEntry>,
}

fn encode_index(ix: &Index) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + ix.entries.len() * 24);
    out.extend(IDX_MAGIC);
    out.extend(VERSION.to_le_bytes());
    put_text(&mut out, &ix.source);
    out.extend(ix.size.to_le_bytes());
    out.extend(ix.time.to_le_bytes());
    out.extend(ix.data_len.to_le_bytes());
    out.extend((ix.entries.len() as u64).to_le_bytes());
    for e in &ix.entries {
        out.extend(e.offset.to_le_bytes());
        out.extend(e.src.to_le_bytes());
        out.extend(e.out.to_le_bytes());
        out.extend(e.at.to_le_bytes());
    }
    out
}

fn decode_index(b: &[u8]) -> Option<Index> {
    let mut c = Cursor { b, at: 0 };
    if c.take(8)? != IDX_MAGIC || c.u32()? != VERSION {
        return None;
    }
    let source = c.text()?;
    let (size, time, data_len) = (c.u64()?, c.u64()?, c.u64()?);
    let count = usize::try_from(c.u64()?).ok()?;
    if count > c.left() / 24 {
        return None;
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let e = IdxEntry { offset: c.u64()?, src: c.u32()?, out: c.u32()?, at: c.u64()? };
        if e.at.checked_add(u64::from(e.out))? > data_len {
            return None;
        }
        entries.push(e);
    }
    Some(Index { source, size, time, data_len, entries })
}

fn read_index(path: &Path) -> Option<Index> {
    decode_index(&std::fs::read(path).ok()?)
}

/// Whether the archive is as it was and the data file is whole.
fn index_fresh(ix: &Index, data: &Path) -> bool {
    stamp(Path::new(&ix.source)) == Some((ix.size, ix.time))
        && std::fs::metadata(data).is_ok_and(|m| m.len() == ix.data_len)
}

// Serving.

struct Archive {
    data: File,
    entries: Vec<IdxEntry>,
}

static UNPACKED: OnceLock<HashMap<String, Archive>> = OnceLock::new();

fn load_dir(dir: &Path) -> HashMap<String, Archive> {
    let mut map = HashMap::new();
    let Ok(read) = std::fs::read_dir(dir) else {
        tracing::warn!(dir = %dir.display(), "mivc: zlib unpack: the unpacked folder could not be read");
        return map;
    };
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("uzi")) {
            continue;
        }
        let Some(ix) = read_index(&path) else {
            continue;
        };
        let data_path = path.with_extension("unz");
        if !index_fresh(&ix, &data_path) {
            tracing::warn!(
                archive = ix.source,
                "mivc: zlib unpack: the archive changed since it was unpacked (or the data is incomplete); read from the archive"
            );
            continue;
        }
        let Ok(data) = OpenOptions::new().read(true).share_mode(SHARE_READ).open(&data_path) else {
            continue;
        };
        let mut entries = ix.entries;
        entries.sort_unstable_by_key(|e| (e.offset, e.src));
        map.insert(norm(&ix.source), Archive { data, entries });
    }
    map
}

fn open_unpacked() {
    let _ = UNPACKED.get_or_init(|| {
        let Some(dir) = mivc_core::env("MIVC_ZLIB_UNPACK_DIR")
            .ok()
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty())
        else {
            return HashMap::new();
        };
        let map = load_dir(Path::new(&dir));
        let entries: usize = map.values().map(|a| a.entries.len()).sum();
        let bytes: u64 = map.values().flat_map(|a| a.entries.iter()).map(|e| u64::from(e.out)).sum();
        tracing::info!(
            dir,
            archives = map.len(),
            entries,
            mb = mb(bytes),
            "mivc: zlib unpack: zlib reads of these archives come from the unpacked folder"
        );
        map
    });
}

fn serve(map: &HashMap<String, Archive>, path: &str, offset: u64, src: u32) -> Option<Vec<u8>> {
    let a = map.get(&norm(path))?;
    let i = a.entries.binary_search_by(|e| (e.offset, e.src).cmp(&(offset, src))).ok()?;
    let e = a.entries[i];
    let mut out = vec![0; e.out as usize];
    read_exact_at(&a.data, &mut out, e.at).ok()?;
    Some(out)
}

/// The inflated bytes of the zlib request at `offset` (`src` bytes) of
/// `path`, if the unpacked folder holds them.
pub(crate) fn read(path: &str, offset: u64, src: u32) -> Option<Vec<u8>> {
    let map = UNPACKED.get()?;
    if map.is_empty() {
        return None;
    }
    let bytes = serve(map, path, offset, src)?;
    static SAID: AtomicBool = AtomicBool::new(false);
    if !SAID.swap(true, Ordering::Relaxed) {
        tracing::info!(path, "mivc: zlib unpack: first request served from the unpacked folder");
    }
    Some(bytes)
}

// The shader copy.

fn shader_copy_checked(cache: &Path, original: &Path) -> Option<PathBuf> {
    let dir = cache.join(SHADER_DIR);
    let text = std::fs::read_to_string(dir.join(SHADER_SOURCE)).ok()?;
    let mut source = None;
    let (mut size, mut time) = (None, None);
    for line in text.lines() {
        match line.split_once('=') {
            Some(("path", v)) => source = Some(v.trim().to_owned()),
            Some(("size", v)) => size = v.trim().parse::<u64>().ok(),
            Some(("time", v)) => time = v.trim().parse::<u64>().ok(),
            _ => {}
        }
    }
    let (source, size, time) = (source?, size?, time?);
    if norm(&source) != norm(&original.to_string_lossy()) || stamp(original) != Some((size, time)) {
        return None;
    }
    let copy = dir.join(SHADER_FILE);
    (std::fs::metadata(&copy).ok()?.len() == size).then_some(copy)
}

/// The copy of `original` (the game's shaders.rpf) in the cache, if it is
/// there, matches the original's size and time, and is not turned off.
pub(crate) fn shader_copy(cache: &Path, original: &Path) -> Option<PathBuf> {
    if mivc_core::env("MIVC_SHADERS_COPY").ok().is_some_and(|v| v.trim() == "0") {
        return None;
    }
    shader_copy_checked(cache, original)
}

fn copy_shaders(cache: &Path, original: &Path) -> Result<String, String> {
    let (size, time) = stamp(original).ok_or_else(|| format!("zlib unpack: {} could not be read", original.display()))?;
    if shader_copy_checked(cache, original).is_some() {
        return Ok("shaders.rpf copy up to date".into());
    }
    let dir = cache.join(SHADER_DIR);
    std::fs::create_dir_all(&dir).map_err(|e| io("creating the shader copy folder", e))?;
    if let Some(free) = super::layout::free_bytes(&dir)
        && free < size + FREE_MARGIN
    {
        return Err(format!(
            "zlib unpack: the shader copy needs {} MB and the cache drive has {} MB free",
            mb(size + FREE_MARGIN),
            mb(free)
        ));
    }
    remove_if_present(&dir.join(SHADER_SOURCE)).map_err(|e| io("removing the old shader copy (close the game first)", e))?;
    let part = dir.join(format!("{SHADER_FILE}.part"));
    std::fs::copy(original, &part).map_err(|e| io("copying shaders.rpf", e))?;
    std::fs::rename(&part, dir.join(SHADER_FILE)).map_err(|e| io("finishing the shader copy (close the game first)", e))?;
    let text = format!("path={}\nsize={size}\ntime={time}\n", original.display());
    write_atomic(&dir.join(SHADER_SOURCE), text.as_bytes()).map_err(|e| io("writing the shader copy's source", e))?;
    Ok(format!("shaders.rpf copied to the cache folder ({} MB)", mb(size)))
}

fn delete_shaders(cache: &Path) -> Result<String, String> {
    let dir = cache.join(SHADER_DIR);
    if !dir.exists() {
        return Ok("no shader copy".into());
    }
    std::fs::remove_dir_all(&dir).map_err(|e| io("removing the shader copy (close the game first)", e))?;
    Ok("shader copy removed".into())
}

// Building.

/// The recorded requests per archive: `(offset, source size, unpacked
/// size)`, sorted, one per source range (the largest size kept).
fn recorded_by_archive(cache: &Path) -> HashMap<String, Vec<(u64, u32, u32)>> {
    let (paths, entries) = std::fs::read(cache.join(RECORDING))
        .ok()
        .and_then(|b| decode_recording(&b))
        .unwrap_or_default();
    let mut per: HashMap<String, Vec<(u64, u32, u32)>> = HashMap::new();
    for (p, offset, src, size) in entries {
        if let Some(path) = paths.get(p as usize) {
            per.entry(path.clone()).or_default().push((offset, src, size));
        }
    }
    for list in per.values_mut() {
        list.sort_unstable_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(b.2.cmp(&a.2)));
        list.dedup_by_key(|e| (e.0, e.1));
    }
    per
}

fn up_to_date(out_dir: &Path, key: &str, list: &[(u64, u32, u32)]) -> bool {
    let safe = safe_name(key);
    let Some(ix) = read_index(&out_dir.join(format!("{safe}.uzi"))) else {
        return false;
    };
    if norm(&ix.source) != key || !index_fresh(&ix, &out_dir.join(format!("{safe}.unz"))) {
        return false;
    }
    let mut have: Vec<(u64, u32)> = ix.entries.iter().map(|e| (e.offset, e.src)).collect();
    have.sort_unstable();
    list.iter().all(|e| have.binary_search(&(e.0, e.1)).is_ok())
}

struct Progress<'a> {
    done: u64,
    last: u64,
    total: u64,
    report: &'a mut dyn FnMut(String),
}

impl Progress<'_> {
    fn add(&mut self, bytes: u64) {
        self.done += bytes;
        if self.done - self.last >= REPORT_BYTES {
            self.last = self.done;
            (self.report)(format!("zlib unpack: building {} of {} MB", mb(self.done), mb(self.total)));
        }
    }
}

/// Inflates `list` of `source` into `<out_dir>/<name>.unz` with its index;
/// returns the requests written, the ones that failed, and the bytes.
fn build_one(
    out_dir: &Path,
    source: &Path,
    key: &str,
    list: &[(u64, u32, u32)],
    progress: &mut Progress<'_>,
) -> Result<(usize, usize, u64), String> {
    let name = display_name(source);
    let (size, time) = stamp(source).ok_or_else(|| format!("zlib unpack: {name} could not be read"))?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .open(source)
        .map_err(|e| io(&format!("opening {name}"), e))?;
    let safe = safe_name(key);
    let index_path = out_dir.join(format!("{safe}.uzi"));
    let data_path = out_dir.join(format!("{safe}.unz"));
    let part = out_dir.join(format!("{safe}.unz.part"));
    remove_if_present(&index_path).map_err(|e| io("removing the old index (close the game first)", e))?;
    let mut w = BufWriter::with_capacity(
        4 << 20,
        File::create(&part).map_err(|e| io("creating the data file", e))?,
    );
    let mut entries = Vec::with_capacity(list.len());
    let (mut at, mut failed) = (0u64, 0usize);
    let (mut win, mut win_at) = (Vec::<u8>::new(), 0u64);
    for (i, &(offset, src, out_len)) in list.iter().enumerate() {
        let Some(end) = offset.checked_add(u64::from(src)).filter(|&e| e <= size) else {
            failed += 1;
            continue;
        };
        if offset < win_at || end > win_at + win.len() as u64 {
            let mut span_end = end;
            for &(o, s, _) in &list[i + 1..] {
                let e = o.saturating_add(u64::from(s));
                if e > offset + READ_WINDOW {
                    break;
                }
                if e <= size {
                    span_end = span_end.max(e);
                }
            }
            win.resize((span_end - offset) as usize, 0);
            read_exact_at(&file, &mut win, offset).map_err(|e| io(&format!("reading {name}"), e))?;
            win_at = offset;
        }
        let bytes = &win[(offset - win_at) as usize..(end - win_at) as usize];
        let mut out = vec![0u8; out_len as usize];
        match super::inflate(bytes, &mut out) {
            Ok(n) => {
                w.write_all(&out[..n]).map_err(|e| io("writing the data file", e))?;
                entries.push(IdxEntry { offset, src, out: n as u32, at });
                at += n as u64;
            }
            Err(_) => failed += 1,
        }
        progress.add(u64::from(out_len));
    }
    w.flush().map_err(|e| io("writing the data file", e))?;
    drop(w);
    std::fs::rename(&part, &data_path).map_err(|e| io("finishing the data file (close the game first)", e))?;
    let index = Index { source: source.to_string_lossy().into_owned(), size, time, data_len: at, entries };
    write_atomic(&index_path, &encode_index(&index)).map_err(|e| io("writing the index", e))?;
    Ok((index.entries.len(), failed, at))
}

fn build(cache: &Path, out_dir: &Path, archives: &[PathBuf], report: &mut dyn FnMut(String)) -> Result<String, String> {
    std::fs::create_dir_all(out_dir).map_err(|e| io("creating the folder", e))?;
    let mut per = recorded_by_archive(cache);
    let mut lines = Vec::new();
    let mut jobs = Vec::new();
    for a in archives {
        let key = norm(&a.to_string_lossy());
        let name = display_name(a);
        let Some(list) = per.remove(&key).filter(|l| !l.is_empty()) else {
            lines.push(format!("{name}: no zlib reads recorded yet (start the game once)"));
            continue;
        };
        if up_to_date(out_dir, &key, &list) {
            lines.push(format!("{name}: up to date"));
            continue;
        }
        let bytes: u64 = list.iter().map(|e| u64::from(e.2)).sum();
        jobs.push((a.clone(), key, list, bytes));
    }
    let total: u64 = jobs.iter().map(|j| j.3).sum();
    if total > 0
        && let Some(free) = super::layout::free_bytes(out_dir)
        && free < total + FREE_MARGIN
    {
        return Err(format!(
            "zlib unpack: {} MB needed and {} MB free on the target drive",
            mb(total + FREE_MARGIN),
            mb(free)
        ));
    }
    let mut progress = Progress { done: 0, last: 0, total, report };
    for (path, key, list, _) in &jobs {
        let (n, failed, bytes) = build_one(out_dir, path, key, list, &mut progress)?;
        let mut line = format!("{}: {n} requests, {} MB", display_name(path), mb(bytes));
        if failed > 0 {
            line.push_str(&format!(", {failed} failed (read from the archive)"));
        }
        lines.push(line);
    }
    write_status(out_dir);
    Ok(lines.join("; "))
}

fn delete(out_dir: &Path, archives: &[PathBuf]) -> Result<String, String> {
    if !out_dir.exists() {
        return Ok("nothing unpacked".into());
    }
    let mut removed = 0usize;
    if archives.is_empty() {
        let read = std::fs::read_dir(out_dir).map_err(|e| io("reading the folder", e))?;
        for entry in read.flatten() {
            let path = entry.path();
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let ours = [".unz", ".uzi", ".unz.part", ".uzi.tmp"].iter().any(|s| name.ends_with(s)) || name == STATUS;
            if ours {
                std::fs::remove_file(&path).map_err(|e| io("removing an unpacked file (close the game first)", e))?;
                removed += usize::from(name.ends_with(".uzi"));
            }
        }
        let _ = std::fs::remove_dir(out_dir);
        return Ok(format!("{removed} unpacked archives removed"));
    }
    for a in archives {
        let safe = safe_name(&norm(&a.to_string_lossy()));
        let index = out_dir.join(format!("{safe}.uzi"));
        removed += usize::from(index.exists());
        for name in [format!("{safe}.uzi"), format!("{safe}.unz"), format!("{safe}.unz.part")] {
            remove_if_present(&out_dir.join(name)).map_err(|e| io("removing an unpacked file (close the game first)", e))?;
        }
    }
    write_status(out_dir);
    Ok(format!("{removed} unpacked archives removed"))
}

/// Writes `<out_dir>/status.txt`: one line per unpacked archive (path,
/// `built` or `outdated`, requests, MB) for the launcher; returns the count.
fn write_status(out_dir: &Path) -> (usize, usize) {
    let mut text = String::from("# path\tstate\trequests\tmb\n");
    let (mut built, mut outdated) = (0, 0);
    if let Ok(read) = std::fs::read_dir(out_dir) {
        for entry in read.flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("uzi")) {
                continue;
            }
            let Some(ix) = read_index(&path) else {
                continue;
            };
            let fresh = index_fresh(&ix, &path.with_extension("unz"));
            if fresh { built += 1 } else { outdated += 1 }
            text.push_str(&format!(
                "{}\t{}\t{}\t{}\n",
                ix.source,
                if fresh { "built" } else { "outdated" },
                ix.entries.len(),
                mb(ix.data_len)
            ));
        }
    }
    let _ = write_atomic(&out_dir.join(STATUS), text.as_bytes());
    (built, outdated)
}

/// Runs `action`; `report` gets the progress lines.
pub fn run(
    cache: &Path,
    out_dir: Option<&Path>,
    action: Action,
    archives: &[PathBuf],
    shaders: Option<&Path>,
    report: &mut dyn FnMut(String),
) -> Result<String, String> {
    let mut parts = Vec::new();
    match action {
        Action::Build => {
            if !archives.is_empty() {
                let out = out_dir.ok_or("zlib unpack: no target folder (--out)")?;
                parts.push(build(cache, out, archives, report)?);
            }
            if let Some(s) = shaders {
                parts.push(copy_shaders(cache, s)?);
            }
        }
        Action::Delete => {
            if let Some(out) = out_dir {
                parts.push(delete(out, archives)?);
            }
            if shaders.is_some() {
                parts.push(delete_shaders(cache)?);
            }
        }
        Action::Status => {
            if let Some(out) = out_dir {
                let (built, outdated) = write_status(out);
                parts.push(format!("{built} archives unpacked, {outdated} outdated"));
            }
            if let Some(s) = shaders {
                parts.push(if shader_copy_checked(cache, s).is_some() { "shader copy up to date" } else { "no current shader copy" }.into());
            }
        }
    }
    if parts.is_empty() {
        return Err("zlib unpack: nothing to do (no archives and no shaders.rpf given)".into());
    }
    Ok(format!("zlib unpack: {}", parts.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zlib stream holding `data` in one stored block.
    fn zlib_stored(data: &[u8]) -> Vec<u8> {
        let mut v = vec![0x78, 0x01, 0x01];
        let len = data.len() as u16;
        v.extend(len.to_le_bytes());
        v.extend((!len).to_le_bytes());
        v.extend(data);
        let (mut a, mut b) = (1u32, 0u32);
        for &x in data {
            a = (a + u32::from(x)) % 65521;
            b = (b + a) % 65521;
        }
        v.extend(((b << 16) | a).to_be_bytes());
        v
    }

    fn temp(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("mivc-unpack-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn norm_drops_the_verbatim_prefix_and_case() {
        assert_eq!(norm(r"\\?\F:\Games\Levels.RPF"), r"f:\games\levels.rpf");
        assert_eq!(norm("F:/Games/pack/a.rpf"), r"f:\games\pack\a.rpf");
    }

    #[test]
    fn recording_round_trips_and_rejects_bad_input() {
        let paths = vec![r"f:\g\a.rpf".to_owned(), r"f:\g\b.rpf".to_owned()];
        let entries = vec![(0, 16, 40, 100), (1, 4096, 77, 1 << 16)];
        let bytes = encode_recording(&paths, &entries);
        assert_eq!(decode_recording(&bytes), Some((paths, entries)));
        assert_eq!(decode_recording(&bytes[..bytes.len() - 1]), None);
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(decode_recording(&bad), None);
    }

    #[test]
    fn recorder_dedupes_and_summarises() {
        let mut r = Recorder::default();
        assert!(r.add("a".into(), 0, 10, 20));
        assert!(!r.add("a".into(), 0, 10, 20));
        assert!(r.add("b".into(), 5, 10, 30));
        let (paths, entries) = r.snapshot();
        assert_eq!(entries.len(), 2);
        let text = summary_text(&paths, &entries);
        assert!(text.contains("a\t1\t10\t20\n"));
        assert!(text.contains("b\t1\t10\t30\n"));
    }

    #[test]
    fn build_serves_inflated_bytes_and_drops_a_changed_archive() {
        let root = temp("build");
        let cache = root.join("cache");
        let out = root.join("out");
        std::fs::create_dir_all(&cache).unwrap();
        let first = b"miamivice unpack first range ".repeat(9);
        let second = b"second range, BCPack stage input ".repeat(5);
        let (z1, z2) = (zlib_stored(&first), zlib_stored(&second));
        let mut archive = vec![0xAAu8; 300];
        let off1 = archive.len() as u64;
        archive.extend(&z1);
        archive.extend(vec![0x55u8; 1000]);
        let off2 = archive.len() as u64;
        archive.extend(&z2);
        let rpf = root.join("Levels.rpf");
        std::fs::write(&rpf, &archive).unwrap();
        let key = norm(&rpf.to_string_lossy());
        let rec = encode_recording(
            std::slice::from_ref(&key),
            &[(0, off1, z1.len() as u32, 4096), (0, off2, z2.len() as u32, second.len() as u32)],
        );
        std::fs::write(cache.join(RECORDING), rec).unwrap();

        let summary = run(&cache, Some(&out), Action::Build, std::slice::from_ref(&rpf), None, &mut |_| {}).unwrap();
        assert!(summary.starts_with("zlib unpack: Levels.rpf: 2 requests"), "{summary}");
        let again = run(&cache, Some(&out), Action::Build, std::slice::from_ref(&rpf), None, &mut |_| {}).unwrap();
        assert!(again.contains("up to date"), "{again}");
        assert!(std::fs::read_to_string(out.join(STATUS)).unwrap().contains("\tbuilt\t2\t"));

        let map = load_dir(&out);
        let upper = rpf.to_string_lossy().to_uppercase();
        assert_eq!(serve(&map, &upper, off1, z1.len() as u32).as_deref(), Some(&first[..]));
        assert_eq!(serve(&map, &key, off2, z2.len() as u32).as_deref(), Some(&second[..]));
        assert_eq!(serve(&map, &key, off2 + 1, z2.len() as u32), None);
        drop(map);

        std::fs::write(&rpf, [archive.as_slice(), b"x"].concat()).unwrap();
        assert!(load_dir(&out).is_empty());

        let removed = run(&cache, Some(&out), Action::Delete, std::slice::from_ref(&rpf), None, &mut |_| {}).unwrap();
        assert!(removed.contains("1 unpacked archives removed"), "{removed}");
        assert!(!out.join(format!("{}.unz", safe_name(&key))).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_archive_with_no_recorded_reads_is_skipped() {
        let root = temp("none");
        let rpf = root.join("anim.rpf");
        std::fs::write(&rpf, [0u8; 64]).unwrap();
        let summary = run(&root, Some(&root.join("out")), Action::Build, &[rpf], None, &mut |_| {}).unwrap();
        assert!(summary.contains("anim.rpf: no zlib reads recorded yet"), "{summary}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shader_copy_is_used_only_while_it_matches_the_original() {
        let root = temp("shaders");
        let cache = root.join("cache");
        std::fs::create_dir_all(&cache).unwrap();
        let original = root.join("shaders.rpf");
        std::fs::write(&original, vec![7u8; 4096]).unwrap();
        let s = run(&cache, None, Action::Build, &[], Some(&original), &mut |_| {}).unwrap();
        assert!(s.contains("shaders.rpf copied"), "{s}");
        let copy = shader_copy_checked(&cache, &original).unwrap();
        assert_eq!(std::fs::read(copy).unwrap(), vec![7u8; 4096]);
        std::fs::write(&original, vec![7u8; 4097]).unwrap();
        assert!(shader_copy_checked(&cache, &original).is_none());
        run(&cache, None, Action::Delete, &[], Some(&original), &mut |_| {}).unwrap();
        assert!(!cache.join(SHADER_DIR).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn index_round_trips_and_rejects_entries_past_the_data() {
        let ix = Index {
            source: r"F:\g\levels.rpf".into(),
            size: 10,
            time: 20,
            data_len: 64,
            entries: vec![IdxEntry { offset: 1, src: 2, out: 32, at: 0 }, IdxEntry { offset: 9, src: 2, out: 32, at: 32 }],
        };
        let bytes = encode_index(&ix);
        assert_eq!(decode_index(&bytes), Some(ix));
        let mut short = Index { source: "a".into(), size: 0, time: 0, data_len: 8, entries: vec![] };
        short.entries.push(IdxEntry { offset: 0, src: 1, out: 9, at: 0 });
        assert_eq!(decode_index(&encode_index(&short)), None);
    }
}
