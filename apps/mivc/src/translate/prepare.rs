//! Compile All's offline preparation: every container under the game folder, streamed in file
//! order, is translated into the shader cache; full mode also persists one host pipeline each.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use anyhow::Result;
use mivc_gpu::shader_cache;
use mivc_shader::HwStage;
use mivc_shader::emit::HostShader;
use mivc_shader::emit::host::{self, Host};

use super::{discovery, lock};
use crate::shader::MAX_FILE;

// --- Mode ---
/// `MIVC_PREPARE_MODE`: `fast` (default) translates; `full` also makes a pipeline per shader.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Fast,
    Full,
}

impl Mode {
    fn from_env() -> Self {
        Self::parse(mivc_core::env("MIVC_PREPARE_MODE").ok().as_deref())
    }

    /// `full` in any case asks for pipelines; anything else, or nothing, is `fast`.
    fn parse(asked: Option<&str>) -> Self {
        if asked.is_some_and(|v| v.trim().eq_ignore_ascii_case("full")) {
            Mode::Full
        } else {
            Mode::Fast
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mode::Fast => "fast",
            Mode::Full => "full",
        }
    }
}

// --- Bounded queue from the one disk reader to the workers ---
const MAX_QUEUED: usize = 256 << 20;

#[derive(Default)]
struct State {
    waiting: VecDeque<Vec<u8>>,
    bytes: usize,
    closed: bool,
    workers: usize,
}

#[derive(Default)]
struct Queue {
    state: Mutex<State>,
    ready: Condvar,
    space: Condvar,
}

impl Queue {
    fn push(&self, job: Vec<u8>) -> Result<()> {
        let size = job.len();
        let mut q = lock(&self.state);
        while q.workers > 0 && q.bytes != 0 && q.bytes + size > MAX_QUEUED {
            q = self.space.wait(q).unwrap_or_else(|e| e.into_inner());
        }
        anyhow::ensure!(
            q.workers > 0,
            "every shader worker stopped during discovery"
        );
        q.bytes += size;
        q.waiting.push_back(job);
        self.ready.notify_one();
        Ok(())
    }

    fn take(&self) -> Option<Vec<u8>> {
        let mut q = lock(&self.state);
        loop {
            if let Some(job) = q.waiting.pop_front() {
                return Some(job);
            }
            if q.closed {
                return None;
            }
            q = self.ready.wait(q).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn finish(&self, size: usize) {
        lock(&self.state).bytes -= size;
        self.space.notify_one();
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.ready.notify_all();
    }
}

/// A worker that stops, even by a panic, frees a reader waiting for space.
struct Worker<'a>(&'a Queue);

impl Drop for Worker<'_> {
    fn drop(&mut self) {
        lock(&self.0.state).workers -= 1;
        self.0.space.notify_all();
    }
}

// --- Counts ---
type Reasons = Mutex<BTreeMap<String, (usize, String)>>;

#[derive(Default)]
struct Stats {
    done: AtomicUsize,
    failed: AtomicUsize,
    reasons: Reasons,
    made: AtomicU64,
    loaded: AtomicU64,
    pipeline_failed: AtomicU64,
    pipeline_reasons: Reasons,
    standalone_less: AtomicU64,
    driver_ms: AtomicU64,
}

fn tally(reasons: &Reasons, why: &str, bytes: &[u8]) {
    let why: String = why
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect();
    let mut map = lock(reasons);
    map.entry(why)
        .or_insert_with(|| (0, blake3::hash(bytes).to_hex()[..16].to_owned()))
        .0 += 1;
}

