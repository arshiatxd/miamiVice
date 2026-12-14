//! Host pipelines are made by workers, from the start on: every pipeline
//! the list of an earlier run names ([`listed`], `super::created`) and
//! every one the title creates is queued at once, and the title is kept at
//! its menu until the queue is empty ([`holding_input`]), with the count
//! across the top of the picture ([`progress`]). Translating a shader and
//! the host driver's compile take from milliseconds to seconds each, and
//! the title draws with any of its 84,000 pipelines with no word before:
//! made at the first draw, each held the title's thread for its making
//! (one run: 1,050 first uses in 19 minutes of driving, 809 made by
//! title threads).
//!
//! A draw or dispatch whose pipeline is still not made (a first run has no
//! list, and the title creates its second batch 23 s before its world)
//! asks for it ahead of the queue and waits ([`ready`]).
//!
//! By default, a graphics pipeline made before any draw asked for it is released as
//! soon as it is made ([`Pending::make`]): what its making leaves is its
//! cached blob on disk (`super::blobs`), compiled if the host had none or
//! refused the one it had, and the first draw with it makes it again from
//! that blob, in milliseconds, on the thread that asks ([`claim`]). Kept
//! alive, each of the 95,000 held its own cache of the driver's code and
//! its SPIR-V in the host's memory for the whole run (11.7 GB resident in
//! one run, the size of the blobs on disk), for the few thousand a
//! session draws with. Set `keep_graphics_pipelines = on` or
//! `MIVC_KEEP_GRAPHICS_PIPELINES=1` to retain those pipelines through first use.
//!
//! A compute pipeline is kept from its making on, as the title holds its
//! own: it creates each of its few thousand before its world. They are the
//! slowest to make again from a blob, a thread that dispatches with one not
//! made makes it itself, and a dispatch dropped meanwhile loses what later
//! passes and frames read ([`Pending::lasting`]).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use blake3::hazmat::{ChainingValue, HasherExt, Mode, left_subtree_len, merge_subtrees_non_root, merge_subtrees_root};

use super::Shader;
use super::host::{GraphicsState, HostPipeline};

/// What a host pipeline is made from, and the host pipeline once made.
pub(crate) struct Pending {
    shaders: Vec<Arc<Shader>>,
    pub(crate) graphics: Option<Arc<GraphicsState>>,
    queue_state: AtomicU8,
    made: OnceLock<Option<HostPipeline>>,
    /// What identifies it across runs (shader containers and state).
    key: String,
    /// The frame a draw or dispatch first asked for it in ([`first_ask`]).
    asked: AtomicU64,
    /// It was made with nothing asking for it and released
    /// ([`Pending::make`]): the title's creation of it queues it no more
    /// ([`queue`]), the first draw or dispatch with it does.
    warmed: AtomicBool,
    /// Draws and dispatches dropped while it was being made: how many, the
    /// first and the last frame ([`note_dropped`]).
    #[cfg(feature = "diagnostics")]
    dropped: Mutex<Option<(u64, u64, u64)>>,
    /// A budgeted wait already dropped a draw or dispatch with this
    /// pipeline: never budget-drop it again (`ready` waits in full), so a
    /// one-time draw unknown to [`Pending::lasting`] can only be lost once
    /// per pipeline, not forever (#335).
    dropped_once: AtomicBool,
    /// When a budgeted wait first dropped a draw with this pipeline ([`may_drop`]).
    dropped_since: OnceLock<Instant>,
    /// The quad mask variant of this one's pipeline ([`Pending::quad_of`]),
    /// made with its graphics state.
    base: Option<Arc<Pending>>,
    /// One of the title's culling programs (`BatchCull`, `CullMeshlets`, `DepthPyramid`, `HiZ`, `Hzb`, `ResetCount`).
    culls: OnceLock<bool>,
}

// SAFETY: D3D12 objects are free-threaded; the graphics state (whose input
// elements point into its own names) is only read after creation.
unsafe impl Send for Pending {}
// SAFETY: as above.
unsafe impl Sync for Pending {}

impl Pending {
    pub(crate) fn new(shaders: Vec<Arc<Shader>>, graphics: Option<Arc<GraphicsState>>) -> Pending {
        let described = graphics.as_deref().map(GraphicsState::describe);
        let key = key_of_described(
            shaders.iter().map(|s| (s.stage, s.hash.as_str())),
            described.as_deref().unwrap_or(""),
        );
        Self::with_key(shaders, graphics, key)
    }

    /// Creates a `Pending` reusing precomputed subtree hashes via `Described` when present.
    pub(crate) fn new_described(
        shaders: Vec<Arc<Shader>>,
        graphics: Option<Arc<GraphicsState>>,
        described: Option<&Described>,
    ) -> Pending {
        let named = shaders.iter().map(|s| (s.stage, s.hash.as_str()));
        let key = match described {
            Some(described) => described.key(named),
            None => key_of_described(named, ""),
        };
        Self::with_key(shaders, graphics, key)
    }

    fn with_key(shaders: Vec<Arc<Shader>>, graphics: Option<Arc<GraphicsState>>, key: String) -> Pending {
        Pending {
            shaders,
            graphics,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key,
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            dropped_once: AtomicBool::new(false),
            dropped_since: OnceLock::new(),
            base: None,
            culls: OnceLock::new(),
        }
    }

    /// What the quad mask variant of `base`'s host pipeline is made from
    /// (`super::quad_pipeline`): the same shaders and graphics state, and a key
    /// of its own.
    pub(crate) fn quad_of(base: &Arc<Pending>) -> Pending {
        Pending {
            shaders: base.shaders.clone(),
            graphics: None,
            queue_state: AtomicU8::new(NOT_QUEUED),
            made: OnceLock::new(),
            key: quad_key(&base.key),
            asked: AtomicU64::new(u64::MAX),
            warmed: AtomicBool::new(false),
            #[cfg(feature = "diagnostics")]
            dropped: Mutex::new(None),
            dropped_once: AtomicBool::new(false),
            dropped_since: OnceLock::new(),
            base: Some(base.clone()),
            culls: OnceLock::new(),
        }
    }

    /// What identifies it across runs ([`key_of`]).
    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    /// Makes the host pipeline, and keeps it if it is a compute pipeline,
    /// if a draw has asked for it or if it cannot be made (which is kept
    /// as the answer); a graphics pipeline nothing has asked for is
    /// released, its blob on disk, and stands as not queued again. That
    /// choice is made under the queue's lock, where a first ask queues it
    /// ([`start`]): an ask before the choice is seen by it, and one after
    /// finds the pipeline not queued.
    // --- Panic-Safe Worker Make ---
    /// Catches translator panics so workers recover and waiters on `DONE` never hang.
    fn make(&self) {
        self.catch_make(|| self.make_inner());
    }

    fn catch_make(&self, make: impl FnOnce()) {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)).is_ok() {
            return;
        }
        let (lock, done) = &DONE;
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let unavailable = if self.made.get().is_some() {
            matches!(self.made.get(), Some(None))
        } else {
            self.made.set(None).is_ok()
        };
        done.notify_all();
        tracing::error!(pipeline = %self.key, unavailable, "pipeline: making panicked");
    }

    fn make_inner(&self) {
        if self.made.get().is_some() {
            return;
        }
        if let Some(why) = left_out(&self.shaders) {
            tracing::info!(pipeline = %self.key, reason = why, "pipeline: left out");
            let _ = self.made.set(None);
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
            return;
        }
        let host = || match &self.base {
            None => HostPipeline::new(&self.shaders, self.graphics.as_deref(), false),
            Some(base) => {
                let made = HostPipeline::new(&self.shaders, base.graphics.as_deref(), true);
                if let Some(p) = &made {
                    tracing::debug!(shaders = ?self.shaders, pixel_stage_added = p.quad_stage, "quad mask variant: made");
                    #[cfg(feature = "diagnostics")]
                    crate::draw::quad_variant_made(p.quad_stage);
                }
                made
            }
        };
        // A graphics pipeline nothing has asked for is made only for its
        // blob (released below), so not at all when its blob is there
        // already (`super::blobs::unless_on_disk`): at a start after the
        // first, the listed ones were all read and created from their blobs
        // and released again, 102,687 in 43 to 47 s of the menu's hold
        // (two runs: 17 GB of blobs read). A draw asking for it
        // since makes it now; one asking later finds it released.
        // In resident mode an existing blob must still become a live D3D12
        // object during warmup, including for a quad-mask variant. Graphics
        // pipelines that draws asked for in earlier runs (`drawn-pipelines.txt`)
        // are also kept resident unless opted out or Windows commit headroom is low.
        let compute = self.computes();
        let keep_drawn = !compute && keep_drawn_pipeline(&self.key);
        // A quad mask variant is kept once made, under the same commit
        // guard as the drawn ones: the runs list a few hundred
        // (`super::created::note_quad`) and make them while the title is
        // held; released there, each was made again at its first draw, and
        // drawn whole with its base pipeline until then ([`ready`]), which
        // shows (dithered clouds flickering).
        let keep_quad = !compute && keeps_quad_variant(self.base.is_some(), DRAWN_COMMIT_LOW.load(Ordering::Relaxed));
        let keep_resident = compute || keep_quad || keep_graphics_pipelines() || keep_drawn;
        let warming = self.needs_blob_only(keep_resident);
        let (mut made, passed) = super::blobs::unless_on_disk(warming, host);
        if passed {
            if self.release_if_unasked(keep_resident) {
                let (lock, done) = &DONE;
                let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
                done.notify_all();
                return;
            }
            made = host();
        }
        if made.is_none() || !self.release_if_unasked(keep_resident) {
            let kept = if compute { &KEPT_COMPUTE } else { &KEPT_FOR_DRAWS };
            let prev = kept.fetch_add(u64::from(made.is_some()), Ordering::Relaxed);
            if (keep_drawn || keep_quad) && made.is_some() && (prev + 1).is_multiple_of(DRAWN_COMMIT_CHECK_STRIDE) {
                refresh_drawn_commit_guard();
            }
            let _ = self.made.set(made);
        } else {
            RELEASED.fetch_add(1, Ordering::Relaxed);
            drop(made);
        }
        {
            let (lock, done) = &DONE;
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            done.notify_all();
        }
        #[cfg(feature = "diagnostics")]
        if let Some((count, first, last)) = self.dropped.lock().unwrap_or_else(|e| e.into_inner()).take() {
            tracing::debug!(
                count,
                first,
                last,
                shaders = %self.named(),
                "pipeline: made after draws or dispatches with it were dropped while it was being made"
            );
        }
    }

    /// Leaves a disk-warmed pipeline available to be queued by its first
    /// draw. An ask racing the warmup observes this change under QUEUE.
    pub(super) fn release_if_unasked(&self, keep_resident: bool) -> bool {
        if keep_resident {
            return false;
        }
        let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if self.asked.load(Ordering::Relaxed) != u64::MAX {
            return false;
        }
        self.warmed.store(true, Ordering::Relaxed);
        self.queue_state.store(NOT_QUEUED, Ordering::Relaxed);
        true
    }

    pub(super) fn needs_blob_only(&self, keep_resident: bool) -> bool {
        !keep_resident && self.asked.load(Ordering::Relaxed) == u64::MAX
    }

    /// Whether it is a compute pipeline.
    fn computes(&self) -> bool {
        matches!(self.shaders.as_slice(), [only] if only.stage == "compute")
    }

    /// What the host driver compiles for it, one key per shader ([`Queue::pop`]):
    /// the shared container (never freed), and the low bit for a quad mask
    /// variant's pixel stage, which is a program of its own.
    fn stage_keys(&self) -> impl Iterator<Item = usize> + '_ {
        let quad = self.base.is_some();
        self.shaders
            .iter()
            .map(move |s| Arc::as_ptr(s) as usize | usize::from(quad && s.stage == "pixel"))
    }


    /// Whether it uses a one-shot bake pixel shader whose missed draw permanently zeroes skin/LUT targets.
    fn is_one_shot_bake(&self) -> bool {
        self.shaders.iter().any(|s| crate::draw::BAKE_PIXEL_SHADERS.contains(&s.hash.as_str()))
    }

    /// Whether this pipeline runs a culling/Hi-Z program that must never be dropped in live play.
    pub(crate) fn culls(&self) -> bool {
        *self.culls.get_or_init(|| {
            const NAMES: [&[u8]; 6] = [b"BatchCull", b"CullMeshlets", b"DepthPyramid", b"HiZ", b"Hzb", b"ResetCount"];
            self.shaders
                .iter()
                .any(|s| NAMES.iter().any(|n| s.container.windows(n.len()).any(|w| w == *n)))
        })
    }

    /// Whether what a draw or dispatch with it would have written can be
    /// lost for good when it is dropped ([`wait_lasting`]): a dispatch's
    /// results are read by later passes and frames, and the title's
    /// decoration bake draws its characters' skin once, while it loads.
    fn lasting(&self) -> bool {
        self.computes() || self.is_one_shot_bake()
    }

    /// Its shaders with the title's names for them, from their containers
    /// (diagnostics).
    #[cfg(feature = "diagnostics")]
    fn named(&self) -> String {
        let named: Vec<String> = self
            .shaders
            .iter()
            .map(|s| format!("{} {} {}", s.stage, s.hash, entry_name(&s.container).unwrap_or("?")))
            .collect();
        named.join(", ")
    }
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and a preformatted `GraphicsState::describe()` string.
pub(crate) fn key_of_described<'a>(
    shaders: impl Iterator<Item = (&'a str, &'a str)>,
    described: &str,
) -> String {
    let mut key = blake3::Hasher::new();
    for (stage, hash) in shaders {
        key.update(stage.as_bytes());
        key.update(hash.as_bytes());
    }
    key.update(described.as_bytes());
    key.finalize().to_hex()[..32].to_owned()
}

// --- Cached Pipeline Description Key Subtrees ---

/// Cached formatted `GraphicsState::describe()` text plus BLAKE3 right-subtree chaining
/// values indexed by shader-name prefix byte length.
pub(crate) struct Described {
    text: String,
    tails: RefCell<Vec<(usize, Vec<ChainingValue>)>>,
}

impl Described {
    pub(crate) fn new(text: String) -> Self {
        Self { text, tails: RefCell::new(Vec::new()) }
    }

    /// Computes [`key_of_described`] of `shaders` and `self.text` using cached right subtrees.
    pub(crate) fn key<'a>(&self, shaders: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> String {
        let text = self.text.as_bytes();
        let names: usize = shaders.clone().map(|(stage, hash)| stage.len() + hash.len()).sum();
        if names >= blake3::CHUNK_LEN || names + text.len() <= blake3::CHUNK_LEN {
            return key_of_described(shaders, &self.text);
        }
        let mut tails = self.tails.borrow_mut();
        let at = tails.iter().position(|(n, _)| *n == names).unwrap_or_else(|| {
            tails.push((names, right_subtrees(names, text)));
            tails.len() - 1
        });
        let mut first = blake3::Hasher::new();
        for (stage, hash) in shaders {
            first.update(stage.as_bytes());
            first.update(hash.as_bytes());
        }
        first.update(&text[..blake3::CHUNK_LEN - names]);
        let mut left = first.finalize_non_root();
        let (root, below) = tails[at].1.split_first().expect("more than one chunk");
        for right in below.iter().rev() {
            left = merge_subtrees_non_root(&left, right, Mode::Hash);
        }
        merge_subtrees_root(&left, root, Mode::Hash).to_hex()[..32].to_owned()
    }
}

/// Computes right-subtree chaining values from root down to chunk 1 for inputs > 1 chunk.
fn right_subtrees(names: usize, text: &[u8]) -> Vec<ChainingValue> {
    let mut rights = Vec::new();
    let mut len = names + text.len();
    while len > blake3::CHUNK_LEN {
        let left = left_subtree_len(len as u64) as usize;
        let mut right = blake3::Hasher::new();
        right.set_input_offset(left as u64);
        right.update(&text[left - names..len - names]);
        rights.push(right.finalize_non_root());
        len = left;
    }
    rights
}

/// What identifies a title pipeline across runs: its shaders, by stage and
/// container hash, and all its graphics state holds.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn key_of<'a>(shaders: impl Iterator<Item = (&'a str, &'a str)>, graphics: Option<&GraphicsState>) -> String {
    let described = graphics.map(GraphicsState::describe);
    key_of_described(shaders, described.as_deref().unwrap_or(""))
}

