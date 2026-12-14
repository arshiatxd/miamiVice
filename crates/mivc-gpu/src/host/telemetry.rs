//! Always-on zero-GPU-query CPU submission & frame-span telemetry.

use std::sync::atomic::{AtomicU64, Ordering};

/// Per-stage microsecond accumulators inside [`super::Host::submit`] plus submission
/// count (`[14]`) and presented frame count (`[15]`) over the frame window.
/// Always active with minimal CPU-only overhead (zero GPU queries).
pub(super) static SUBMIT_STAGES: [AtomicU64; 16] = [const { AtomicU64::new(0) }; 16];

/// Additional CPU frame breakdown accumulators in microseconds / counts.
/// Always active with minimal CPU-only overhead (zero GPU queries).
pub(super) static FRAME_BREAKDOWN_US: [AtomicU64; 11] = [const { AtomicU64::new(0) }; 11];
pub(super) const FB_PRESENT_US: usize = 0;
const FB_QUEUE_EXEC_US: usize = 1;
const FB_QUEUE_SIGNAL_US: usize = 2;
const FB_QUEUE_WAIT_US: usize = 3;
const FB_PRESENT_RELEASE_US: usize = 4;
const FB_PRESENT_TOTAL_US: usize = 5;
const FB_LIST_RECORD_US: usize = 6;
const FB_SUBRENDER_PHASES_US: usize = 7;
const FB_TITLE_FENCE_WAIT_US: usize = 8;
const FB_TITLE_SLEEP_US: usize = 9;
const FB_TITLE_SLEEP0_COUNT: usize = 10;

/// Sub-stage microsecond accumulators inside `SUBMIT_STAGES[10]` (`small_heap_send`).
pub(super) static SMALL_HEAP_STAGES: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
pub(super) const SH_TAKE_US: usize = 0;
pub(super) const SH_PREP_US: usize = 1;
pub(super) const SH_BEHIND_Q_US: usize = 2;
pub(super) const SH_EXEC_US: usize = 3;
pub(super) const SH_RETIRE_US: usize = 4;
pub(super) const SH_READBACK_US: usize = 5;
pub(super) const SH_SPARSE_US: usize = 6;

/// Item/byte counts inside `small_heap_send`: `[pieces, up, heap, bytes, inline_submits, copy_q_submits]`.
pub(super) static SMALL_HEAP_COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