fn prepare_one(bytes: &[u8], host: Option<&(Host, HostShader)>, stats: &Stats) {
    let shader = match shader_cache::translated(bytes) {
        Ok(shader) => shader,
        Err(why) => {
            stats.failed.fetch_add(1, Relaxed);
            return tally(&stats.reasons, &why, bytes);
        }
    };
    let Some((host, stub_ps)) = host else { return };
    if !matches!(
        shader.stage,
        HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms
    ) {
        stats.standalone_less.fetch_add(1, Relaxed);
        return;
    }
    let began = Instant::now();
    match shader_cache::offline_pipeline(host, &shader, stub_ps) {
        Ok(true) => stats.loaded.fetch_add(1, Relaxed),
        Ok(false) => stats.made.fetch_add(1, Relaxed),
        Err(why) => {
            tally(&stats.pipeline_reasons, &why, bytes);
            stats.pipeline_failed.fetch_add(1, Relaxed)
        }
    };
    stats
        .driver_ms
        .fetch_add(began.elapsed().as_millis() as u64, Relaxed);
}

// --- Scan index: unchanged files are not read again ---
const INDEX: &str = "scan-index.txt";
const INDEX_TAG: &str = "mivc-scan-index 1";

struct Entry {
    path: String,
    size: u64,
    mtime: u128,
    hashes: Vec<u64>,
}

/// The entries an index made by this translator holds, if it covered at least `mode`.
fn read_index(path: &Path, key: &str, mode: Mode) -> HashMap<String, Entry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let mut lines = text.lines();
    let fits = |m: &str| m == mode.name() || m == Mode::Full.name();
    let header = lines
        .next()
        .and_then(|h| h.strip_prefix(INDEX_TAG))
        .map(str::split_whitespace);
    if !header.is_some_and(|mut w| w.next() == Some(key) && w.next().is_some_and(fits)) {
        return HashMap::new();
    }
    let entry = |line: &str| -> Option<Entry> {
        let mut parts = line.splitn(4, '\t');
        let size = parts.next()?.parse().ok()?;
        let mtime = parts.next()?.parse().ok()?;
        let hashes = parts.next()?.split(',').filter(|h| !h.is_empty());
        let hashes = hashes
            .map(|h| u64::from_str_radix(h, 16).ok())
            .collect::<Option<Vec<_>>>()?;
        Some(Entry {
            path: parts.next()?.to_owned(),
            size,
            mtime,
            hashes,
        })
    };
    lines
        .filter_map(entry)
        .map(|e| (e.path.clone(), e))
        .collect()
}