/// The title's name of a shader (`PS_<name>_<hash>_Wrapped`), as its
/// container holds it (diagnostics).
#[cfg(feature = "diagnostics")]
fn entry_name(container: &[u8]) -> Option<&str> {
    const END: &[u8] = b"_Wrapped";
    let end = container.windows(END.len()).position(|w| w == END)? + END.len();
    let start = container[..end]
        .iter()
        .rposition(|b| !(b.is_ascii_alphanumeric() || *b == b'_'))
        .map_or(0, |i| i + 1);
    std::str::from_utf8(&container[start..end]).ok()
}

/// A draw or dispatch with `p` was dropped while it was being made
/// (diagnostics): its first such drop is said at once, with the shaders'
/// names; how many there were, and in which frames, when it is made. (The
/// frame lines' counts of drops by reason cover one second in five.)
#[cfg(feature = "diagnostics")]
pub(crate) fn note_dropped(p: &Pending) {
    let frame = crate::frame::current();
    let mut dropped = p.dropped.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((count, _, last)) = dropped.as_mut() {
        *count += 1;
        *last = frame;
        return;
    }
    *dropped = Some((1, frame, frame));
    drop(dropped);
    tracing::debug!(
        frame,
        lasting = p.lasting(),
        shaders = %p.named(),
        "pipeline: a draw or dispatch dropped while it is being made (the first with this pipeline)"
    );
}

/// Why a pipeline has no host pipeline (diagnostics): its shaders that do
/// not translate, else "refused" or "being made"; `None` if it has one.
#[cfg(feature = "diagnostics")]
pub(crate) fn missing(p: &Pending) -> Option<String> {
    match p.made.get() {
        Some(Some(_)) => None,
        None => Some("being made".into()),
        Some(None) => {
            let failed: Vec<String> = p
                .shaders
                .iter()
                .filter(|s| matches!(s.translated.get(), Some(None)))
                .map(|s| format!("{} {}", s.stage, s.hash))
                .collect();
            Some(if failed.is_empty() {
                format!("refused {:?}", p.shaders)
            } else {
                failed.join(" + ")
            })
        }
    }
}

static KEEP_GRAPHICS_PIPELINES: OnceLock<bool> = OnceLock::new();

// The resident gameplay run reached about 65 GiB of process private commit.
// Warn about comparable workloads at startup without imposing a hard limit.
const STARTUP_COMMIT_HEADROOM_BYTES: u64 = 64 << 30;
const LOW_COMMIT_HEADROOM_BYTES: u64 = 8 << 30;
/// Stop retaining additional previously-drawn graphics pipelines once Windows
/// commit headroom drops below 4 GiB so 16-32 GiB PCs cannot OOM.
const DRAWN_LOW_COMMIT_HEADROOM_BYTES: u64 = 4 << 30;
const DRAWN_COMMIT_CHECK_STRIDE: u64 = 64;
const COMMIT_SAMPLE_INTERVAL: Duration = Duration::from_secs(30);

static DRAWN_COMMIT_LOW: AtomicBool = AtomicBool::new(false);
static DRAWN_COMMIT_WARNED: AtomicBool = AtomicBool::new(false);

fn parse_keep_drawn_pipelines(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no")
    })
}

fn keep_drawn_pipelines_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let preload = mivc_core::env_os("MIVC_PRELOAD").is_some_and(|v| v != "0");
        !preload && parse_keep_drawn_pipelines(mivc_core::env("MIVC_KEEP_DRAWN_PIPELINES").ok().as_deref())
    })
}

fn drawn_commit_headroom_low(headroom_bytes: u64) -> bool {
    headroom_bytes < DRAWN_LOW_COMMIT_HEADROOM_BYTES
}

/// Retention paused at [`DRAWN_LOW_COMMIT_HEADROOM_BYTES`] resumes once the
/// headroom is back above this, so it does not flap around the floor.
/// Before, the pause lasted for the rest of the run: variants released
/// while it held were made again at each first draw, and drawn with their
/// base pipeline until then (pixelated outlines) even after the commit
/// was freed.
const DRAWN_RESUME_COMMIT_HEADROOM_BYTES: u64 = 6 << 30;

/// Whether retention is paused after a sample of `headroom_bytes`, given
/// whether it was paused (`low`).
fn next_drawn_commit_low(low: bool, headroom_bytes: u64) -> bool {
    if low {
        headroom_bytes < DRAWN_RESUME_COMMIT_HEADROOM_BYTES
    } else {
        drawn_commit_headroom_low(headroom_bytes)
    }
}

fn refresh_drawn_commit_guard() {
    if let Some(commit) = SystemCommit::sample() {
        apply_drawn_commit_guard(&commit);
    }
}

/// Pauses or resumes drawn-pipeline and quad mask variant retention after
/// a sample of the Windows commit.
fn apply_drawn_commit_guard(commit: &SystemCommit) {
    let was = DRAWN_COMMIT_LOW.load(Ordering::Relaxed);
    let low = next_drawn_commit_low(was, commit.headroom());
    if low == was {
        return;
    }
    DRAWN_COMMIT_LOW.store(low, Ordering::Relaxed);
    if low {
        if !DRAWN_COMMIT_WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                used_mib = commit.used >> 20,
                limit_mib = commit.limit >> 20,
                headroom_mib = commit.headroom() >> 20,
                floor_mib = DRAWN_LOW_COMMIT_HEADROOM_BYTES >> 20,
                "pipelines: Windows commit headroom fell below 4 GiB; pausing drawn-pipeline and quad mask variant retention to avoid OOM"
            );
        } else {
            tracing::info!(
                headroom_mib = commit.headroom() >> 20,
                "pipelines: Windows commit headroom fell below 4 GiB again; retention paused"
            );
        }
    } else {
        tracing::info!(
            used_mib = commit.used >> 20,
            limit_mib = commit.limit >> 20,
            headroom_mib = commit.headroom() >> 20,
            resume_mib = DRAWN_RESUME_COMMIT_HEADROOM_BYTES >> 20,
            "pipelines: Windows commit headroom is back; resuming drawn-pipeline and quad mask variant retention"
        );
    }
}

fn drawn_set() -> &'static std::collections::HashSet<String> {
    static DRAWN: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
    DRAWN.get_or_init(|| {
        refresh_drawn_commit_guard();
        let drawn = super::created::drawn();
        tracing::info!(
            count = drawn.len(),
            "pipelines: graphics pipelines draws asked for in earlier runs are kept resident (MIVC_KEEP_DRAWN_PIPELINES=0 to disable)"
        );
        drawn
    })
}

fn drawn_before(key: &str) -> bool {
    drawn_set().contains(key)
}

fn dispatched_set() -> &'static std::collections::HashSet<String> {
    static DISPATCHED: OnceLock<std::collections::HashSet<String>> = OnceLock::new();
    DISPATCHED.get_or_init(|| {
        let dispatched = super::created::dispatched();
        tracing::info!(
            count = dispatched.len(),
            "pipelines: compute pipelines dispatches asked for in earlier runs are pre-queued"
        );
        dispatched
    })
}

fn dispatched_before(key: &str) -> bool {
    dispatched_set().contains(key)
}

fn preload_all_enabled() -> bool {
    mivc_core::env_os("MIVC_PRELOAD").is_some_and(|v| v != "0")
}

fn has_used_history() -> bool {
    !drawn_set().is_empty() || !dispatched_set().is_empty()
}

fn should_queue_only_used_in_hold(preload_all: bool, has_history: bool) -> bool {
    !preload_all && has_history
}

/// Whether a quad mask variant is kept resident once made: yes, unless the
/// Windows commit headroom fell below the drawn-pipeline floor
/// ([`refresh_drawn_commit_guard`]), which pauses this retention as it does
/// the drawn pipelines'.
fn keeps_quad_variant(is_quad_variant: bool, commit_low: bool) -> bool {
    is_quad_variant && !commit_low
}

fn keep_drawn_pipeline(key: &str) -> bool {
    keep_drawn_pipelines_enabled() && !DRAWN_COMMIT_LOW.load(Ordering::Relaxed) && drawn_before(key)
}

/// Sets the startup policy before any host pipelines are created.
pub fn configure_graphics_pipeline_residency(keep: bool) {
    if KEEP_GRAPHICS_PIPELINES.set(keep).is_ok() {
        tracing::info!(keep_graphics_pipelines = keep, "pipelines: graphics pipeline residency");
        if keep {
            if let Some(commit) = SystemCommit::sample() {
                commit.report(STARTUP_COMMIT_HEADROOM_BYTES, "startup");
            } else {
                tracing::warn!("resident graphics pipelines: could not read Windows system commit");
            }
        }
    }
}

fn keep_graphics_pipelines() -> bool {
    KEEP_GRAPHICS_PIPELINES.get().copied().unwrap_or(false)
}

struct SystemCommit {
    used: u64,
    limit: u64,
}

impl SystemCommit {
    fn sample() -> Option<Self> {
        use windows_sys::Win32::System::ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION};
        let size = size_of::<PERFORMANCE_INFORMATION>() as u32;
        let mut info = PERFORMANCE_INFORMATION {
            cb: size,
            ..Default::default()
        };
        // SAFETY: the buffer and its size describe a writable PERFORMANCE_INFORMATION.
        if unsafe { K32GetPerformanceInfo(&mut info, size) } == 0 || info.PageSize == 0 || info.CommitLimit == 0 {
            return None;
        }
        Some(Self {
            used: (info.CommitTotal as u64).saturating_mul(info.PageSize as u64),
            limit: (info.CommitLimit as u64).saturating_mul(info.PageSize as u64),
        })
    }

    fn headroom(&self) -> u64 {
        self.limit.saturating_sub(self.used)
    }

    fn report(&self, threshold: u64, phase: &str) {
        let used_mib = self.used >> 20;
        let limit_mib = self.limit >> 20;
        let headroom_mib = self.headroom() >> 20;
        if self.headroom() < threshold {
            tracing::warn!(
                phase, used_mib, limit_mib, headroom_mib,
                warning_below_mib = threshold >> 20,
                "resident graphics pipelines: Windows commit headroom is low. Close other apps, check the Windows page file, or disable pipeline retention and restart."
            );
        } else {
            tracing::info!(phase, used_mib, limit_mib, headroom_mib, "resident graphics pipelines: Windows system commit");
        }
    }
}

/// Graphics pipelines kept for draws, including those retained at warmup, compute
/// pipelines (all kept), and the graphics pipelines released as soon as
/// made because nothing had asked ([`Pending::make`]).
static KEPT_FOR_DRAWS: AtomicU64 = AtomicU64::new(0);
static KEPT_COMPUTE: AtomicU64 = AtomicU64::new(0);
static RELEASED: AtomicU64 = AtomicU64::new(0);

/// Signalled whenever a worker has made a pipeline.
static DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// Waiting allowed per title frame, over all threads.
const WAIT_BUDGET: Duration = Duration::from_millis(500);

/// Pipelines queued and not made yet.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Pipelines queued and not made yet (for the frame line).
pub(crate) fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// The host pipeline if it is made (or is made within the frame's budget);
/// queues it on first use.
pub(crate) fn ready(p: &Arc<Pending>) -> Option<&HostPipeline> {
    if let Some(ready) = p.made.get()
        && p.asked.load(Ordering::Relaxed) != u64::MAX
    {
        return ready.as_ref();
    }
    let frame = crate::frame::current();
    if p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.asked.compare_exchange(u64::MAX, frame, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    {
        if let Some(base) = &p.base {
            // The next start makes the variant with its pipeline ([`listed`]).
            super::created::note_quad(&base.key);
        }
        if p.computes() {
            super::created::note_dispatched(&p.key);
        } else {
            // The next start keeps it resident once made ([`drawn_before`]).
            super::created::note_drawn(&p.key);
        }
    }
    if p.made.get().is_none() {
        start(p, REQUESTED);
        match budgeted_wait(
            p.lasting(),
            p.base.is_some(),
            !may_drop(p),
            pipeline_wait_budget(),
            quad_variant_waits(),
        ) {
            BudgetedWait::SkipQuadVariant => {
                // `quad_mask` variant: `draw::State::quad_pipeline` seamlessly falls
                // back to its base pipeline while workers build it asynchronously.
            }
            BudgetedWait::Wait(budget) => {
                wait_budgeted(p, frame, budget);
                if p.made.get().is_none() {
                    // This pipeline has now lost a draw to the budget once;
                    // the next ask waits in full, so an unknown one-time
                    // draw can only be lost once, never forever.
                    p.dropped_once.store(true, Ordering::Relaxed);
                    let _ = p.dropped_since.get_or_init(Instant::now);
                }
            }
            BudgetedWait::DefaultPath => {
                let blob_on_disk = !p.computes() && super::blobs::has_on_disk(&p.key);
                let has_heartbeat = HEARTBEAT.load(Ordering::Relaxed) != 0;
                match wait_policy(p.is_one_shot_bake(), p.computes(), waits_for_all(), blob_on_disk, has_heartbeat) {
                    WaitPolicy::WaitFor => wait_for(p, frame),
                    WaitPolicy::BudgetedThenLasting => {
                        let cap = if p.lasting() {
                            lasting_budget_now(p, frame)
                        } else {
                            WAIT_BUDGET
                        };
                        if p.lasting() && cap < WAIT_BUDGET {
                            if p.asked.load(Ordering::Relaxed) == frame {
                                wait_lasting_capped(p, frame, cap);
                            } else {
                                wait_budgeted(p, frame, cap);
                            }
                        } else {
                            wait(p, frame);
                            if p.made.get().is_none() && p.lasting() && p.asked.load(Ordering::Relaxed) == frame {
                                wait_lasting_capped(p, frame, cap);
                            }
                        }
                    }
                }
            }
        }
    }
    p.made.get()?.as_ref()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BudgetedWait {
    SkipQuadVariant,
    Wait(Duration),
    DefaultPath,
}

/// A quad mask variant that is not lasting is never waited for unless
/// `MIVC_QUAD_VARIANT_WAIT=1` ([`quad_variant_waits`]), with or without a
/// wait budget: its draw has the base pipeline meanwhile
/// (`draw::State::quad_pipeline`). A lasting one (its pixel program bakes
/// into a target kept across frames) keeps the default wait: drawn whole
/// there, the pixels the mask leaves out would stay.
fn budgeted_wait(
    lasting: bool,
    is_quad_variant: bool,
    dropped_once: bool,
    budget: Option<Duration>,
    quad_variant_waits: bool,
) -> BudgetedWait {
    if lasting {
        return BudgetedWait::DefaultPath;
    }
    if is_quad_variant && !quad_variant_waits {
        return BudgetedWait::SkipQuadVariant;
    }
    match budget {
        Some(_) if !lasting && is_quad_variant => BudgetedWait::SkipQuadVariant,
        Some(d) if !lasting && !dropped_once => BudgetedWait::Wait(d),
        _ => BudgetedWait::DefaultPath,
    }
}

/// Whether a draw waits for its quad mask variant (`Pending::quad_of`)
/// being made, `MIVC_QUAD_VARIANT_WAIT=1` (the earlier behaviour). By
/// default it does not: a variant not made yet is made on the thread that
/// waits for it, the title's, a graphics compile of up to 2.7 s in one run
/// at sea with the whole frame held. Drawn with its base pipeline meanwhile,
/// the draw covers the pixels the mask would leave out, for the frames until
/// the workers have made the variant.
fn quad_variant_waits() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = mivc_core::env("MIVC_QUAD_VARIANT_WAIT").as_deref() == Ok("1");
        if on {
            tracing::info!("pipelines: draws wait for their quad mask variant being made (MIVC_QUAD_VARIANT_WAIT)");
        }
        on
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitPolicy {
    WaitFor,
    BudgetedThenLasting,
}

fn wait_policy(
    is_bake: bool,
    is_compute: bool,
    waits_all: bool,
    blob_on_disk: bool,
    has_heartbeat: bool,
) -> WaitPolicy {
    if is_bake || waits_all || (!is_compute && blob_on_disk && has_heartbeat) {
        WaitPolicy::WaitFor
    } else {
        WaitPolicy::BudgetedThenLasting
    }
}

/// Whether a draw with `p` may still be dropped by a budgeted wait: before its first drop, and after it until the
/// pipeline is made while smooth compiles are on ([`smooth`]), unless `MIVC_PIPELINE_DROP_MS` caps that window
/// (0: only once). A pipeline whose load the driver turns into a compile (up to a second each on AMD, and much
/// longer on a first run) is made by the workers meanwhile, and its draws pop in instead of the frame stopping.
fn may_drop(p: &Pending) -> bool {
    static WINDOW: OnceLock<Option<Duration>> = OnceLock::new();
    let window = *WINDOW.get_or_init(|| {
        let ms = mivc_core::env("MIVC_PIPELINE_DROP_MS").ok().and_then(|v| v.trim().parse::<u64>().ok());
        ms.map(Duration::from_millis)
    });
    if !p.dropped_once.load(Ordering::Relaxed) {
        return true;
    }
    smooth() && p.dropped_since.get().is_some_and(|t| window.is_none_or(|w| t.elapsed() < w))
}

/// Smooth compiles for `asked` (`MIVC_PIPELINE_SMOOTH`): `1` on, `0` off, else on for an AMD host.
fn smooth_for(asked: Option<&str>, amd: bool) -> bool {
    match asked.map(str::trim) {
        Some("1") => true,
        Some("0") => false,
        _ => amd,
    }
}

/// Smooth compiles: draws the title repeats every frame wait at most the frame budget (8 ms unless
/// `MIVC_PIPELINE_WAIT_MS` says), then are dropped for that frame and pop in once made. Work the title does
/// once (lasting pipelines) still waits. On by default on AMD, whose driver compiles took up to 75 s each on a
/// first run of an RX 6700 XT and held every frame; `MIVC_PIPELINE_SMOOTH=0` turns it off, `1` on elsewhere.
fn smooth() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let amd = crate::host::host().is_some_and(|h| h.is_amd());
        let on = smooth_for(mivc_core::env("MIVC_PIPELINE_SMOOTH").ok().as_deref(), amd);
        if on {
            tracing::info!(amd, "mivc: pipelines: smooth compiles (MIVC_PIPELINE_SMOOTH): no long waits, pop-in instead");
        }
        on
    })
}