pub(super) fn report_submit_stages(draws: f64) {
    let timed_card = crate::cardzones::times();
    if !timed_card && draws < 100.0 {
        // Drain accumulators between menu windows so spikes don't leak into world play.
        for s in &SUBMIT_STAGES {
            s.store(0, Ordering::Relaxed);
        }
        for b in &FRAME_BREAKDOWN_US {
            b.store(0, Ordering::Relaxed);
        }
        for s in &SMALL_HEAP_STAGES {
            s.store(0, Ordering::Relaxed);
        }
        for c in &SMALL_HEAP_COUNTS {
            c.store(0, Ordering::Relaxed);
        }
        return;
    }
    let frames = SUBMIT_STAGES[15].swap(0, Ordering::Relaxed);
    let subs = SUBMIT_STAGES[14].swap(0, Ordering::Relaxed);
    let s: [u64; 14] = std::array::from_fn(|i| SUBMIT_STAGES[i].swap(0, Ordering::Relaxed));
    let fb: [u64; 11] = std::array::from_fn(|i| FRAME_BREAKDOWN_US[i].swap(0, Ordering::Relaxed));
    let sh: [u64; 7] = std::array::from_fn(|i| SMALL_HEAP_STAGES[i].swap(0, Ordering::Relaxed));
    let shc: [u64; 6] = std::array::from_fn(|i| SMALL_HEAP_COUNTS[i].swap(0, Ordering::Relaxed));
    if frames == 0 {
        return;
    }
    let f = frames as f64;
    let ms = |v: u64| v as f64 / 1000.0 / f;
    let label = if timed_card { "MIVC_CARD_TIMES" } else { "cpu" };
    tracing::info!(
        "submissions in detail ({label}), per frame ({subs:.1} submissions/frame): \
         lock {s0:.2} ms, plan_blocked {s1:.2}, sweep_begin {s2:.2}, ask_once {s3:.2}, \
         steps {s4:.2}, preludes {s5:.2}, copyback {s6:.2}, flush {s7:.2}, snapshots {s8:.2}, \
         texture_send {s9:.2}, small_heap_send {s10:.2}, card_before {s11:.2}, \
         touch_order {s12:.2}, execute_after {s13:.2}; queue_exec {exec:.2} ms, present {pres:.2} ms",
        subs = subs as f64 / f,
        s0 = ms(s[0]),
        s1 = ms(s[1]),
        s2 = ms(s[2]),
        s3 = ms(s[3]),
        s4 = ms(s[4]),
        s5 = ms(s[5]),
        s6 = ms(s[6]),
        s7 = ms(s[7]),
        s8 = ms(s[8]),
        s9 = ms(s[9]),
        s10 = ms(s[10]),
        s11 = ms(s[11]),
        s12 = ms(s[12]),
        s13 = ms(s[13]),
        exec = ms(fb[FB_QUEUE_EXEC_US]),
        pres = ms(fb[FB_PRESENT_US]),
    );
    tracing::info!(
        "small_heap_send & frame cpu spans ({label}), per frame: \
         sh_take {st:.2} ms, sh_prep {sp:.2}, sh_behind_q {sb:.2}, sh_exec {se:.2}, sh_retire {sr:.2}, sh_rb {srb:.2}, sh_sparse {ssp:.2} \
         (pieces {cp:.1}, up {cu:.1}, heap {ch:.1}, {kb:.1} KiB, inline {inl:.1}, copy_q {cq:.1}); \
         spans: subrender_phases {subr:.2} ms, list_record_sum {lrec:.2}, queue_exec {qe:.2}, queue_signal {qs:.2}, queue_wait {qw:.2}, \
         present_total {pt:.2} (release_held {prh:.2}, host_present {hp:.2}), fence_wait {fw:.2}, sleep_ms {slp:.2}, sleep0 {s0c:.0}/f",
        st = ms(sh[SH_TAKE_US]),
        sp = ms(sh[SH_PREP_US]),
        sb = ms(sh[SH_BEHIND_Q_US]),
        se = ms(sh[SH_EXEC_US]),
        sr = ms(sh[SH_RETIRE_US]),
        srb = ms(sh[SH_READBACK_US]),
        ssp = ms(sh[SH_SPARSE_US]),
        cp = shc[0] as f64 / f,
        cu = shc[1] as f64 / f,
        ch = shc[2] as f64 / f,
        kb = shc[3] as f64 / 1024.0 / f,
        inl = shc[4] as f64 / f,
        cq = shc[5] as f64 / f,
        subr = ms(fb[FB_SUBRENDER_PHASES_US]),
        lrec = ms(fb[FB_LIST_RECORD_US]),
        qe = ms(fb[FB_QUEUE_EXEC_US]),
        qs = ms(fb[FB_QUEUE_SIGNAL_US]),
        qw = ms(fb[FB_QUEUE_WAIT_US]),
        pt = ms(fb[FB_PRESENT_TOTAL_US]),
        prh = ms(fb[FB_PRESENT_RELEASE_US]),
        hp = ms(fb[FB_PRESENT_US]),
        fw = ms(fb[FB_TITLE_FENCE_WAIT_US]),
        slp = ms(fb[FB_TITLE_SLEEP_US]),
        s0c = fb[FB_TITLE_SLEEP0_COUNT] as f64 / f,
    );
}

/// Records `elapsed` into the queue-execute breakdown counter (called from `queue.rs`).
pub(crate) fn note_queue_execute_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_QUEUE_EXEC_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_queue_signal_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_QUEUE_SIGNAL_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_queue_wait_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_QUEUE_WAIT_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_present_split_us(release_us: u64, total_us: u64) {
    FRAME_BREAKDOWN_US[FB_PRESENT_RELEASE_US].fetch_add(release_us, Ordering::Relaxed);
    FRAME_BREAKDOWN_US[FB_PRESENT_TOTAL_US].fetch_add(total_us, Ordering::Relaxed);
}

pub(crate) fn note_list_record_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_LIST_RECORD_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_subrender_phases_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_SUBRENDER_PHASES_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_title_fence_wait_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_TITLE_FENCE_WAIT_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_title_sleep_us(us: u64) {
    FRAME_BREAKDOWN_US[FB_TITLE_SLEEP_US].fetch_add(us, Ordering::Relaxed);
}

pub(crate) fn note_title_sleep0() {
    FRAME_BREAKDOWN_US[FB_TITLE_SLEEP0_COUNT].fetch_add(1, Ordering::Relaxed);
}