fn write_index(path: &Path, key: &str, mode: Mode, entries: &[Entry]) -> std::io::Result<()> {
    let mut text = format!("{INDEX_TAG} {key} {}\n", mode.name());
    for e in entries {
        let hashes: Vec<String> = e.hashes.iter().map(|h| format!("{h:016x}")).collect();
        text += &format!(
            "{}\t{}\t{}\t{}\n",
            e.size,
            e.mtime,
            hashes.join(","),
            e.path
        );
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

// --- Discovery order ---
/// Files under `paths` by name (on one disk: one sequential reader), skipping cache folders.
fn input_files(paths: &[PathBuf], skip: &[PathBuf]) -> Vec<(PathBuf, u64, u128)> {
    let mut out = Vec::new();
    for root in paths {
        let walk = walkdir::WalkDir::new(root).sort_by_file_name().into_iter();
        let kept = walk.filter_entry(|e| {
            !e.file_type().is_dir() || e.path().canonicalize().is_ok_and(|p| !skip.contains(&p))
        });
        for entry in kept
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
        {
            let Ok(meta) = entry.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            if meta.len() <= MAX_FILE {
                out.push((
                    entry.into_path(),
                    meta.len(),
                    mtime.map_or(0, |d| d.as_nanos()),
                ));
            }
        }
    }
    out
}

fn short(hash: blake3::Hash) -> u64 {
    u64::from_le_bytes(hash.as_bytes()[..8].try_into().expect("8 bytes"))
}

fn pipelines_dir(cfg: &mivc_core::Config) -> Result<PathBuf> {
    use mivc_core::config::{cache_dir_at, pipelines_override};
    match pipelines_override(
        mivc_core::env_os("MIVC_PIPELINE_CACHE_DIR").as_deref(),
        None,
    ) {
        Some((dir, _)) => cache_dir_at(&dir),
        None => cfg.cache_subdir("pipelines"),
    }
}

fn flushed_line(line: String) {
    println!("{line}");
    let _ = std::io::stdout().flush();
}

// --- Entry point ---
/// Every shader found under `paths` into the disk caches (`MiamiViceRuntime shaders`).
pub fn precompile(paths: Vec<PathBuf>, jobs: Option<usize>) -> Result<()> {
    let mode = Mode::from_env();
    let cfg = mivc_core::Config::load()?;
    let shaders = cfg.cache_subdir("shaders")?;
    let pipelines = pipelines_dir(&cfg)?;
    mivc_hle::modules::d3d12x::use_shader_cache(shaders.clone(), pipelines.clone());
    let paths = crate::default_paths(paths)?;
    let key = shader_cache::cache_key_hex();
    let host = match mode {
        Mode::Full => Some((
            shader_cache::offline_host().map_err(anyhow::Error::msg)?,
            host::stub_ps(),
        )),
        Mode::Fast => None,
    };
    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut threads = match (mode, jobs) {
        (_, Some(j)) => j.clamp(1, 64),
        (Mode::Fast, None) => logical,
        (Mode::Full, None) => (logical * 3 / 4).clamp(2, 24),
    };
    // AMD's compiler can crash when compiling too many pipelines at once.
    if mode == Mode::Full && mivc_shader::emit::host_is_amd() {
        threads = threads.min(8);
    }
    let index_path = pipelines.join(INDEX);
    let old = read_index(&index_path, &key, mode);
    let skip: Vec<PathBuf> = [&shaders, &pipelines]
        .iter()
        .filter_map(|d| d.canonicalize().ok())
        .collect();
    flushed_line(format!(
        "prepare      mode={} workers={threads} shaders={} pipelines={}",
        mode.name(),
        shaders.display(),
        pipelines.display()
    ));

    let started = Instant::now();
    let queue = Queue::default();
    lock(&queue.state).workers = threads;
    let stats = Stats::default();
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let (mut read, mut unchanged) = (0usize, 0usize);
    let scanned = std::thread::scope(|s| -> Result<Duration> {
        for _ in 0..threads {
            s.spawn(|| {
                let _worker = Worker(&queue);
                while let Some(job) = queue.take() {
                    prepare_one(&job, host.as_ref(), &stats);
                    queue.finish(job.len());
                    let n = stats.done.fetch_add(1, Relaxed) + 1;
                    if n == 250 || n.is_multiple_of(500) {
                        flushed_line(format!(
                            "{n} shaders in the cache, {:.0} s",
                            started.elapsed().as_secs_f64()
                        ));
                    }
                }
            });
        }
        let mut scan = || -> Result<()> {
            let mut reported = Instant::now();
            for (path, size, mtime) in input_files(&paths, &skip) {
                let label = path.display().to_string();
                if let Some(e) = old
                    .get(&label)
                    .filter(|e| e.size == size && e.mtime == mtime)
                {
                    seen.extend(e.hashes.iter().copied());
                    entries.push(Entry {
                        path: label,
                        size,
                        mtime,
                        hashes: e.hashes.clone(),
                    });
                    unchanged += 1;
                    continue;
                }
                let (mut hashes, mut pushed) = (Vec::new(), Ok(()));
                let visited = discovery::visit(&path, |bytes| {
                    let hash = short(blake3::hash(&bytes));
                    hashes.push(hash);
                    if seen.insert(hash) {
                        pushed = queue.push(bytes.into_owned());
                    }
                    pushed.is_ok()
                });
                pushed?;
                match visited {
                    Err(e) if e.kind() == std::io::ErrorKind::OutOfMemory => return Err(e.into()),
                    Err(_) => continue,
                    Ok(()) => {}
                }
                hashes.sort_unstable();
                hashes.dedup();
                entries.push(Entry {
                    path: label,
                    size,
                    mtime,
                    hashes,
                });
                read += 1;
                if reported.elapsed() >= Duration::from_secs(10) {
                    reported = Instant::now();
                    let done = stats.done.load(Relaxed);
                    flushed_line(format!(
                        "scan         {read} files read, {} unique shaders, {done} prepared",
                        seen.len()
                    ));
                }
            }
            Ok(())
        };
        let result = scan();
        let scan_time = started.elapsed();
        queue.close();
        result.map(|()| scan_time)
    });
    let scan_time = scanned?;
    // A run over some files keeps what the index knew of the others.
    let visited: HashSet<String> = entries.iter().map(|e| e.path.clone()).collect();
    entries.extend(
        old.into_values()
            .filter(|e| !visited.contains(&e.path) && Path::new(&e.path).is_file()),
    );
    if let Err(e) = write_index(&index_path, &key, mode, &entries) {
        tracing::warn!(error = %e, "prepare: the scan index cannot be written, the next run reads every file");
    }
    let left = if mode == Mode::Full {
        shader_cache::flush_offline_pipelines(Duration::from_secs(600))
    } else {
        0
    };

    let (done, failed) = (stats.done.load(Relaxed), stats.failed.load(Relaxed));
    let (hits, misses) = shader_cache::cache_counts();
    let wall = started.elapsed().as_secs_f64();
    println!(
        "scan         {read} files read, {unchanged} unchanged (scan index), {} unique shaders, {:.0} s",
        seen.len(),
        scan_time.as_secs_f64()
    );
    println!("translated   {hits} from the cache, {misses} newly translated");
    if mode == Mode::Full {
        println!(
            "pipelines    {} compiled, {} from earlier blobs, {} failed, {} stages without a standalone pipeline, {:.0} s in the driver, {left} blobs not written",
            stats.made.load(Relaxed),
            stats.loaded.load(Relaxed),
            stats.pipeline_failed.load(Relaxed),
            stats.standalone_less.load(Relaxed),
            stats.driver_ms.load(Relaxed) as f64 / 1e3,
        );
    }
    println!(
        "{} shaders in the cache, {failed} do not translate, {wall:.0} s",
        done - failed
    );
    let reasons = |map: Reasons, what: &str| {
        let mut list: Vec<_> = map
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .into_iter()
            .collect();
        list.sort_by_key(|(_, (n, _))| std::cmp::Reverse(*n));
        for (why, (n, hash)) in list.into_iter().take(40) {
            println!("  {n:>5}  {what}{why}  (e.g. {hash})");
        }
    };
    reasons(stats.reasons, "");
    reasons(stats.pipeline_reasons, "pipeline: ");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_prepare_mode_falls_back_to_fast() {
        assert_eq!(Mode::parse(Some("full")), Mode::Full);
        assert_eq!(Mode::parse(Some(" FULL ")), Mode::Full);
        for asked in [
            None,
            Some(""),
            Some("fast"),
            Some("fulll"),
            Some("pso"),
            Some("1"),
        ] {
            assert_eq!(Mode::parse(asked), Mode::Fast, "{asked:?}");
        }
    }

    #[test]
    fn the_scan_index_round_trips_and_is_dropped_for_another_translator_or_a_lesser_mode() {
        let dir = std::env::temp_dir().join(format!("mivc-scan-index-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(INDEX);
        let entry = Entry {
            path: r"F:\game\shaders.rpf".into(),
            size: 7,
            mtime: 9,
            hashes: vec![1, u64::MAX],
        };
        write_index(&path, "abc", Mode::Full, &[entry]).unwrap();
        let back = read_index(&path, "abc", Mode::Fast);
        let e = &back[r"F:\game\shaders.rpf"];
        assert_eq!(
            (e.size, e.mtime, e.hashes.clone()),
            (7, 9, vec![1, u64::MAX])
        );
        assert!(read_index(&path, "other", Mode::Full).is_empty());
        write_index(&path, "abc", Mode::Fast, &[]).unwrap();
        assert!(read_index(&path, "abc", Mode::Full).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stopped_worker_releases_a_blocked_reader() {
        let queue = Queue::default();
        lock(&queue.state).workers = 1;
        queue.push(vec![0; MAX_QUEUED]).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| drop(Worker(&queue)));
            assert!(queue.push(vec![0; 8]).is_err());
        });
    }
}