#[cfg(test)]
mod smooth_tests {
    #[test]
    fn smooth_compiles_are_on_for_amd_unless_turned_off() {
        assert!(super::smooth_for(None, true));
        assert!(!super::smooth_for(None, false));
        assert!(!super::smooth_for(Some("0"), true));
        assert!(super::smooth_for(Some("1"), false));
    }
}

fn parse_wait_budget(raw: Option<&str>) -> Option<Duration> {
    let ms = raw?.trim().parse::<u64>().ok()?;
    (ms > 0).then(|| Duration::from_millis(ms))
}

/// Opt-in per-frame wait budget (`MIVC_PIPELINE_WAIT_MS=<ms>`) for
/// non-lasting graphics pipelines. Unset or 0 keeps the default wait path.
fn pipeline_wait_budget() -> Option<Duration> {
    static BUDGET: OnceLock<Option<Duration>> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        // Smooth compiles with no budget asked: 8 ms a frame.
        let budget = parse_wait_budget(mivc_core::env("MIVC_PIPELINE_WAIT_MS").ok().as_deref())
            .or_else(|| smooth().then(|| Duration::from_millis(8)));
        if let Some(d) = budget {
            tracing::info!(
                budget_ms = d.as_millis() as u64,
                "pipelines: graphics pipelines use a per-frame wait budget (MIVC_PIPELINE_WAIT_MS)"
            );
        }
        budget
    })
}

/// Whether a draw or dispatch whose pipeline is being made waits for it,
/// however long that takes: nothing is dropped for a pipeline that is
/// being made. On where the title's watchdog can be fed
/// ([`feed_watchdog_at`]: this build of the title); otherwise the frame's
/// budget ([`wait`]) and the waits past it ([`wait_lasting`]).
///
/// Two cold runs dropped the first frames of work the title
/// sets up once and then carries from frame to frame (hair strands, the
/// sky's and the lights' caches), and stayed wrong minutes after every
/// pipeline was made (hair broken, the scene darker); a warm run,
/// same build, dropped almost nothing and was right. A warm run's late
/// pipeline is rare (18 first drops in all of it) and costs one load or
/// compile (a tenth of a second mostly; graphics ones are made on the
/// waiting thread), so it is waited for too.
fn waits_for_all_when(heartbeat: usize, hold_enabled: bool) -> bool {
    heartbeat != 0 && hold_enabled
}

fn waits_for_all() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = waits_for_all_when(HEARTBEAT.load(Ordering::Relaxed), hold_pipelines_enabled());
        tracing::info!(
            on,
            "pipelines: draws and dispatches wait for every pipeline being made, however long (where the title's \
             watchdog is fed)"
        );
        on
    })
}

/// The title's watchdog heartbeat (0: not known for this build).
static HEARTBEAT: AtomicUsize = AtomicUsize::new(0);

/// The title's watchdog heartbeat is at `at` (`mivc_loader::watchdog_heartbeat`).
pub(crate) fn feed_watchdog_at(at: usize) {
    HEARTBEAT.store(at, Ordering::Relaxed);
    feeder();
}

/// Whether the watchdog is fed for the whole run and not only while a title
/// thread waits for a pipeline: with GPU-based validation on
/// (`MIVC_D3D12_GBV` with the debug layer; `crate::host`). Validation
/// patches every shader, a pipeline's first use then takes a third of a
/// second to a second with no title thread in [`wait_for`], and the
/// world's first frame outlasts the watchdog's 30 seconds (one run
/// was ended by the watchdog). A frame's time under validation
/// says nothing the watchdog should judge.
fn feeds_always() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        mivc_core::env_os("MIVC_D3D12_DEBUG").is_some()
            && mivc_core::env_os("MIVC_D3D12_GBV").is_some()
    })
}

/// Title threads waiting in [`wait_for`] now.
static IN_WAIT: AtomicU64 = AtomicU64::new(0);

/// A stretch of time in which title threads waited for pipelines
/// ([`wait_for`]), from the first wait to the last one's end with less
/// than a second between waits.
struct Episode {
    began: Instant,
    frame: u64,
    /// Library loads and compiles so far when it began, and those made by
    /// title threads ([`MADE_HERE`]).
    made: u64,
    here: u64,
    waits: u64,
    longest: Duration,
    /// When the last wait ended (`None` while one is under way).
    ended: Option<Instant>,
    /// When it was last said while under way ([`tell_episode`]).
    told: Option<Instant>,
}

static EPISODE: Mutex<Option<Episode>> = Mutex::new(None);

/// Library loads and compiles so far.
fn made_so_far() -> u64 {
    super::blobs::MADE.load(Ordering::Relaxed) + super::blobs::LOADED.load(Ordering::Relaxed)
}

/// Episodes under a second, and their milliseconds (said in the
/// "host pipelines: all made" line).
static SHORT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Every microsecond a title thread spent in a pipeline wait scope, sampled
/// or not, including time in a compile past the frame's budget. Sequential
/// waits for one draw add up; the scopes do not nest.
static BLOCKED_US: AtomicU64 = AtomicU64::new(0);

/// [`BLOCKED_US`] in ms, for the log.
fn blocked_ms() -> f64 {
    BLOCKED_US.load(Ordering::Relaxed) as f64 / 1e3
}

/// Waits for `p` until it is made: on this thread if no worker has taken
/// it, else until the worker is done. The watchdog is fed meanwhile
/// ([`feeder`]).
///
/// A compute pipeline is made here too, not put at the front of the queue
/// for a worker: in one cold run a thread that waited hid the title's next
/// dispatch, so one pipeline was made at a time (240 compute
/// pipelines, one or two in flight, 7 of the 8 workers idle). With every
/// pipeline queued at creation ([`created`]) the workers are all busy, and
/// a pipeline put at the front waited for one of them to come free; made
/// here, the title's next need is a compiler of its own beside the
/// workers. (The budgeted waits leave compute to the workers: a compile
/// can take many seconds, and those waits can end.)
fn wait_for(p: &Arc<Pending>, frame: u64) {
    let _zone = mivc_tracy::zone!("pipeline: wait until made");
    feeder();
    if IN_WAIT.fetch_add(1, Ordering::Relaxed) == 0 {
        let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
        match episode.as_mut() {
            Some(e) => e.ended = None,
            None => {
                *episode = Some(Episode {
                    began: Instant::now(),
                    frame,
                    made: made_so_far(),
                    here: MADE_HERE.load(Ordering::Relaxed),
                    waits: 0,
                    longest: Duration::ZERO,
                    ended: None,
                    told: None,
                })
            }
        }
    }
    let started = Instant::now();
    let here = claim(p);
    if here {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineMake, frame);
        make_here(p);
    } else {
        let _noted = crate::stall::doing(crate::stall::Doing::PipelineWait, frame);
        let (lock, done) = &DONE;
        let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut said = Duration::from_secs(60);
        while p.made.get().is_none() {
            held = done.wait_timeout(held, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            if started.elapsed() >= said {
                said *= 2;
                tracing::warn!(
                    s = started.elapsed().as_secs(),
                    being_made = waiting(),
                    shaders = ?p.shaders,
                    "pipeline: a draw or dispatch is still waiting for it"
                );
            }
        }
    }
    let waited = started.elapsed();
    BLOCKED_US.fetch_add(waited.as_micros() as u64, Ordering::Relaxed);
    if long_in_play(waited, holding_input()) {
        // Said for the first 16 and then at each power of two: which pipeline
        // a frame of the world stood for, and whether this thread made it.
        static SAID: AtomicU64 = AtomicU64::new(0);
        let nth = SAID.fetch_add(1, Ordering::Relaxed) + 1;
        if nth <= 16 || nth.is_power_of_two() {
            let (from_blob, compiled) = super::blobs::in_play_counts();
            tracing::info!(
                ms = waited.as_millis() as u64,
                made_by_this_thread = here,
                compute = p.computes(),
                lasting = p.lasting(),
                shaders = ?p.shaders,
                nth,
                created_in_play = from_blob.n + compiled.n,
                created_in_play_from_blob = from_blob.n,
                from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
                from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
                created_in_play_compiled = compiled.n,
                compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
                compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
                blocked_ms_total = format_args!("{:.3}", blocked_ms()),
                "pipeline: a draw or dispatch waited for its pipeline in play"
            );
        }
    }
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = episode.as_mut() {
        e.waits += 1;
        e.longest = e.longest.max(waited);
        if IN_WAIT.fetch_sub(1, Ordering::Relaxed) == 1 {
            e.ended = Some(Instant::now());
        }
    } else {
        IN_WAIT.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A wait for a pipeline long enough to be seen as a hitch.
const LONG_WAIT: Duration = Duration::from_millis(250);

/// Whether a wait of `waited` is said in the log ([`wait_for`]): a long one
/// once the title has its input (while it is held at its menu every draw
/// waits for the pipelines being made, and the count across the top says so).
fn long_in_play(waited: Duration, holding: bool) -> bool {
    !holding && waited >= LONG_WAIT
}

/// Ends the episode if no wait is under way and the last ended a second
/// ago or more: said in a line if it took a second or more.
fn end_episode() {
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_ref() else { return };
    let Some(ended) = e.ended else { return };
    if IN_WAIT.load(Ordering::Relaxed) != 0 || ended.elapsed() < Duration::from_secs(1) {
        return;
    }
    let took = ended.duration_since(e.began);
    if took >= Duration::from_secs(1) {
        let (from_blob, compiled) = super::blobs::in_play_counts();
        tracing::debug!(
            frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
            first_frame = e.frame,
            s = format_args!("{:.1}", took.as_secs_f64()),
            pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
            created_in_play = from_blob.n + compiled.n,
            created_in_play_from_blob = from_blob.n,
            from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
            from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
            created_in_play_compiled = compiled.n,
            compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
            compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
            blocked_ms_total = format_args!("{:.3}", blocked_ms()),
            waits = e.waits,
            longest_s = format_args!("{:.1}", e.longest.as_secs_f64()),
            still_being_made = waiting(),
            "pipelines: title threads waited for pipelines being made"
        );
    } else {
        SHORT[0].fetch_add(1, Ordering::Relaxed);
        SHORT[1].fetch_add(took.as_millis() as u64, Ordering::Relaxed);
    }
    *episode = None;
}

/// Says an episode under way every 30 s (its end is said by
/// [`end_episode`]; in one run it never ended, and no single wait reached
/// the minute that [`wait_for`] warns at): how long so far, the pipelines
/// made meanwhile (by anyone: loaded or compiled), and who is making what.
fn tell_episode() {
    const EVERY: Duration = Duration::from_secs(30);
    let mut episode = EPISODE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(e) = episode.as_mut() else { return };
    if e.told.unwrap_or(e.began).elapsed() < EVERY {
        return;
    }
    e.told = Some(Instant::now());
    let workers = WORKERS.load(Ordering::Relaxed);
    let busy = BUSY.load(Ordering::Relaxed);
    tracing::debug!(
        s = e.began.elapsed().as_secs(),
        first_frame = e.frame,
        frames_begun_meanwhile = crate::frame::current().saturating_sub(e.frame),
        pipelines_made_meanwhile = made_so_far().saturating_sub(e.made),
        made_by_title_threads = MADE_HERE.load(Ordering::Relaxed).saturating_sub(e.here),
        waits_ended = e.waits,
        title_threads_waiting = IN_WAIT.load(Ordering::Relaxed),
        title_threads_making = HERE_NOW.load(Ordering::Relaxed),
        workers_making = busy,
        workers_idle = workers.saturating_sub(busy),
        being_made = waiting(),
        "pipelines: title threads are waiting for pipelines being made (every 30 s while it lasts)"
    );
}

/// Starts, once, the thread that feeds the title's watchdog twice a second
/// while pipelines are queued or being made ([`WAITING`]) or a title thread
/// waits for one, or all the time ([`feeds_always`]) (its heartbeat changes,
/// as when the title advances: the watchdog ends the title after 30 seconds
/// without a change), and ends the wait episodes ([`end_episode`]).
///
/// While the queue is not empty, and not only while a title thread waits
/// in here: at its start the title maps its memory pool for some hundred
/// frames' worth of time without ending a frame, in no call of ours, and
/// that stretch grows with what the workers compile beside it (2.3 s with
/// every pipeline loaded from its blob in one run; with the blobs refused
/// and compiled anew, 88 s in another, and three more were ended by
/// the watchdog 30 s into it with no wait of ours under way).
fn feeder() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new().name("mivc-watchdog-feed".into()).spawn(|| {
            let mut fed = false;
            loop {
                std::thread::sleep(Duration::from_millis(500));
                let at = HEARTBEAT.load(Ordering::Relaxed);
                if at != 0
                    && (WAITING.load(Ordering::Relaxed) != 0
                        || IN_WAIT.load(Ordering::Relaxed) != 0
                        || AT_PHASES.load(Ordering::Relaxed)
                        || feeds_always())
                {
                    // SAFETY: the heartbeat of this build of the title
                    // (`mivc_loader::watchdog_heartbeat`), an aligned
                    // 8-byte value in its mapped data; the title only
                    // stores times there and compares them.
                    unsafe { (*(at as *const AtomicU64)).fetch_add(1, Ordering::Relaxed) };
                    FEEDS.fetch_add(1, Ordering::Relaxed);
                    if !fed {
                        fed = true;
                        if feeds_always() {
                            tracing::info!("title's watchdog: fed for the whole run (GPU-based validation is on)");
                        } else {
                            tracing::info!("title's watchdog: fed while pipelines are being made");
                        }
                    }
                }
                end_episode();
                tell_episode();
            }
        });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "title's watchdog: no thread to feed it");
        }
    });
}

/// Times the watchdog was fed ([`feeder`]).
static FEEDS: AtomicU64 = AtomicU64::new(0);

/// The waits past the frame's budget ([`wait_lasting`]) go only to work
/// the title asks for once (as first made they did not):
///
/// - Only in the frame a pipeline is first asked for. A program the title
///   runs every frame asks again in the next one and loses one frame's
///   output; one it runs once has no next frame. At world entry in one cold run
///   753 pipelines' lasting work and 562 others
///   were dropped in one frame; "made after drops" showed most of them
///   running every frame (CS_ComputeImposterTransform: 16,294 dispatches
///   dropped over 54 frames), and 15 of the 17 waits were lost, at
///   4 s a frame, until the 60 s the run had were gone.
/// - The pipeline waited for goes to the front of the queue: it waited
///   behind the 1,145 asked for before it, which a 4 s wait cannot outlast.
/// - In place of 60 s per run: waits bank a quarter of the time that
///   passes, up to this, so later once-work (a character baked as it
///   streams in) still finds some, and frames are held for no more than a
///   quarter of any long stretch.
const LASTING_BANK: Duration = Duration::from_secs(8);

/// Puts `p`, asked for and not taken by a worker yet, at the front of the queue.
fn bump(p: &Arc<Pending>) {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if p.queue_state.load(Ordering::Relaxed) == REQUESTED {
        // The entry further back is passed over once a worker has taken it.
        queue.requested.push_front(p.clone());
    }
}

/// A draw or dispatch keeps what it would write when its pipeline is still
/// being made:
///
/// - A graphics pipeline no worker has taken yet is made by the title's
///   thread that waits for it, within the frame's wait ([`wait`]), not
///   behind the queued ones. In one run the workers were
///   at the compute programs a change had made new (1,757 queued), and the
///   decoration bake's first draw (`PS_BakeDecorations`) waited
///   its 500 ms for one of them to come free and was dropped: its pipeline
///   was made 0.8 s after its first bind, the driver's part in 11 ms.
///   Graphics pipelines took a driver at most 2.1 s in those runs
///   (90% under 0.45 s); compute pipelines up to 14 s (90% under 2.6 s),
///   and are left to the workers.
/// - A draw or dispatch whose loss lasts ([`Pending::lasting`]) waits on
///   past the frame's wait ([`wait_lasting`]).
///
/// Takes `p` from the queue for the calling thread to make, if it is queued
/// and no worker has taken it ([`Queue::pop`] passes it over then); whether
/// it did.
fn claim(p: &Pending) -> bool {
    let _queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    let state = p.queue_state.load(Ordering::Relaxed);
    if state != QUEUED && state != REQUESTED {
        return false;
    }
    p.queue_state.store(MAKING, Ordering::Relaxed);
    true
}

/// Makes `p` on this thread ([`claim`]ed): counted as a worker counts it,
/// and the last one made says the queue ran out as a worker would (in one run
/// title threads made the last ones of world entry, and the "all
/// made" line after it never came).
/// Its creation is counted towards the in-play split
/// ([`super::blobs::in_play`]).
fn make_here(p: &Pending) {
    HERE_NOW.fetch_add(1, Ordering::Relaxed);
    super::blobs::in_play(|| p.make());
    HERE_NOW.fetch_sub(1, Ordering::Relaxed);
    MADE_HERE.fetch_add(1, Ordering::Relaxed);
    finished();
}

/// Pipelines made by the title's threads that waited for them ([`claim`]).
static MADE_HERE: AtomicU64 = AtomicU64::new(0);
/// Title threads making a pipeline now ([`make_here`]), workers making one
/// now, and workers started ([`workers`]).
static HERE_NOW: AtomicU64 = AtomicU64::new(0);
static BUSY: AtomicU64 = AtomicU64::new(0);
static WORKERS: AtomicU64 = AtomicU64::new(0);

/// Pipelines being made now, by workers and by title threads.
pub(crate) fn making_now() -> u64 {
    BUSY.load(Ordering::Relaxed) + HERE_NOW.load(Ordering::Relaxed)
}

/// What all of a frame's waits past its budget may take ([`wait_lasting_capped`]).
const LASTING_FRAME: Duration = Duration::from_secs(4);
/// Initial startup frames that always receive the full [`LASTING_FRAME`] wait.
const BOOT_LASTING_FRAMES: u64 = 120;

// --- Live Compute Pipeline Wait Cap ---

/// Caps live-world compute pipeline waits (`MIVC_LASTING_LIVE_WAIT_MS`, default 50 ms) so
/// background compiles do not stall live gameplay frames for seconds at a time.
fn lasting_live_wait_cap() -> Duration {
    static CAP: OnceLock<Duration> = OnceLock::new();
    *CAP.get_or_init(|| {
        let ms = mivc_core::env("MIVC_LASTING_LIVE_WAIT_MS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(50);
        let d = Duration::from_millis(ms);
        tracing::info!(
            millis = d.as_millis() as u64,
            "pipelines: live compute wait cap (MIVC_LASTING_LIVE_WAIT_MS)"
        );
        d
    })
}

/// Computes the lasting wait cap for a pipeline given startup state, cull status, and one-shot bake status.
fn lasting_wait_cap_for(cap: Duration, culls: bool, is_bake: bool, in_startup: bool) -> Duration {
    if cap >= LASTING_FRAME || culls || is_bake || in_startup {
        LASTING_FRAME
    } else {
        cap
    }
}

fn lasting_budget_now(p: &Pending, frame: u64) -> Duration {
    let in_startup = holding_input() || AT_PHASES.load(Ordering::Relaxed) || frame < BOOT_LASTING_FRAMES;
    lasting_wait_cap_for(lasting_live_wait_cap(), p.culls(), p.is_one_shot_bake(), in_startup)
}

/// Waits on for `p` after the frame's budget ([`wait`]) when what its draw
/// or dispatch writes would be lost for good: up to `frame_cap` for
/// all of a frame's such waits together, and what is banked
/// ([`LASTING_BANK`]), so no frame is held anywhere near the title's watchdog (about 30 s
/// without its main thread advancing, `mivc-loader` `hooks`). A compute
/// pipeline is waited for, not made here: one can take a driver many
/// seconds, and a wait can end.
fn wait_lasting_capped(p: &Arc<Pending>, frame: u64, frame_cap: Duration) {
    let _zone = mivc_tracy::zone!("pipeline: wait past the frame's budget");
    /// The frame `frame_spent` is of; what was taken of it; what is
    /// banked ([`LASTING_BANK`]) and when that was last counted.
    struct Spent {
        frame: u64,
        frame_spent: Duration,
        bank: Option<(Duration, Instant)>,
    }
    static SPENT: Mutex<Spent> = Mutex::new(Spent {
        frame: u64::MAX,
        frame_spent: Duration::ZERO,
        bank: None,
    });
    let left = {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame != frame {
            (spent.frame, spent.frame_spent) = (frame, Duration::ZERO);
        }
        let now = Instant::now();
        let (banked, at) = spent.bank.unwrap_or((LASTING_BANK, now));
        let room = (banked + now.duration_since(at) / 4).min(LASTING_BANK);
        spent.bank = Some((room, now));
        let left = frame_cap.saturating_sub(spent.frame_spent).min(room);
        spent.frame_spent += left;
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = banked.saturating_sub(left);
        }
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    if !p.computes() && claim(p) {
        make_here(p);
    } else {
        bump(p);
        until_made(p, left);
    }
    let whole = started.elapsed();
    BLOCKED_US.fetch_add(whole.as_micros() as u64, Ordering::Relaxed);
    let waited = whole.min(left);
    {
        let mut spent = SPENT.lock().unwrap_or_else(|e| e.into_inner());
        if spent.frame == frame {
            spent.frame_spent = spent.frame_spent.saturating_sub(left - waited);
        }
        if let Some((banked, _)) = spent.bank.as_mut() {
            *banked = (*banked + (left - waited)).min(LASTING_BANK);
        }
    }
    let kept = p.made.get().is_some();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::debug!(
            frame,
            ms = waited.as_millis() as u64,
            kept,
            "pipeline: a draw or dispatch whose loss would last waited for it past the frame's budget (the first)"
        );
    });
    KEPT[usize::from(!kept)].fetch_add(1, Ordering::Relaxed);
    KEPT_MS.fetch_add(waited.as_millis() as u64, Ordering::Relaxed);
}

/// Waits past the frames' budgets ([`wait_lasting`]) that ended with the
/// pipeline made, and those that did not; and their milliseconds.
static KEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
static KEPT_MS: AtomicU64 = AtomicU64::new(0);

/// Waits until `p` is made or `left` has passed.
fn until_made(p: &Pending, left: Duration) {
    let started = Instant::now();
    let (lock, done) = &DONE;
    let mut held = lock.lock().unwrap_or_else(|e| e.into_inner());
    while p.made.get().is_none() {
        let rest = left.saturating_sub(started.elapsed());
        if rest.is_zero() {
            break;
        }
        held = done.wait_timeout(held, rest).unwrap_or_else(|e| e.into_inner()).0;
    }
}

/// The key of the quad mask variant of the pipeline with `key`.
fn quad_key(key: &str) -> String {
    blake3::hash(format!("{key} quad mask").as_bytes()).to_hex()[..32].to_owned()
}

/// Title pipelines by key: the title's creation of one the list named
/// gets the one queued or made already, and so does a second creation of
/// the same.
static SHARED: std::sync::RwLock<Option<HashMap<String, Arc<Pending>>>> = std::sync::RwLock::new(None);

/// The one pipeline with `p`'s key.
pub(crate) fn shared(p: Pending) -> Arc<Pending> {
    if let Some(pending) = SHARED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|map| map.get(&p.key).cloned())
    {
        return pending;
    }
    let mut shared = SHARED.write().unwrap_or_else(|e| e.into_inner());
    shared.get_or_insert_with(HashMap::new).entry(p.key.clone()).or_insert_with(|| Arc::new(p)).clone()
}

/// Hands `p` to the workers unless it is queued or made, or one of its
/// shaders is skipped (`MIVC_SKIP_PIPELINES`).
fn queue(p: &Arc<Pending>) {
    // One made and released already has its blob: its first draw makes it.
    if p.warmed.load(Ordering::Relaxed) {
        return;
    }
    if super::skipped_shader(&p.shaders).is_none() && !p.shaders.is_empty() {
        start(p, QUEUED);
    }
}

/// At the title's creation of a pipeline: the one with its key, queued for
/// the workers. The first creation starts the listed ones ([`listed`]).
pub(crate) fn created(p: Pending) -> Arc<Pending> {
    static LISTED: std::sync::Once = std::sync::Once::new();
    LISTED.call_once(listed);
    CREATED[usize::from(p.computes())].fetch_add(1, Ordering::Relaxed);
    let p = shared(p);
    let queue_all_created =
        hold_pipelines_enabled() && !should_queue_only_used_in_hold(preload_all_enabled(), has_used_history());
    if queue_all_created
        || keep_drawn_pipeline(&p.key)
        || p.is_one_shot_bake()
        || (p.computes() && dispatched_before(&p.key))
    {
        queue(&p);
    }
    p
}

/// Queues every pipeline the list of earlier runs names
/// (`super::created`), on a thread of its own, and starts the progress
/// ([`progress`]). The title creates its first pipelines in its first
/// seconds, before its menu; from then the workers have the whole set, the
/// second batch included, which the title itself creates only when its
/// world loads.
///
/// Prewarm quad mask variants ([`Pending::quad_of`]) only for pipeline
/// keys a previous draw requested. Many pipelines share render targets
/// with fading draws but never use the mask. A first request for a new
/// variant is handled by [`ready`], including its usual cache lookup.
fn parse_hold_pipelines(
    preload: Option<&str>,
    skip_hold: Option<&str>,
    hold_pipelines: Option<&str>,
) -> bool {
    if preload.is_some_and(|v| {
        let t = v.trim();
        !t.is_empty() && t != "0"
    }) {
        return true;
    }
    if skip_hold.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes")
    }) {
        return false;
    }
    if hold_pipelines.is_some_and(|v| {
        matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no")
    }) {
        return false;
    }
    true
}

fn hold_pipelines_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| {
        let preload = mivc_core::env("MIVC_PRELOAD").ok();
        let skip = ["MIVC_SKIP_HOLD", "MIAMIVICE_SKIP_HOLD", "LARP_SKIP_HOLD"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok());
        let hold = ["MIVC_HOLD_PIPELINES", "MIAMIVICE_HOLD_PIPELINES", "LARP_HOLD_PIPELINES"]
            .into_iter()
            .find_map(|k| std::env::var(k).ok());
        parse_hold_pipelines(preload.as_deref(), skip.as_deref(), hold.as_deref())
    })
}

fn queue_listed(only_used: bool) {
    let began = Instant::now();
    let bytes = super::created::container_bytes();
    let mut stored = super::created::ListedShaders::new(&bytes);
    let list_bytes = super::created::list_bytes();
    let mut states = super::created::GraphicsStates::default();
    let with_variant = super::created::quads();
    let mut keep_keys = only_used.then(std::collections::HashSet::new);
    let [mut queued, mut variants, mut without_shader, mut bakes] = [0u64; 4];
    super::created::visit_listed(&list_bytes, |listed| {
        let shaders: Option<Vec<Arc<Shader>>> = listed
            .shaders()
            .iter()
            .map(|&(stage, hash)| stored.resolve(stage, hash))
            .collect();
        let Some(shaders) = shaders else {
            without_shader += 1;
            return;
        };
        let (graphics, described) = listed.graphics_cached(&mut states);
        let p = shared(Pending::new_described(shaders, graphics, described));
        let bake = p.is_one_shot_bake();
        let keep_used = keep_drawn_pipeline(&p.key)
            || bake
            || (p.computes() && dispatched_before(&p.key));
        if only_used && !keep_used {
            return;
        }
        if let Some(keys) = &mut keep_keys {
            keys.insert(p.key.clone());
        }
        queue(&p);
        queued += 1;
        if bake {
            bakes += 1;
        }
        if p.graphics.is_some()
            && with_variant.contains(p.key())
            && (!only_used || keep_drawn_pipeline(&p.key))
        {
            let q = shared(Pending::quad_of(&p));
            if let Some(keys) = &mut keep_keys {
                keys.insert(q.key.clone());
            }
            queue(&q);
            variants += 1;
        }
    });
    if let Some(keys) = &keep_keys {
        super::blobs::reclaim_unused_blobs(keys);
    }
    if only_used {
        tracing::info!(
            queued,
            bakes,
            quad_mask_variants = variants,
            without_a_stored_shader = without_shader,
            ms = began.elapsed().as_millis() as u64,
            "pipelines: previously drawn, dispatched, and bake pipelines pre-queued in background"
        );
    } else {
        tracing::info!(
            listed = queued + without_shader,
            queued,
            bakes,
            quad_mask_variants = variants,
            without_a_stored_shader = without_shader,
            ms = began.elapsed().as_millis() as u64,
            "pipelines: those of the title's creations in earlier runs are queued"
        );
    }
    LISTED_QUEUED.store(true, Ordering::Relaxed);
}

fn listed() {
    let hold_on = hold_pipelines_enabled();
    HOLD.store(hold_on, Ordering::Relaxed);
    if !hold_on {
        LISTED_QUEUED.store(true, Ordering::Relaxed);
        tracing::info!(
            "pipelines: startup preload & hold skipped (MIVC_HOLD_PIPELINES=0); pre-warming used and bake blobs in background"
        );
        let spawned = std::thread::Builder::new()
            .name("mivc-pipelines-listed-used".into())
            .spawn(|| queue_listed(true));
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "pipelines: no thread to pre-warm used listed ones");
        }
        return;
    }
    let only_used = should_queue_only_used_in_hold(preload_all_enabled(), has_used_history());
    let spawned = std::thread::Builder::new()
        .name("mivc-pipelines-listed".into())
        .spawn(move || queue_listed(only_used));
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread to queue the listed ones");
        LISTED_QUEUED.store(true, Ordering::Relaxed);
    }
    progress();
}

/// Whether [`listed`] has queued all it had.
static LISTED_QUEUED: AtomicBool = AtomicBool::new(false);

/// Whether the title is kept at its menu ([`holding_input`]).
static HOLD: AtomicBool = AtomicBool::new(false);

/// Whether the title gets no input yet: from its first creation of a
/// pipeline until the workers' queue has been empty for [`HOLD_EMPTY`]
/// with the listed pipelines queued. The title's menu shows and its world
/// does not start; the menu's own first batch is created within 4 s of
/// the first creation (58,003 graphics pipelines), far
/// faster than the workers make it, so a queue that long empty has no
/// more coming before a button is pressed. Held once: the pipelines the title creates
/// later (the second batch of a first run, with no list; tens in play)
/// are made beside the title.
pub fn holding_input() -> bool {
    hold_pipelines_enabled() && HOLD.load(Ordering::Relaxed)
}

const HOLD_EMPTY: Duration = Duration::from_secs(3);

/// Whether the title stands in [`wait_until_all_made`] (its watchdog is
/// fed meanwhile, [`feeder`]).
static AT_PHASES: AtomicBool = AtomicBool::new(false);

/// Returns when no pipeline is queued or being made: called on the
/// title's thread where the title itself waits for all its pipeline jobs,
/// at the end of the routine that builds its render phases
/// (`frame_render_phases_create`).
/// That routine's constructors create the
/// title's second batch, some 23,500 pipelines, after the start is
/// pressed, and then wait with no limit for the console's compiles; here
/// a creation returns at once, so that wait is over at once and the world
/// started 23 s later with the batch still being made. In a run whose
/// list named the batch ([`listed`]) the queue is empty by then, and this
/// returns at once; in a first run the title stands on its loading screen
/// until the batch is made, the count at the top ([`progress`]).
pub fn wait_until_all_made() {
    if !hold_pipelines_enabled() {
        tracing::info!(
            queued = WAITING.load(Ordering::Relaxed),
            "pipelines: render-phase startup hold skipped (MIVC_HOLD_PIPELINES=0)"
        );
        return;
    }
    let began = Instant::now();
    let waiting = WAITING.load(Ordering::Relaxed);
    feeder();
    AT_PHASES.store(true, Ordering::Relaxed);
    while WAITING.load(Ordering::Relaxed) > 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    AT_PHASES.store(false, Ordering::Relaxed);
    tracing::info!(
        queued_at_its_start = waiting,
        ms = began.elapsed().as_millis() as u64,
        "pipelines: the title's render phases are built, it was held until every queued pipeline was made"
    );
}

/// Pipelines made of those ever queued (by workers and by title threads).
static FINISHED: AtomicU64 = AtomicU64::new(0);

/// One left the queue made.
fn finished() {
    FINISHED.fetch_add(1, Ordering::Relaxed);
    if WAITING.fetch_sub(1, Ordering::Relaxed) == 1 {
        say_drained();
    }
}

/// Starts the thread that shows the queue's progress across the top of
/// the picture while pipelines are being made, a bar and "made / of" for
/// the batch since the queue was last empty (while the title is held, and
/// later for a batch of [`SHOWN_FROM`] or more), and that ends the hold.
fn progress() {
    /// A batch smaller than this after the hold is not shown: a handful
    /// made in play would flash the bar.
    const SHOWN_FROM: u64 = 10;
    let spawned = std::thread::Builder::new().name("mivc-pipelines-progress".into()).spawn(|| {
        // What was finished when the batch began, and since when the queue is empty.
        let mut batch_from = FINISHED.load(Ordering::Relaxed);
        let mut batch_made_from = super::blobs::MADE.load(Ordering::Relaxed);
        let mut batch_loaded_from = super::blobs::LOADED.load(Ordering::Relaxed);
        let mut empty_since: Option<Instant> = None;
        let mut shown: Option<(u64, u64, bool)> = None;
        let mut last_commit_sample = Instant::now();
        let mut commit_warning_active = false;
        loop {
            std::thread::sleep(Duration::from_millis(250));
            // Sampled whenever retention is on or paused, so a pause can end.
            if (keep_graphics_pipelines() || keep_drawn_pipelines_enabled() || DRAWN_COMMIT_LOW.load(Ordering::Relaxed))
                && last_commit_sample.elapsed() >= COMMIT_SAMPLE_INTERVAL
            {
                last_commit_sample = Instant::now();
                if let Some(commit) = SystemCommit::sample() {
                    if keep_graphics_pipelines() {
                        let low = commit.headroom() < LOW_COMMIT_HEADROOM_BYTES;
                        if low && !commit_warning_active {
                            commit.report(LOW_COMMIT_HEADROOM_BYTES, "running");
                        }
                        commit_warning_active = low;
                    }
                    apply_drawn_commit_guard(&commit);
                }
            }
            let waiting = WAITING.load(Ordering::Relaxed);
            let made = FINISHED.load(Ordering::Relaxed).saturating_sub(batch_from);
            let of = made + waiting;
            let compiled = super::blobs::MADE.load(Ordering::Relaxed).saturating_sub(batch_made_from);
            let loaded = super::blobs::LOADED.load(Ordering::Relaxed).saturating_sub(batch_loaded_from);
            let loading_cache = loaded > 0 && loaded >= compiled;
            let hold = HOLD.load(Ordering::Relaxed);
            if waiting == 0 {
                let since = *empty_since.get_or_insert_with(Instant::now);
                if hold && LISTED_QUEUED.load(Ordering::Relaxed) && since.elapsed() >= HOLD_EMPTY {
                    HOLD.store(false, Ordering::Relaxed);
                    tracing::info!(
                        made,
                        resident_graphics = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
                        loaded_with_blob = super::blobs::LOADED.load(Ordering::Relaxed),
                        skipped_with_blob = super::blobs::PASSED_OVER.load(Ordering::Relaxed),
                        created_without_blob = super::blobs::MADE.load(Ordering::Relaxed),
                        "pipelines: every queued one is made, the title gets its input"
                    );
                    if mivc_core::env_os("MIVC_PRELOAD").is_some_and(|v| v != "0") {
                        preload_done(made);
                    }
                }
                if !HOLD.load(Ordering::Relaxed) {
                    batch_from = FINISHED.load(Ordering::Relaxed);
                    batch_made_from = super::blobs::MADE.load(Ordering::Relaxed);
                    batch_loaded_from = super::blobs::LOADED.load(Ordering::Relaxed);
                    if shown.take().is_some() {
                        crate::overlay::hide_top();
                    }
                    continue;
                }
            } else {
                empty_since = None;
            }
            if (hold || of >= SHOWN_FROM) && shown != Some((made, of, loading_cache)) {
                shown = Some((made, of, loading_cache));
                crate::overlay::show_at_top(progress_panel(made, of, loading_cache));
            }
        }
    });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "pipelines: no thread for their progress, the title is not held at its menu");
        HOLD.store(false, Ordering::Relaxed);
    }
}

/// The progress panel: the count, and a bar under it, the panel widened
/// for a title longer than the English one ([`crate::overlay::Panel::fit`]).
fn progress_panel(made: u64, of: u64, loading_cache: bool) -> crate::overlay::Panel {
    use crate::overlay::{Band, Panel, Row, Span, Tone};
    const COLUMNS: u16 = 40;
    let key = if loading_cache { "overlay.loading_pipelines" } else { "overlay.compiling_pipelines" };
    let title = mivc_core::i18n::text(key);
    let count = format!("{made} / {of}");
    let count_w = mivc_core::i18n::display_width(&count) as u16;
    let filled = if of == 0 { u16::MAX } else { (made * u64::from(u16::MAX) / of) as u16 };
    Panel {
        columns: COLUMNS,
        rows: vec![
            Row {
                band: Band::Plain,
                spans: vec![
                    Span { column: 0, text: title.into(), tone: Tone::Text },
                    Span { column: COLUMNS.saturating_sub(count_w), text: count, tone: Tone::Value },
                ],
            },
            Row { band: Band::Meter { parts: vec![(filled, [120, 170, 255])], mark: None, thick: 4 }, spans: Vec::new() },
        ],
    }
    .fit(COLUMNS)
}

/// Title pipelines created (with shaders): graphics and mesh, compute.
static CREATED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// Waits for `p` while frame `frame` has budget left ([`WAIT_BUDGET`]).
///
/// The frame's budget is one for all threads together: a thread that
/// waits takes what is left of it and gives back what it did not use.
/// Counted only when a wait had ended, the budget was one per thread: each
/// of the title's five recording threads began its first wait of a frame
/// with nothing counted yet and waited the whole half second, 2.5 s of
/// waiting in every frame in which pipelines were being made (several runs:
/// "2504 ms waiting for pipelines" in each such frame).
fn run_with_frame_budget(
    spent_lock: &Mutex<(u64, Duration)>,
    budget: Duration,
    frame: u64,
    f: impl FnOnce(Duration),
) {
    let left = {
        let mut spent = spent_lock.lock().unwrap_or_else(|e| e.into_inner());
        if spent.0 != frame {
            *spent = (frame, Duration::ZERO);
        }
        let left = budget.saturating_sub(spent.1);
        spent.1 += left;
        left
    };
    if left.is_zero() {
        return;
    }
    let started = Instant::now();
    f(left);
    let whole = started.elapsed();
    BLOCKED_US.fetch_add(whole.as_micros() as u64, Ordering::Relaxed);
    let waited = whole.min(left);
    {
        let mut spent = spent_lock.lock().unwrap_or_else(|e| e.into_inner());
        // A frame that began meanwhile has its own budget.
        if spent.0 == frame {
            spent.1 = spent.1.saturating_sub(left - waited);
        }
    }
    #[cfg(feature = "diagnostics")]
    crate::copystat::add(crate::copystat::C::PipelineWaitUs, whole.as_micros() as u64);
}

/// Keeps steady background compiler threads scaled to CPU threads after 3D entry when `MIVC_HOLD_PIPELINES=0`.
fn steady_no_hold_worker_cap(logical: usize) -> usize {
    (logical / 4).clamp(2, 4)
}

fn wait(p: &Pending, frame: u64) {
    let _zone = mivc_tracy::zone!("pipeline: wait in the frame's budget");
    // The frame the budget belongs to, and what was waited of it (or is
    // taken by a thread waiting now).
    static SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));
    run_with_frame_budget(&SPENT, WAIT_BUDGET, frame, |left| {
        if !p.computes() && claim(p) {
            make_here(p);
        } else {
            until_made(p, left);
        }
    });
}

/// Waits up to `budget` per title frame (shared across all threads) for a
/// worker to finish `p`, never calling `make_here()` on the title thread.
fn wait_budgeted(p: &Pending, frame: u64, budget: Duration) {
    let _zone = mivc_tracy::zone!("pipeline: budgeted worker wait");
    static SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));
    run_with_frame_budget(&SPENT, budget, frame, |left| {
        until_made(p, left);
    });
}

/// Where a pipeline stands with the makers.
const NOT_QUEUED: u8 = 0;
/// Listed, or created by the title, and asked for by nothing yet.
const QUEUED: u8 = 1;
/// A draw or dispatch asks for it now ([`ready`]): ahead of the queued.
const REQUESTED: u8 = 2;
const MAKING: u8 = 3;

/// How far into the graphics lane [`Queue::pop`] looks for a pipeline
/// whose new shaders no other worker is compiling: a material's variants
/// run to more than 64 in the world's load (a model of the queue over its
/// 22,882 pipelines left 441 such starts at 64, 4 at 256).
const GRAPHICS_SCAN: usize = 256;

struct Queue {
    /// Compute pipelines, made ahead of the graphics variants: the slowest
    /// to make start with every worker free, not as the last few. (Each
    /// lane in the order queued: largest shaders first took a quarter
    /// longer, 2,164 s against 1,731 s for the whole set made anew.)
    compute_queued: VecDeque<Arc<Pending>>,
    queued: VecDeque<Arc<Pending>>,
    requested: VecDeque<Arc<Pending>>,
    /// Every shader a popped pipeline had ([`Pending::stage_keys`]): the
    /// first pipeline with one has the driver compile it.
    started: BTreeSet<usize>,
    /// Of those, the ones the first pipeline is still being made with, and
    /// by which worker: until that worker pops again ([`Queue::done`]).
    compiling: Vec<(usize, usize)>,
    /// O(1) lookup mirror of `compiling` keys for `pop_graphics`.
    compiling_keys: Option<crate::host::FastSet<usize>>,
}

impl Queue {
    const fn new() -> Self {
        Self {
            compute_queued: VecDeque::new(),
            queued: VecDeque::new(),
            requested: VecDeque::new(),
            started: BTreeSet::new(),
            compiling: Vec::new(),
            compiling_keys: None,
        }
    }

    /// Worker `worker` made what it popped last (or leaves).
    fn done(&mut self, worker: usize) {
        let keys = &mut self.compiling_keys;
        self.compiling.retain(|&(w, k)| {
            if w == worker {
                if let Some(set) = keys.as_mut() {
                    set.remove(&k);
                }
                false
            } else {
                true
            }
        });
    }

    /// Queues a pipeline, or puts a queued one among those asked for.
    /// Returns whether it is new to the queue, or `None` if nothing changed.
    fn push(&mut self, p: &Arc<Pending>, priority: u8) -> Option<bool> {
        let prev = p.queue_state.load(Ordering::Relaxed);
        if prev >= priority {
            return None;
        }
        p.queue_state.store(priority, Ordering::Relaxed);
        if priority == REQUESTED {
            self.requested.push_back(p.clone());
        } else if p.computes() {
            self.compute_queued.push_back(p.clone());
        } else {
            self.queued.push_back(p.clone());
        }
        Some(prev == NOT_QUEUED)
    }

    /// The next pipeline for worker `worker` to make, marked as being made
    /// by it ([`Pending::maker`]) under the queue's lock.
    fn pop(&mut self, worker: usize) -> Option<Arc<Pending>> {
        self.done(worker);
        // A requested entry can have been claimed by a title thread ([`claim`]).
        let requested = std::iter::from_fn(|| self.requested.pop_front())
            .find(|p| p.queue_state.load(Ordering::Relaxed) == REQUESTED);
        // A queued entry can have been asked for since, and claimed.
        let p = requested
            .or_else(|| {
                std::iter::from_fn(|| self.compute_queued.pop_front())
                    .find(|p| p.queue_state.load(Ordering::Relaxed) == QUEUED)
            })
            .or_else(|| self.pop_graphics())?;
        for key in p.stage_keys() {
            if self.started.insert(key) {
                self.compiling.push((worker, key));
                self.compiling_keys
                    .get_or_insert_with(Default::default)
                    .insert(key);
            }
        }
        p.queue_state.store(MAKING, Ordering::Relaxed);
        Some(p)
    }

    /// The first queued graphics pipeline none of whose shaders another
    /// worker is compiling for the first time, within [`GRAPHICS_SCAN`] of
    /// the front; else the front one. The host driver compiles each new
    /// shader at the pipeline it first comes with and reuses it whatever
    /// the partner or state (NVIDIA, cold cache: 5.0 s for a pipeline with
    /// a new mesh and pixel shader, 37 ms with both compiled), and the title
    /// creates a material's variants one after another. Taken in order, 12
    /// workers started 5,943 of the world load's 22,882 pipelines while one
    /// of their shaders was being compiled elsewhere, and the driver compiled
    /// it again: 8,354 s of process time; 7 such starts and 7,164 s (-14 %)
    /// with this (2,000 of them: 1,151-1,177 s against 856-907 s).
    /// Only the order changes, never what is made.
    fn pop_graphics(&mut self) -> Option<Arc<Pending>> {
        // A queued entry can have been asked for since, and claimed.
        while self.queued.front().is_some_and(|p| p.queue_state.load(Ordering::Relaxed) != QUEUED) {
            self.queued.pop_front();
        }
        let at = if self.compiling.is_empty() {
            0
        } else if let Some(keys) = self.compiling_keys.as_ref() {
            self.queued
                .iter()
                .take(GRAPHICS_SCAN)
                .position(|p| {
                    p.queue_state.load(Ordering::Relaxed) == QUEUED
                        && !p.stage_keys().any(|k| keys.contains(&k))
                })
                .unwrap_or(0)
        } else {
            0
        };
        self.queued.remove(at)
    }
}
static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());
static AVAILABLE: Condvar = Condvar::new();

/// Queues `p`, or puts it ahead of the queued for a draw that asks. Queue
/// changes and worker claims happen under the same lock.
fn start(p: &Arc<Pending>, priority: u8) {
    // An ask looks under the lock ([`Queue::push`]): a worker may be about
    // to release the pipeline it is making ([`Pending::make`]).
    if priority != REQUESTED && p.queue_state.load(Ordering::Relaxed) >= priority {
        return;
    }
    if !workers() {
        if p.queue_state.swap(MAKING, Ordering::Relaxed) == NOT_QUEUED {
            p.make();
        }
        return;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = queue.push(p, priority) {
        if new {
            PEAK.fetch_max(WAITING.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);
        }
        AVAILABLE.notify_one();
    }
}

fn next(worker: usize) -> Arc<Pending> {
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(p) = queue.pop(worker) {
            return p;
        }
        queue = AVAILABLE.wait(queue).unwrap_or_else(|e| e.into_inner());
    }
}

/// How many workers make pipelines: three quarters of the logical
/// processors, 2 to 24. A worker is busy for the whole of a compile (the
/// driver's compiler runs on the calling thread), and the whole set is
/// made while the title stands at its menu ([`holding_input`]), where it
/// has little to do itself. On a 32-thread PC (16 cores) the
/// driver's compiles run side by side, at a cost each: the 176 compute
/// pipelines over 0.2 s that one run made one or two at a time took 344 s
/// there, 427 s with eight in flight (1.24 times as long each)
/// and 710 s with 24 (an offline warm of that time on an empty cache, our
/// translation on the same threads, 2.06 times): 8 / 1.24 = 6.5 and
/// 24 / 2.06 = 11.7 compiles' worth at once. Offline, 32 threads made the
/// 83,579 listed pipelines anew in 253 s.
fn resolve_worker_counts(logical: usize, ram_gib: Option<u64>, asked: Option<usize>, hold_enabled: bool) -> (usize, usize) {
    let default = default_workers_for(logical, ram_gib);
    let (workers, while_held) = match asked {
        Some(n) => (n, n),
        None => (default, hold_workers_for(logical, ram_gib)),
    };
    if hold_enabled {
        (workers, while_held)
    } else {
        let cap = steady_no_hold_worker_cap(logical);
        let steady = workers.min(cap);
        let burst = if asked == Some(1) { 1 } else { hold_workers_for(logical, ram_gib).max(steady) };
        (steady, burst)
    }
}

fn worker_count() -> (usize, usize) {
    let logical = std::thread::available_parallelism().map_or(4, |n| n.get());
    let ram_gib = total_ram_gib();
    let env_val = mivc_core::env("MIVC_PRELOAD_THREADS")
        .or_else(|_| mivc_core::env("MIVC_PRELOAD_CPU"))
        .or_else(|_| mivc_core::env("MIVC_PIPELINE_WORKERS"))
        .ok();
    let asked = match env_val.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => Some((logical / 4).max(1)),
        Some("medium" | "med") => Some((logical / 2).max(2)),
        Some("high") => Some((logical * 3 / 4).clamp(2, 24)),
        Some("max" | "full") => Some(logical.clamp(2, 32)),
        Some(n) => n.parse::<usize>().ok().map(|v| v.clamp(1, 32)),
        None => None,
    };
    let (workers, while_held) = resolve_worker_counts(logical, ram_gib, asked, hold_pipelines_enabled());
    // --- AMD worker cap ---
    // The launcher always sets MIVC_PIPELINE_WORKERS, so a count being asked for is no
    // reason to skip the cap (1.1.2 logs: amd=false on an RX 6700 XT). Applied to both
    // counts, said only where it lowers one (larp fb2ae77, af7c67d); MIVC_AMD_WORKER_CAP=0 lifts it.
    let is_amd = crate::host::host().is_some_and(|h| h.is_amd());
    let lifted = mivc_core::env("MIVC_AMD_WORKER_CAP").ok().is_some_and(|v| v.trim() == "0");
    let (capped, capped_held) = amd_worker_cap(workers, while_held, is_amd && !lifted);
    if (capped, capped_held) != (workers, while_held) {
        tracing::info!(
            asked = workers,
            asked_while_held = while_held,
            cap = AMD_WORKER_CAP,
            "host pipeline workers: AMD cap lowered the count (amdxc64 crashes with many compiles at once; MIVC_AMD_WORKER_CAP=0 lifts it)"
        );
    }
    let (workers, while_held) = (capped, capped_held);
    tracing::info!(workers, while_held, logical, ram_gib = ?ram_gib, amd = is_amd, "host pipeline workers: started");
    (workers, while_held)
}

/// The most pipeline workers an AMD host gets by default: its driver's compiler
/// (`amdxc64`) crashes more often with many pipelines compiled at once. Applied to a
/// count asked for too (the launcher always asks); `MIVC_AMD_WORKER_CAP=0` lifts it.
const AMD_WORKER_CAP: usize = 8;

fn amd_worker_cap(workers: usize, while_held: usize, amd: bool) -> (usize, usize) {
    if amd {
        (workers.min(AMD_WORKER_CAP), while_held.min(AMD_WORKER_CAP))
    } else {
        (workers, while_held)
    }
}

#[cfg(test)]
mod amd_worker_cap_tests {
    use super::amd_worker_cap;

    #[test]
    fn amd_hosts_get_at_most_eight_workers_by_default() {
        assert_eq!(amd_worker_cap(18, 24, true), (8, 8));
        assert_eq!(amd_worker_cap(4, 6, true), (4, 6));
        assert_eq!(amd_worker_cap(18, 24, false), (18, 24));
    }
}

static ENTERED_3D: AtomicBool = AtomicBool::new(false);

/// Marks first 3D scene entry so pre-3D pipeline burst workers retire to steady count.
pub(crate) fn mark_3d_entered() {
    ENTERED_3D.store(true, Ordering::Release);
}

fn no_hold_burst_active(hold_enabled: bool, entered_3d: bool) -> bool {
    !hold_enabled && !entered_3d
}

/// Installed physical RAM in GiB (rounded down), or `None` if unavailable.
fn total_ram_gib() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut mem = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..unsafe { std::mem::zeroed() }
    };
    // SAFETY: `dwLength` is initialized to the struct's exact size.
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 && mem.ullTotalPhys > 0 {
        Some(mem.ullTotalPhys >> 30)
    } else {
        None
    }
}

/// Scales steady pipeline compiler workers to CPU threads and physical RAM.
fn default_workers_for(logical: usize, ram_gib: Option<u64>) -> usize {
    let cpu_target = (logical * 3 / 4).clamp(2, 24);
    cpu_target.min(memory_cap(ram_gib)).max(2)
}

/// Maximum concurrent pipeline compiler workers safe for available physical RAM.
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

/// Concurrent pipeline workers allowed while input is held at the title menu.
fn hold_workers_for(logical: usize, ram_gib: Option<u64>) -> usize {
    logical.clamp(2, 24).min(memory_cap(ram_gib)).max(default_workers_for(logical, ram_gib))
}

/// Returns true for hold-only workers once startup menu hold ends.
fn leaves(index: usize, steady: usize, holding: bool) -> bool {
    index >= steady && !holding
}

/// The pipeline workers' stack size, if not the default (2 MiB).
///
/// The host driver compiles on these threads: under Wine, vkd3d-proton's
/// DXIL to SPIR-V translation recurses deep enough to pass 2 MiB on some of
/// the title's programs (taken from the Darner fork, `0a7cc751e`).
/// `MIVC_WORKER_STACK_MB=<n>` sets it (`0`: the default); unset, 64 MiB
/// under Wine, the default elsewhere. Reserved, not committed: it costs
/// address space, not memory.
fn worker_stack() -> Option<usize> {
    let mb = mivc_core::env("MIVC_WORKER_STACK_MB").ok().and_then(|v| v.trim().parse::<usize>().ok());
    match mb {
        Some(0) => None,
        Some(mb) => Some(mb.min(1024) << 20),
        None => crate::host::on_wine().then_some(64 << 20),
    }
}

/// Starts the workers ([`worker_count`]) on first use.
fn workers() -> bool {
    static RUNNING: OnceLock<bool> = OnceLock::new();
    *RUNNING.get_or_init(|| {
        let mut running = false;
        let (steady, while_held) = worker_count();
        for i in 0..while_held {
            let mut builder = std::thread::Builder::new().name(format!("mivc-pipelines-{i}"));
            if let Some(stack) = worker_stack() {
                builder = builder.stack_size(stack);
            }
            let spawned = builder.spawn(move || {
                    let mut raised: Option<bool> = None;
                    loop {
                        let hold_or_burst = holding_input()
                            || no_hold_burst_active(
                                hold_pipelines_enabled(),
                                ENTERED_3D.load(Ordering::Acquire),
                            );
                        if leaves(i, steady, hold_or_burst) {
                            QUEUE.lock().unwrap_or_else(|e| e.into_inner()).done(i);
                            WORKERS.fetch_sub(1, Ordering::Relaxed);
                            return;
                        }
                        if i >= RAM_KEEP_WORKERS {
                            let paused = pauses_for_ram(i, memory_left(), pipeline_ram_floor());
                            note_ram_pause(paused);
                            if paused {
                                std::thread::sleep(RAM_PAUSE);
                                continue;
                            }
                        }
                        let asked = Instant::now();
                        let p = next(i);
                        // Below the title's own threads (loading, recording),
                        // but not while it is held at its menu, where it has
                        // little to do ([`raise_in_hold`]).
                        let raise = raised_now(holding_input(), raise_in_hold());
                        if raised != Some(raise) {
                            raised = Some(raise);
                            // SAFETY: a plain call on our own thread.
                            unsafe {
                                use windows::Win32::System::Threading::*;
                                let priority =
                                    if raise { THREAD_PRIORITY_NORMAL } else { THREAD_PRIORITY_BELOW_NORMAL };
                                let _ = SetThreadPriority(GetCurrentThread(), priority);
                            }
                        }
                        let began = Instant::now();
                        BUSY.fetch_add(1, Ordering::Relaxed);
                        p.make();
                        BUSY.fetch_sub(1, Ordering::Relaxed);
                        let ns = |d: Duration| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX);
                        WORKER_NS[0].fetch_add(ns(began - asked), Ordering::Relaxed);
                        WORKER_NS[1].fetch_add(ns(began.elapsed()), Ordering::Relaxed);
                        finished();
                    }
                });
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "host pipeline workers: one not started");
            } else {
                WORKERS.fetch_add(1, Ordering::Relaxed);
                running = true;
            }
        }
        running
    })
}

/// Whether the workers run at normal priority while the title is held at
/// its menu ([`holding_input`]), and below normal only from then on.
/// `MIVC_PIPELINE_HOLD_PRIORITY=normal|below`.
fn raise_in_hold() -> bool {
    static RAISE: OnceLock<bool> = OnceLock::new();
    *RAISE.get_or_init(|| parse_raise_in_hold(mivc_core::env("MIVC_PIPELINE_HOLD_PRIORITY").ok().as_deref()))
}

fn parse_raise_in_hold(value: Option<&str>) -> bool {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("normal" | "1") => true,
        Some("below" | "below_normal" | "0") => false,
        _ => RAISE_IN_HOLD_DEFAULT,
    }
}

const RAISE_IN_HOLD_DEFAULT: bool = false;

/// Whether a worker runs at normal priority for the pipeline it makes next.
fn raised_now(holding: bool, raise_in_hold: bool) -> bool {
    holding && raise_in_hold
}

/// Workers that go on making pipelines however little memory is free.
const RAM_KEEP_WORKERS: usize = 2;

/// How long a worker paused for memory waits before it looks again.
const RAM_PAUSE: Duration = Duration::from_millis(250);

/// The free physical memory under which the workers past the first
/// [`RAM_KEEP_WORKERS`] pause, when `MIVC_PIPELINE_RAM_FLOOR_MB` is not set.
/// A cold run on 16 GB (12-12, t0) had 822 to 907 MiB free at the end, with
/// 2,676 hard page faults a second on average: each driver compile then
/// pages the title out. Paused, they leave that memory to the title.
const DEFAULT_PIPELINE_RAM_FLOOR_MB: u64 = 1536;

/// `MIVC_PIPELINE_RAM_FLOOR_MB=<n>` in bytes: `0` never pauses; unset or
/// junk is the default.
fn parse_pipeline_ram_floor(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_PIPELINE_RAM_FLOOR_MB)
        .saturating_mul(1 << 20)
}

fn pipeline_ram_floor() -> u64 {
    static FLOOR: OnceLock<u64> = OnceLock::new();
    *FLOOR.get_or_init(|| {
        let floor = parse_pipeline_ram_floor(mivc_core::env("MIVC_PIPELINE_RAM_FLOOR_MB").ok().as_deref());
        tracing::info!(
            floor_mb = floor >> 20,
            keep = RAM_KEEP_WORKERS,
            "host pipeline workers: those past the first two pause while free memory is under the floor (MIVC_PIPELINE_RAM_FLOOR_MB, 0: never)"
        );
        floor
    })
}

/// Whether worker `index` waits instead of taking a pipeline: it is past
/// the first [`RAM_KEEP_WORKERS`] and free memory (`avail`, unknown: go on)
/// is under `floor` (0: never).
fn pauses_for_ram(index: usize, avail: Option<u64>, floor: u64) -> bool {
    index >= RAM_KEEP_WORKERS && floor > 0 && avail.is_some_and(|a| a < floor)
}

// --- Memory left for the workers: RAM or commit, whichever is shorter ---

/// The lower of free physical RAM and Windows commit headroom (either alone
/// if the other can't be read). 1.1.2 user logs (RX 6700 XT, 16 GB, small
/// page file): free RAM stayed over the floor while commit headroom fell to
/// 908 MiB, and a driver compile then held the frame for 60 s.
fn memory_left() -> Option<u64> {
    lower_known(crate::host::available_physical_ram(), SystemCommit::sample().map(|c| c.headroom()))
}

fn lower_known(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// Says once when the workers start pausing for memory and once when they
/// go on again.
fn note_ram_pause(paused: bool) {
    static PAUSED: AtomicBool = AtomicBool::new(false);
    if PAUSED.swap(paused, Ordering::Relaxed) != paused {
        let free_mb = crate::host::available_physical_ram().map(|a| a >> 20);
        let commit_headroom_mb = SystemCommit::sample().map(|c| c.headroom() >> 20);
        if paused {
            tracing::info!(?free_mb, ?commit_headroom_mb, "host pipeline workers: free memory or commit headroom under the floor, all but two paused");
        } else {
            tracing::info!(?free_mb, ?commit_headroom_mb, "host pipeline workers: memory back over the floor, all working again");
        }
    }
}

/// The workers' time since the start, in ns: waiting for a pipeline to
/// make, and making them (of which the translations' and the host's are
/// `TRANSLATION_NS` and the blobs' counts). Read by [`say_drained`].
static WORKER_NS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// The most pipelines waiting at once since the workers last ran out.
static PEAK: AtomicU64 = AtomicU64::new(0);

/// The workers ran out of work: the "host pipelines: all made" line, after
/// a batch of 10 or more.
fn say_drained() {
    use super::blobs::{LOADED, MADE};
    if PEAK.swap(0, Ordering::Relaxed) >= 10 {
        let (from_blob, compiled) = super::blobs::in_play_counts();
        tracing::debug!(
            made = MADE.load(Ordering::Relaxed),
            loaded = LOADED.load(Ordering::Relaxed),
            made_by_title_threads = MADE_HERE.load(Ordering::Relaxed),
            created_in_play = from_blob.n + compiled.n,
            created_in_play_from_blob = from_blob.n,
            from_blob_driver_ms = format_args!("{:.1}", from_blob.total_ms),
            from_blob_longest_ms = format_args!("{:.1}", from_blob.longest_ms),
            created_in_play_compiled = compiled.n,
            compiled_driver_ms = format_args!("{:.1}", compiled.total_ms),
            compiled_longest_ms = format_args!("{:.1}", compiled.longest_ms),
            blocked_ms_total = format_args!("{:.3}", blocked_ms()),
            kept_for_draws = KEPT_FOR_DRAWS.load(Ordering::Relaxed),
            kept_compute = KEPT_COMPUTE.load(Ordering::Relaxed),
            released_unasked = RELEASED.load(Ordering::Relaxed),
            not_made_blob_on_disk = super::blobs::PASSED_OVER.load(Ordering::Relaxed),
            lasting_waits_kept = KEPT[0].load(Ordering::Relaxed),
            lasting_waits_lost = KEPT[1].load(Ordering::Relaxed),
            lasting_wait_ms = KEPT_MS.load(Ordering::Relaxed),
            created_graphics = CREATED[0].load(Ordering::Relaxed),
            created_compute = CREATED[1].load(Ordering::Relaxed),
            short_wait_episodes = SHORT[0].load(Ordering::Relaxed),
            short_wait_episode_ms = SHORT[1].load(Ordering::Relaxed),
            watchdog_feeds = FEEDS.load(Ordering::Relaxed),
            resident_gb = format_args!("{:.1}", crate::host::private_resident() as f64 / 1e9),
            workers_waiting_s = WORKER_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            workers_making_s = WORKER_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            translating_s = super::TRANSLATION_NS[0].load(Ordering::Relaxed) / 1_000_000_000,
            waiting_for_translations_s =
                super::TRANSLATION_NS[1].load(Ordering::Relaxed) / 1_000_000_000,
            "host pipelines: all made"
        );
    }
}

/// Breakable-glass alpha prepass pixel shader that crashes AMD's `amdxc64`
/// shader compiler on RX 9060 XT / 9070 XT (RDNA 3/4). Skipped automatically
/// on AMD GPUs unless `MIVC_AMD_GLASS_PREPASS=1`.
const AMD_GLASS_PREPASS: &str = "cad3ecfdcdcf2a7d";

/// Shader hashes whose pipelines are skipped via `MIVC_LEAVE_OUT=<hash>[,...]`.
fn leave_out() -> &'static [String] {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    HASHES.get_or_init(|| {
        mivc_core::env("MIVC_LEAVE_OUT")
            .unwrap_or_default()
            .split(',')
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            .collect()
    })
}

fn amd_glass_left_out(shaders: &[Arc<Shader>]) -> bool {
    static KEEP: OnceLock<bool> = OnceLock::new();
    if *KEEP.get_or_init(|| mivc_core::env_os("MIVC_AMD_GLASS_PREPASS").is_some_and(|v| v == "1")) {
        return false;
    }
    static IS_AMD: OnceLock<bool> = OnceLock::new();
    let is_amd = *IS_AMD.get_or_init(|| crate::host::host().is_some_and(|h| h.is_amd()));
    is_amd && shaders.iter().any(|s| s.hash.eq_ignore_ascii_case(AMD_GLASS_PREPASS))
}

/// Mesh program at whose `DispatchMesh` AMD's RX 9000 driver loses the device (page fault,
/// 0x887A0006): the GPU crash records from RX 9000 cards stopped at this one or at
/// [`AMD_MESH_ASKED`] (RX 9060 XT at the gun shop, the zoom-in at the bachelor party). Left out
/// by default on an RX 9000 card ([`amd_leave_out`]).
const AMD_MESH_RX9000: &str = "06a8af4c912176a2";

/// The other mesh program such records stopped at (also the hospital scene's crash, 0x887A0005):
/// left out on any AMD card by default, as players' fix for that scene named it.
const AMD_MESH_ASKED: &str = "4cc64e0e379e2541";

/// The draw a player's card hung at in a story mission's dive (two players' crash logs stopped
/// at it); with it left out the dive played to its end. Left out on any AMD card by default.
const AMD_DIVE: &str = "d36148c34da53e8c";

/// Whether an AMD card's PCI device id is an RX 9000 card (RDNA 4: Navi 48 0x7550, Navi 44
/// 0x7590), by the id and not by its driver.
fn amd_rx9000(device_id: u32) -> bool {
    device_id & 0xff00 == 0x7500
}

/// The programs `MIVC_AMD_LEAVE_OUT` (or `LARP_AMD_LEAVE_OUT`) leaves out on an AMD card: unset
/// or `default`, all three known programs on any AMD card (RX 6000, 7000 and 9000 logs alike); `off` (or `0`,
/// `none`), none; else a list of `default`, `on` (or `1`: that program on any AMD card) and
/// 16-digit hashes, as `default,4cc64e0e379e2541`. A list without `default` replaces it.
fn amd_leave_out_list(value: Option<&str>, _rx9000: bool) -> Vec<String> {
    let value = value.map(str::trim).filter(|v| !v.is_empty()).unwrap_or("default");
    if matches!(value.to_ascii_lowercase().as_str(), "off" | "0" | "none") {
        return Vec::new();
    }
    let mut list: Vec<String> = Vec::new();
    for token in value.split(',').map(|t| t.trim().to_ascii_lowercase()) {
        let adds: Vec<String> = match token.as_str() {
            // Players' crash logs: of the device removals that name the command the card stopped at, 7 of 10
            // stopped at one of the two mesh programs, on RX 7600 XT, RX 9070 and RX 9070 XT cards alike.
            "default" | "on" | "1" => vec![AMD_MESH_RX9000.to_owned(), AMD_MESH_ASKED.to_owned(), AMD_DIVE.to_owned()],
            h if h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()) => vec![token.clone()],
            _ => continue,
        };
        for add in adds {
            if !list.contains(&add) {
                list.push(add);
            }
        }
    }
    list
}

/// [`amd_leave_out_list`] for this host: none on a card that is not AMD's.
fn amd_leave_out() -> &'static [String] {
    static HASHES: OnceLock<Vec<String>> = OnceLock::new();
    HASHES.get_or_init(|| match crate::host::host().and_then(|h| h.adapter_ids()) {
        Some((0x1002, device)) => {
            amd_leave_out_list(mivc_core::env("MIVC_AMD_LEAVE_OUT").ok().as_deref(), amd_rx9000(device))
        }
        _ => Vec::new(),
    })
}

/// Why [`amd_leave_out`] leaves `hash` out, for the log.
fn amd_leave_out_why(hash: &str) -> &'static str {
    match hash {
        // Seen first on RX 9000, then on RX 7600 XT too: left out on every AMD card, so say so.
        AMD_MESH_RX9000 => "AMD: the driver loses the device at this mesh program's dispatch (RX 7000/9000 crash logs; MIVC_AMD_LEAVE_OUT=off draws it)",
        AMD_MESH_ASKED => "AMD: the driver loses the device at this mesh program (hospital scene; MIVC_AMD_LEAVE_OUT=off draws it)",
        AMD_DIVE => "AMD: the card hung at this draw in a story mission's dive (MIVC_AMD_LEAVE_OUT=off draws it)",
        _ => "AMD: named in MIVC_AMD_LEAVE_OUT",
    }
}

/// Says once, at the first pipeline the host makes, which programs' pipelines this run leaves
/// out and why.
fn say_left_out() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        let mut out: Vec<String> = Vec::new();
        for h in leave_out() {
            out.push(format!("{h} (named in MIVC_LEAVE_OUT)"));
        }
        for h in amd_leave_out() {
            if !leave_out().contains(h) {
                out.push(format!("{h} ({})", amd_leave_out_why(h)));
            }
        }
        let glass_kept = mivc_core::env_os("MIVC_AMD_GLASS_PREPASS").is_some_and(|v| v == "1");
        if crate::host::host().is_some_and(|h| h.is_amd()) && !glass_kept {
            out.push(format!(
                "{AMD_GLASS_PREPASS} (AMD amdxc64 breakable-glass prepass crash workaround, MIVC_AMD_GLASS_PREPASS=1 keeps it)"
            ));
        }
        if out.is_empty() {
            tracing::info!("pipelines left out: none");
        } else {
            tracing::info!(count = out.len(), "pipelines left out (their draws and dispatches are skipped): {}", out.join("; "));
        }
    });
}

#[cfg(test)]
mod amd_leave_out_tests {
    use super::{AMD_DIVE, AMD_MESH_ASKED, AMD_MESH_RX9000, amd_leave_out_list, amd_rx9000};

    #[test]
    fn rx9000_by_device_id() {
        assert!(amd_rx9000(0x7550));
        assert!(amd_rx9000(0x7590));
        assert!(!amd_rx9000(0x744c));
        assert!(!amd_rx9000(0x73df));
    }

    #[test]
    fn amd_leave_out_defaults_and_switch() {
        let rx9000 = |v: Option<&str>| amd_leave_out_list(v, true);
        let other = |v: Option<&str>| amd_leave_out_list(v, false);
        let all = vec![AMD_MESH_RX9000, AMD_MESH_ASKED, AMD_DIVE];
        assert_eq!(rx9000(None), all);
        assert_eq!(other(None), all);
        assert_eq!(rx9000(Some("default")), all);
        assert!(rx9000(Some("off")).is_empty());
        assert!(rx9000(Some(" 0 ")).is_empty());
        assert_eq!(other(Some("on")), all);
        assert_eq!(other(Some("4CC64E0E379E2541")), vec![AMD_MESH_ASKED]);
        assert_eq!(rx9000(Some("default,on,06a8af4c912176a2,xyz")), all);
    }
}

fn left_out(shaders: &[Arc<Shader>]) -> Option<&'static str> {
    say_left_out();
    if !leave_out().is_empty() && shaders.iter().any(|s| leave_out().contains(&s.hash)) {
        return Some("named in MIVC_LEAVE_OUT");
    }
    if let Some(s) = shaders.iter().find(|s| amd_leave_out().iter().any(|h| s.hash.eq_ignore_ascii_case(h))) {
        return Some(amd_leave_out_why(&s.hash.to_ascii_lowercase()));
    }
    if amd_glass_left_out(shaders) {
        return Some("AMD amdxc64 breakable-glass prepass crash workaround (MIVC_AMD_GLASS_PREPASS=1 keeps it)");
    }
    None
}

/// `MIVC_PRELOAD=1` (off unless set): the run only makes the pipelines the
/// list of earlier runs names, then leaves before any input, once the
/// list and the blobs are on disk; the next start finds them all and its
/// hold at the menu is short. `MIVC_PRELOAD_FLUSH_S` (default 10): how long
/// it waits for the blob writer before leaving.
fn preload_done(made: u64) {
    super::blobs::save_created();
    let limit = Duration::from_secs(
        mivc_core::env("MIVC_PRELOAD_FLUSH_S").ok().and_then(|s| s.parse().ok()).unwrap_or(PRELOAD_FLUSH_S),
    );
    let began = Instant::now();
    while !flushed(super::blobs::queued_writes(), began.elapsed(), limit) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let not_written = super::blobs::queued_writes();
    tracing::info!(made, blobs_not_written = not_written, "pipelines: preload done, leaving");
    std::process::exit(0);
}

const PRELOAD_FLUSH_S: u64 = 120;

/// Returns true once queued pipeline blob writes finish draining or `limit` elapses.
fn flushed(queued: u64, waited: Duration, limit: Duration) -> bool {
    waited >= limit || (queued == 0 && waited >= Duration::from_secs(1).min(limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_headroom_saturates_at_zero() {
        let commit = SystemCommit { used: 60 << 30, limit: 64 << 30 };
        assert_eq!(commit.headroom(), 4 << 30);
        let over_limit = SystemCommit { used: 65 << 30, ..commit };
        assert_eq!(over_limit.headroom(), 0);
    }

    #[test]
    fn only_disk_warmed_unasked_pipelines_become_eligible_for_recreation() {
        let base = Arc::new(Pending::new(Vec::new(), None));
        let quad = Pending::quad_of(&base);
        for pipeline in [&*base, &quad] {
            pipeline.queue_state.store(MAKING, Ordering::Relaxed);
            assert!(!pipeline.release_if_unasked(true));
            assert!(!pipeline.warmed.load(Ordering::Relaxed));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), MAKING);

            pipeline.asked.store(0, Ordering::Relaxed);
            assert!(!pipeline.release_if_unasked(false));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), MAKING);

            pipeline.asked.store(u64::MAX, Ordering::Relaxed);
            assert!(pipeline.release_if_unasked(false));
            assert!(pipeline.warmed.load(Ordering::Relaxed));
            assert_eq!(pipeline.queue_state.load(Ordering::Relaxed), NOT_QUEUED);
        }
    }

    #[test]
    fn parse_wait_budget_handles_opt_in_values() {
        assert_eq!(parse_wait_budget(None), None);
        assert_eq!(parse_wait_budget(Some("")), None);
        assert_eq!(parse_wait_budget(Some("0")), None);
        assert_eq!(parse_wait_budget(Some(" 0 ")), None);
        assert_eq!(parse_wait_budget(Some("-5")), None);
        assert_eq!(parse_wait_budget(Some("invalid")), None);
        assert_eq!(parse_wait_budget(Some("8")), Some(Duration::from_millis(8)));
        assert_eq!(parse_wait_budget(Some(" 12 ")), Some(Duration::from_millis(12)));
    }

    #[test]
    fn default_workers_are_capped_by_memory_and_never_exceed_the_processors_share() {
        // 12 threads: 9 by the processors, 8 with 32 GiB (reported as 31).
        assert_eq!(default_workers_for(12, Some(31)), 9);
        assert_eq!(default_workers_for(12, Some(32)), 9);
        assert_eq!(default_workers_for(24, Some(31)), 12);
        assert_eq!(default_workers_for(12, Some(15)), 4);
        assert_eq!(default_workers_for(12, Some(23)), 6);
        assert_eq!(default_workers_for(12, Some(63)), 9);
        assert_eq!(default_workers_for(12, None), 8);
        // A large PC keeps what it had without the cap.
        assert_eq!(default_workers_for(32, Some(63)), 16);
        assert_eq!(default_workers_for(32, Some(127)), 24);
        assert_eq!(default_workers_for(64, Some(255)), 24);
        // Never fewer than 2, and memory never raises the count.
        assert_eq!(default_workers_for(1, Some(7)), 2);
        assert_eq!(default_workers_for(4, Some(127)), 3);
    }

    fn test_shader(stage: &'static str, name: &str) -> Arc<Shader> {
        Arc::new(Shader {
            stage,
            hash: name.to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
        })
    }

    fn pending(stage: &'static str, name: &str) -> Arc<Pending> {
        Arc::new(Pending::new(vec![test_shader(stage, name)], None))
    }

    fn drained(queue: &mut Queue) -> Vec<String> {
        std::iter::from_fn(|| queue.pop(0)).map(|p| p.shaders[0].hash.clone()).collect()
    }

    #[test]
    fn queue_makes_asked_first_then_compute_then_graphics() {
        let mut queue = Queue::new();
        let [v1, c1, v2, c2] =
            [pending("vertex", "v1"), pending("compute", "c1"), pending("vertex", "v2"), pending("compute", "c2")];
        for p in [&v1, &c1, &v2, &c2] {
            assert_eq!(queue.push(p, QUEUED), Some(true));
        }
        // Queued again changes nothing; asked for, it goes ahead of all.
        assert_eq!(queue.push(&v1, QUEUED), None);
        assert_eq!(queue.push(&v2, REQUESTED), Some(false));
        assert_eq!(drained(&mut queue), ["v2", "c1", "c2", "v1"]);
        assert_eq!(v1.queue_state.load(Ordering::Relaxed), MAKING);
    }

    fn shader(stage: &'static str, name: &str) -> Arc<Shader> {
        Arc::new(Shader {
            stage,
            hash: name.to_owned(),
            container: Default::default(),
            translated: OnceLock::new(),
            quad: OnceLock::new(),
        })
    }

    /// What worker `worker` pops, by its shaders' names.
    fn took(queue: &mut Queue, worker: usize) -> String {
        let p = queue.pop(worker).expect("a pipeline queued");
        p.shaders.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>().join("+")
    }

    #[test]
    fn graphics_lane_passes_over_a_shader_another_worker_compiles_first() {
        let [m1, m2, m3, m4] = ["m1", "m2", "m3", "m4"].map(|n| shader("mesh", n));
        let [pa, pb, pc, pd, pe, pf, pg] = ["pa", "pb", "pc", "pd", "pe", "pf", "pg"].map(|n| shader("pixel", n));
        let of = |m: &Arc<Shader>, p: &Arc<Shader>| Arc::new(Pending::new(vec![m.clone(), p.clone()], None));
        let mut queue = Queue::new();
        let [a1, a2, b1, c1] = [of(&m1, &pa), of(&m1, &pb), of(&m2, &pc), of(&m3, &pd)];
        for p in [&a1, &a2, &b1, &c1] {
            queue.push(p, QUEUED);
        }
        assert_eq!(took(&mut queue, 0), "m1+pa");
        // m1 is being compiled by worker 0: a2 waits, not compiled twice.
        assert_eq!(took(&mut queue, 1), "m2+pc");
        // One asked for by a draw goes first all the same.
        let asked = of(&m1, &pe);
        queue.push(&asked, REQUESTED);
        assert_eq!(took(&mut queue, 2), "m1+pe");
        // Worker 0 made a1: m1 is compiled, a2 is next again, in order.
        assert_eq!(took(&mut queue, 0), "m1+pb");
        assert_eq!(took(&mut queue, 1), "m3+pd");
        // With none to pass to, the front one is made anyway.
        let [e1, e2] = [of(&m4, &pf), of(&m4, &pg)];
        queue.push(&e1, QUEUED);
        queue.push(&e2, QUEUED);
        assert_eq!(took(&mut queue, 0), "m4+pf");
        assert_eq!(took(&mut queue, 1), "m4+pg");
        assert!(queue.pop(2).is_none());
        // A quad mask variant shares its base's mesh program, not its pixel one.
        let quad = Pending::quad_of(&a1);
        let [base, variant] = [a1.stage_keys().collect::<Vec<_>>(), quad.stage_keys().collect::<Vec<_>>()];
        assert_eq!(base[0], variant[0]);
        assert_ne!(base[1], variant[1]);
    }

    #[test]
    fn queue_passes_over_one_a_title_thread_claimed() {
        let mut queue = Queue::new();
        let [a, b] = [pending("compute", "a"), pending("compute", "b")];
        queue.push(&a, QUEUED);
        queue.push(&b, QUEUED);
        a.queue_state.store(MAKING, Ordering::Relaxed);
        assert_eq!(drained(&mut queue), ["b"]);
    }

    #[test]
    fn hold_priority_switch_parses() {
        assert!(parse_raise_in_hold(Some("normal")));
        assert!(parse_raise_in_hold(Some(" 1 ")));
        assert_eq!(parse_raise_in_hold(Some("other")), RAISE_IN_HOLD_DEFAULT);
        assert!(!parse_raise_in_hold(Some("Below")));
        assert_eq!(parse_raise_in_hold(None), RAISE_IN_HOLD_DEFAULT);
    }

    #[test]
    fn the_hold_has_a_worker_for_each_processor_within_the_memory_and_the_extra_leave_after() {
        assert_eq!(hold_workers_for(12, Some(31)), 12);
        assert_eq!(hold_workers_for(12, Some(15)), 4);
        assert_eq!(hold_workers_for(12, Some(23)), 6);
        assert_eq!(hold_workers_for(16, Some(31)), 12);
        assert_eq!(hold_workers_for(32, Some(63)), 16);
        assert_eq!(hold_workers_for(64, Some(255)), 24);
        assert_eq!(hold_workers_for(1, None), 2);
        for (logical, ram) in [(1, None), (4, Some(7)), (12, Some(31)), (32, Some(127)), (128, Some(15))] {
            assert!(hold_workers_for(logical, ram) >= default_workers_for(logical, ram), "{logical} {ram:?}");
        }
        // Workers 0..9 stay; 9..12 leave once the hold is over, not before.
        assert!(!leaves(8, 9, false));
        assert!(!leaves(9, 9, true));
        assert!(leaves(9, 9, false));
        assert!(leaves(11, 9, false));
    }

    #[test]
    fn a_preload_run_leaves_when_the_writer_has_none_queued_or_at_its_limit() {
        let s = Duration::from_secs;
        assert!(!flushed(5, s(0), s(120)));
        assert!(!flushed(5, s(119), s(120)));
        assert!(flushed(5, s(120), s(120)));
        // Not in its first second: the last blobs may not be queued yet.
        assert!(!flushed(0, Duration::from_millis(500), s(120)));
        assert!(flushed(0, s(1), s(120)));
        assert!(flushed(0, s(0), s(0)));
    }

    #[test]
    fn a_wait_is_said_only_when_long_and_in_play() {
        assert!(long_in_play(LONG_WAIT, false));
        assert!(long_in_play(Duration::from_secs(5), false));
        assert!(!long_in_play(LONG_WAIT - Duration::from_millis(1), false));
        assert!(!long_in_play(Duration::from_secs(5), true));
    }

    #[test]
    fn workers_are_raised_only_while_the_title_is_held_and_only_if_asked() {
        assert!(raised_now(true, true));
        assert!(!raised_now(false, true));
        assert!(!raised_now(true, false));
        assert!(!raised_now(false, false));
    }

    #[test]
    fn hold_pipelines_flag_respects_skip_and_preload_override() {
        assert!(parse_hold_pipelines(None, None, None));
        assert!(!parse_hold_pipelines(None, None, Some("0")));
        assert!(!parse_hold_pipelines(None, Some("1"), None));
        assert!(parse_hold_pipelines(Some("1"), Some("1"), Some("0")));
        assert!(!parse_hold_pipelines(Some("0"), None, Some("0")));
        assert!(waits_for_all_when(0x1234, true));
        assert!(!waits_for_all_when(0x1234, false));
        assert!(!waits_for_all_when(0, true));
    }

    #[test]
    fn drawn_pipeline_residency_defaults_on_with_opt_out_and_commit_guard() {
        assert!(parse_keep_drawn_pipelines(None));
        assert!(parse_keep_drawn_pipelines(Some("")));
        assert!(parse_keep_drawn_pipelines(Some("1")));
        assert!(parse_keep_drawn_pipelines(Some("on")));
        assert!(!parse_keep_drawn_pipelines(Some("0")));
        assert!(!parse_keep_drawn_pipelines(Some("off")));
        assert!(!parse_keep_drawn_pipelines(Some("FALSE")));
        assert!(!parse_keep_drawn_pipelines(Some(" no ")));

        assert!(drawn_commit_headroom_low(DRAWN_LOW_COMMIT_HEADROOM_BYTES - 1));
        assert!(!drawn_commit_headroom_low(DRAWN_LOW_COMMIT_HEADROOM_BYTES));
        assert!(!drawn_commit_headroom_low(16 << 30));
    }

    #[test]
    fn bake_and_on_disk_graphics_pipelines_wait_without_starvation() {
        let bake = Pending::new(vec![test_shader("pixel", crate::draw::BAKE_PIXEL_SHADERS[0])], None);
        assert!(bake.is_one_shot_bake());
        assert!(bake.lasting());

        let compute = pending("compute", "c1");
        assert!(!compute.is_one_shot_bake());
        assert!(compute.lasting());

        let gfx = Pending::new(vec![test_shader("vertex", "v1"), test_shader("pixel", "p1")], None);
        assert!(!gfx.is_one_shot_bake());
        assert!(!gfx.lasting());

        // One-shot bakes always wait in full regardless of compute waits or hold mode.
        assert_eq!(wait_policy(true, false, false, false, false), WaitPolicy::WaitFor);
        assert_eq!(wait_policy(true, false, false, false, true), WaitPolicy::WaitFor);
        // Cached graphics blobs wait in full when watchdog heartbeat exists.
        assert_eq!(wait_policy(false, false, false, true, true), WaitPolicy::WaitFor);
        assert_eq!(wait_policy(false, false, false, true, false), WaitPolicy::BudgetedThenLasting);
        // Compute dispatches only wait in full when hold mode is on.
        assert_eq!(wait_policy(false, true, false, true, true), WaitPolicy::BudgetedThenLasting);
        assert_eq!(wait_policy(false, true, true, false, true), WaitPolicy::WaitFor);
    }

    #[test]
    fn commit_guard_pauses_at_the_floor_and_resumes_past_the_margin() {
        const GIB: u64 = 1 << 30;
        // Not paused: pauses only below the 4 GiB floor.
        assert!(!next_drawn_commit_low(false, 5 * GIB));
        assert!(!next_drawn_commit_low(false, 4 * GIB));
        assert!(next_drawn_commit_low(false, 4 * GIB - 1));
        // Paused: stays paused between the floor and 6 GiB, resumes at 6 GiB.
        assert!(next_drawn_commit_low(true, 3 * GIB));
        assert!(next_drawn_commit_low(true, 5 * GIB));
        assert!(!next_drawn_commit_low(true, 6 * GIB));
        assert!(!next_drawn_commit_low(true, 20 * GIB));
    }

    #[test]
    fn quad_mask_variants_stay_resident_only_while_commit_headroom_holds() {
        assert!(keeps_quad_variant(true, false));
        assert!(!keeps_quad_variant(true, true));
        assert!(!keeps_quad_variant(false, false));
        assert!(!keeps_quad_variant(false, true));
    }

    #[test]
    fn quad_mask_variants_are_not_waited_for_by_default() {
        let b = Some(Duration::from_millis(8));
        for budget in [None, b] {
            for dropped_once in [false, true] {
                assert_eq!(budgeted_wait(false, true, dropped_once, budget, false), BudgetedWait::SkipQuadVariant);
                assert_eq!(budgeted_wait(true, true, dropped_once, budget, false), BudgetedWait::DefaultPath);
            }
        }
        assert_eq!(budgeted_wait(false, false, false, None, false), BudgetedWait::DefaultPath);
        assert_eq!(budgeted_wait(true, false, false, None, false), BudgetedWait::DefaultPath);
        assert_eq!(
            budgeted_wait(false, false, false, b, false),
            BudgetedWait::Wait(Duration::from_millis(8))
        );
        assert_eq!(budgeted_wait(false, false, true, b, false), BudgetedWait::DefaultPath);
        // With quad_variant_waits = true and unset budget, DefaultPath is kept.
        assert_eq!(budgeted_wait(false, true, false, None, true), BudgetedWait::DefaultPath);
    }

    #[test]
    fn blocked_time_counts_the_whole_wait_past_the_frame_budget() {
        static SPENT: Mutex<(u64, Duration)> = Mutex::new((u64::MAX, Duration::ZERO));
        let before = BLOCKED_US.load(Ordering::Relaxed);
        run_with_frame_budget(&SPENT, Duration::from_millis(2), 42, |left| {
            assert!(left <= Duration::from_millis(2));
            std::thread::sleep(Duration::from_millis(20));
        });
        let added = BLOCKED_US.load(Ordering::Relaxed).saturating_sub(before);
        assert!(added >= 10_000, "only {added} us of a >=20 ms wait counted");
    }

    #[test]
    fn no_hold_burst_keeps_extra_workers_until_3d_entry() {
        assert!(no_hold_burst_active(false, false));
        assert!(!no_hold_burst_active(false, true));
        assert!(!no_hold_burst_active(true, false));
        assert!(!no_hold_burst_active(true, true));

        assert!(!leaves(2, 2, no_hold_burst_active(false, false)));
        assert!(leaves(2, 2, no_hold_burst_active(false, true)));
        assert!(!leaves(1, 2, no_hold_burst_active(false, true)));
    }

    #[test]
    fn no_hold_scales_steady_workers_and_keeps_burst() {
        assert_eq!(steady_no_hold_worker_cap(8), 2);
        assert_eq!(steady_no_hold_worker_cap(12), 3);
        assert_eq!(steady_no_hold_worker_cap(16), 4);

        // 12-thread / 15-16 GiB with hold disabled caps steady workers at 3 and bursts to 4 before 3D.
        assert_eq!(resolve_worker_counts(12, Some(15), Some(4), false), (3, 4));
        assert_eq!(resolve_worker_counts(12, Some(15), Some(2), false), (2, 4));
        assert_eq!(resolve_worker_counts(12, Some(15), None, false), (3, 4));
        assert_eq!(resolve_worker_counts(12, Some(15), Some(1), false), (1, 1));
    }

    #[test]
    fn hold_mode_queues_only_used_when_history_exists_unless_preload_all() {
        assert!(should_queue_only_used_in_hold(false, true));
        assert!(!should_queue_only_used_in_hold(false, false));
        assert!(!should_queue_only_used_in_hold(true, true));
        assert!(!should_queue_only_used_in_hold(true, false));
    }

    #[test]
    fn workers_past_two_pause_while_memory_is_short() {
        let floor = parse_pipeline_ram_floor(None);
        assert_eq!(floor, 1536 << 20);
        assert_eq!(parse_pipeline_ram_floor(Some(" 2048 ")), 2048 << 20);
        assert_eq!(parse_pipeline_ram_floor(Some("junk")), 1536 << 20);
        assert_eq!(parse_pipeline_ram_floor(Some("0")), 0);
        // The cold run's 850 MiB free: workers 2 and up wait, 0 and 1 go on.
        assert!(!pauses_for_ram(0, Some(850 << 20), floor));
        assert!(!pauses_for_ram(1, Some(850 << 20), floor));
        assert!(pauses_for_ram(2, Some(850 << 20), floor));
        assert!(pauses_for_ram(5, Some(850 << 20), floor));
        // Enough free, unknown, or no floor: all work.
        assert!(!pauses_for_ram(5, Some(4 << 30), floor));
        assert!(!pauses_for_ram(5, None, floor));
        // 1.1.2 logs: 3 GiB RAM free but 908 MiB commit headroom pauses them.
        let left = super::lower_known(Some(3 << 30), Some(908 << 20));
        assert_eq!(left, Some(908 << 20));
        assert!(pauses_for_ram(2, left, floor));
        assert_eq!(super::lower_known(None, Some(5)), Some(5));
        assert_eq!(super::lower_known(Some(7), None), Some(7));
        assert_eq!(super::lower_known(None, None), None);
        assert!(!pauses_for_ram(5, Some(0), 0));
    }

    #[test]
    fn a_panicked_make_wakes_a_waiter_and_the_worker_processes_the_next_job() {
        let p = pending("compute", "panicked");
        let next = pending("compute", "next");
        let next_made = Arc::new(AtomicBool::new(false));
        let (waiting_tx, waiting_rx) = std::sync::mpsc::channel();
        let waiter = {
            let p = p.clone();
            std::thread::spawn(move || {
                let (lock, done) = &DONE;
                let held = lock.lock().unwrap_or_else(|e| e.into_inner());
                waiting_tx.send(()).unwrap();
                let held = done
                    .wait_while(held, |_| p.made.get().is_none())
                    .unwrap_or_else(|e| e.into_inner());
                drop(held);
                p.made.get().is_some()
            })
        };
        waiting_rx.recv().unwrap();
        let worker = {
            let p = p.clone();
            let next = next.clone();
            let next_made = next_made.clone();
            std::thread::spawn(move || {
                p.catch_make(|| std::panic::resume_unwind(Box::new("simulated pipeline panic")));
                next.catch_make(|| next_made.store(true, Ordering::Relaxed));
            })
        };
        assert!(waiter.join().unwrap(), "panic result was not published to the waiter");
        worker.join().unwrap();
        assert!(matches!(p.made.get(), Some(None)));
        assert!(next_made.load(Ordering::Relaxed), "worker did not process its next job");
    }

    #[test]
    fn a_cached_description_keys_as_the_plain_hash_does() {
        let hash = "0123456789abcdef";
        let long = "s".repeat(1100);
        let name_sets: [&[(&str, &str)]; 6] = [
            &[],
            &[("compute", hash)],
            &[("vertex", hash), ("pixel", hash)],
            &[("mesh", hash), ("amplification", hash), ("pixel", hash)],
            &[(&long[..1008], hash)],
            &[(&long, hash)],
        ];
        let lengths = [
            0, 1, 950, 981, 982, 1001, 1023, 1024, 1025, 2000, 2047, 2048, 2049, 3071, 3072, 4095,
            4096, 4097, 5000, 8192, 9001,
        ];
        for len in lengths {
            let text: String = (0..len).map(|i| char::from(b'!' + (i * 7 % 90) as u8)).collect();
            let described = Described::new(text.clone());
            for names in name_sets.iter().chain(&name_sets) {
                let plain = key_of_described(names.iter().copied(), &text);
                assert_eq!(described.key(names.iter().copied()), plain, "text of {len} bytes after {names:?}");
            }
        }
    }

    #[test]
    fn different_hashes_of_the_same_length_share_only_the_right_subtrees() {
        let text = "s".repeat(4097);
        let described = Described::new(text.clone());
        let first = [("compute", "0123456789abcdef")];
        let second = [("compute", "fedcba9876543210")];
        let first_plain = key_of_described(first.iter().copied(), &text);
        let second_plain = key_of_described(second.iter().copied(), &text);
        assert_ne!(first_plain, second_plain);
        assert_eq!(described.key(first.iter().copied()), first_plain);
        assert_eq!(described.key(second.iter().copied()), second_plain);
        assert_eq!(described.key(first.iter().copied()), first_plain);
    }

    #[test]
    fn lasting_wait_cap_preserves_full_wait_for_cull_bake_and_startup() {
        let cap = std::time::Duration::from_millis(50);
        assert_eq!(super::lasting_wait_cap_for(cap, false, false, false), cap);
        assert_eq!(super::lasting_wait_cap_for(cap, true, false, false), super::LASTING_FRAME);
        assert_eq!(super::lasting_wait_cap_for(cap, false, true, false), super::LASTING_FRAME);
        assert_eq!(super::lasting_wait_cap_for(cap, false, false, true), super::LASTING_FRAME);
        assert_eq!(
            super::lasting_wait_cap_for(std::time::Duration::from_secs(10), false, false, false),
            super::LASTING_FRAME
        );

        let cull_shader = Arc::new(crate::pipeline::Shader {
            stage: "compute",
            hash: "0000000000000001".to_owned(),
            container: b"DXBC_CS_Tree_BatchCull_Wrapped".to_vec(),
            translated: std::sync::OnceLock::new(),
            quad: std::sync::OnceLock::new(),
        });
        assert!(Pending::new(vec![cull_shader], None).culls());
        assert!(!pending("compute", "non_cull").culls());
    }

    #[test]
    fn memory_cap_scales_for_mid_range_and_high_ram() {
        assert_eq!(super::memory_cap(Some(16)), 4);
        assert_eq!(super::memory_cap(Some(24)), 6);
        assert_eq!(super::memory_cap(Some(32)), 12);
        assert_eq!(super::memory_cap(Some(64)), 16);
        assert_eq!(super::memory_cap(Some(128)), 24);
        assert_eq!(super::memory_cap(None), 8);
    }

    #[test]
    fn queue_pop_graphics_skips_compiling_stage_conflicts_with_o1_keys() {
        let mut q = Queue::new();
        let shared = test_shader("pixel", "shared_ps");
        let other = test_shader("pixel", "other_ps");
        let p_conflict_a = Arc::new(Pending::new(vec![shared.clone()], None));
        let p_conflict_b = Arc::new(Pending::new(vec![shared], None));
        let p_independent = Arc::new(Pending::new(vec![other], None));
        q.push(&p_conflict_a, QUEUED);
        q.push(&p_conflict_b, QUEUED);
        q.push(&p_independent, QUEUED);

        let first = q.pop(0).expect("first worker pops p_conflict_a");
        assert!(Arc::ptr_eq(&first, &p_conflict_a));

        // Second worker should skip p_conflict_b (same stage key active on worker 0)
        // and select p_independent first.
        let second = q.pop(1).expect("second worker pops independent pipeline");
        assert!(Arc::ptr_eq(&second, &p_independent));

        // Once worker 0 completes, p_conflict_b becomes available without skipping.
        q.done(0);
        let third = q.pop(0).expect("remaining pipeline pops after done");
        assert!(Arc::ptr_eq(&third, &p_conflict_b));
        assert!(q.pop(0).is_none());
    }
}
