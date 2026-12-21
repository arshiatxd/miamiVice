// --- Console Frame Event Clock & Wait Pacing ---
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);

/// Minimum frame interval override from `MIVC_FRAME_RATE` / `LARP_FRAME_RATE` when uncapped or > 60 FPS.
fn parse_frame_cap_interval(raw: Option<&str>) -> Option<Duration> {
    let text = raw?.trim().to_ascii_lowercase();
    if matches!(text.as_str(), "0" | "unlimited" | "uncapped" | "off") {
        return Some(Duration::from_millis(1));
    }
    let fps = text.parse::<u64>().ok()?;
    if fps <= 60 {
        return None;
    }
    Some(Duration::from_micros((1_000_000 / fps.min(1000)).max(1000)))
}

static TARGET_FPS: AtomicU32 = AtomicU32::new(u32::MAX);

fn parse_target_fps(raw: Option<&str>) -> Option<u32> {
    let text = raw?.trim().to_ascii_lowercase();
    if matches!(text.as_str(), "0" | "unlimited" | "uncapped" | "off") {
        return None;
    }
    let fps = text.parse::<u32>().ok()?;
    (fps > 0 && fps < 999).then_some(fps)
}

/// Sets the live displayed-FPS frame lock (0/None/999+ disables locking).
pub fn set_target_fps(fps: Option<u32>) {
    TARGET_FPS.store(fps.filter(|&f| f > 0 && f < 999).unwrap_or(0), Ordering::Relaxed);
}

fn target_fps() -> Option<u32> {
    let cur = TARGET_FPS.load(Ordering::Relaxed);
    if cur != u32::MAX {
        return (cur > 0).then_some(cur);
    }
    let parsed = parse_target_fps(mivc_core::env("MIVC_FRAME_RATE").ok().as_deref()).unwrap_or(0);
    let _ = TARGET_FPS.compare_exchange(u32::MAX, parsed, Ordering::Relaxed, Ordering::Relaxed);
    let now = TARGET_FPS.load(Ordering::Relaxed);
    (now > 0).then_some(now)
}

fn active_fg_multiplier() -> u32 {
    if let Some((_, shown)) = crate::xefg::status()
        && shown > 1
    {
        return shown;
    }
    if crate::slfg::live() {
        let shown = crate::slfg::shown_per_frame();
        if shown > 1 {
            return shown;
        }
    }
    let each = crate::dlssfg::generated_each();
    if each > 0 { each + 1 } else { 1 }
}

/// Computes raw frame interval so `displayed FPS = raw FPS * fg_mult` locks at `target_fps`.
fn locked_interval(base: Duration, target_fps: Option<u32>, fg_mult: u32) -> Duration {
    if let Some(cap) = target_fps.filter(|&f| f > 0 && f < 999) {
        let mult = u64::from(fg_mult.max(1));
        let cap_iv = Duration::from_micros((1_000_000u64 * mult) / u64::from(cap));
        return base.max(cap_iv);
    }
    base
}

fn env_frame_cap_interval() -> Option<Duration> {
    static CAP: OnceLock<Option<Duration>> = OnceLock::new();
    *CAP.get_or_init(|| {
        let raw = mivc_core::env("MIVC_FRAME_RATE").ok();
        let cap = parse_frame_cap_interval(raw.as_deref());
        if let Some(d) = cap {
            tracing::info!(?d, "frame interval: env cap override active");
        }
        cap
    })
}

fn effective_interval(title_interval: Duration) -> Duration {
    match env_frame_cap_interval() {
        Some(cap) => title_interval.min(cap),
        None => title_interval,
    }
}

/// Minimum world draws per frame separating loading/menus from active gameplay.
const NO_WORLD_DRAWS: u64 = 50;

/// The loading floor's rate when `MIVC_LOADING_FPS` is not set.
const DEFAULT_LOADING_FPS: u64 = 60;

/// Pipelines count as being made this long after the queue last held one,
/// so that a gap between two batches does not lift the floor for a moment.
const MAKING_LINGER: Duration = Duration::from_secs(2);

/// Frame interval floor (`MIVC_LOADING_FPS`, default 60) while pipelines compile off-world.
fn parse_loading_floor(raw: Option<&str>) -> Option<Duration> {
    let per_second = |fps: u64| Some(Duration::from_micros(1_000_000 / fps.clamp(10, 1000)));
    let Some(text) = raw.map(|t| t.trim().to_ascii_lowercase()) else {
        return per_second(DEFAULT_LOADING_FPS);
    };
    if matches!(text.as_str(), "off" | "no" | "false") {
        return None;
    }
    match text.parse::<u64>() {
        Ok(0) => None,
        Ok(fps) => per_second(fps),
        Err(_) => per_second(DEFAULT_LOADING_FPS),
    }
}

fn loading_floor() -> Option<Duration> {
    static FLOOR: OnceLock<Option<Duration>> = OnceLock::new();
    *FLOOR.get_or_init(|| {
        let floor = parse_loading_floor(mivc_core::env("MIVC_LOADING_FPS").ok().as_deref());
        tracing::info!(
            ?floor,
            "frame interval: shortest while pipelines are being made and no world is on screen (MIVC_LOADING_FPS)"
        );
        floor
    })
}

/// Draws a frame over the host's last second ([`note_second`]); none
/// before the first, which counts as no world.
static DRAWS_PER_FRAME: AtomicU64 = AtomicU64::new(0);

/// The host's figures for a second: how many frames it presented and how
/// many draws a frame they made.
pub(crate) fn note_second(frames: f64, draws_per_frame: f64) {
    if frames >= 1.0 && draws_per_frame.is_finite() {
        DRAWS_PER_FRAME.store(draws_per_frame.max(0.0) as u64, Ordering::Relaxed);
    }
}

/// Effective tick interval (`asked` clamped up to `floor` during off-world pipeline builds).
fn wanted_interval(asked: Duration, floor: Option<Duration>, draws_per_frame: u64, making: bool) -> Duration {
    match floor {
        Some(floor) if making && draws_per_frame < NO_WORLD_DRAWS => asked.max(floor),
        _ => asked,
    }
}

struct Clock {
    start: Instant,
    interval: Duration,
    /// Title interval after `MIVC_FRAME_RATE` cap.
    asked: Duration,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
    /// When the pipeline queue last held one ([`MAKING_LINGER`]).
    making_seen: Option<Instant>,
}

static CLOCK: Mutex<Option<Clock>> = Mutex::new(None);
static FRAME: AtomicU64 = AtomicU64::new(0);

fn clock() -> std::sync::MutexGuard<'static, Option<Clock>> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: configures the title's frame interval (`length` in microseconds).
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let requested = match length {
        0 => SIXTIETH,
        us => Duration::from_micros(u64::from(us)),
    };
    let interval = effective_interval(requested);
    tracing::info!(?interval, ?requested, "frame interval: asked by the title");
    // A new interval starts from now, after the last tick handed out.
    let first = LAST
        .iter()
        .map(|t| t.load(Ordering::Relaxed))
        .max()
        .unwrap_or(0);
    *clock() = Some(Clock {
        start: Instant::now(),
        interval,
        asked: interval,
        first,
        making_seen: None,
    });
    S_OK
}

/// The clock's interval now (a sixtieth before the title set one).
fn clock_interval() -> Duration {
    clock().as_ref().map_or(SIXTIETH, |c| c.interval)
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

/// Per event kind (origin, vblank, flip and later kinds): the last tick a
/// wait for it ended on.
static LAST: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn last(kind: u32) -> &'static AtomicU64 {
    &LAST[(kind as usize).min(LAST.len() - 1)]
}

/// The next monotonic tick for event `kind` and its absolute deadline.
fn next_tick(kind: u32) -> (u64, Instant) {
    let mut clock = clock();
    let c = clock.get_or_insert_with(|| {
        let asked = effective_interval(SIXTIETH);
        Clock {
            start: Instant::now(),
            interval: asked,
            asked,
            first: 0,
            making_seen: None,
        }
    });
    let now = Instant::now();
    if crate::pipeline::making() > 0 {
        c.making_seen = Some(now);
    }
    let making = c.making_seen.is_some_and(|t| now.duration_since(t) < MAKING_LINGER);
    let wanted = locked_interval(
        wanted_interval(
            c.asked,
            loading_floor(),
            DRAWS_PER_FRAME.load(Ordering::Relaxed),
            making,
        ),
        target_fps(),
        active_fg_multiplier(),
    );
    if wanted != c.interval {
        // A new interval starts from now, after the last tick handed out, as
        // one the title sets does.
        c.first = LAST.iter().map(|t| t.load(Ordering::Relaxed)).max().unwrap_or(0);
        c.start = Instant::now();
        c.interval = wanted;
        tracing::info!(
            interval = ?wanted,
            held = wanted > c.asked,
            "frame interval: held to the loading floor while pipelines are being made and no world is drawn (held=false: the title's again)"
        );
    }
    let elapsed = c.start.elapsed().as_nanos();
    let interval = c.interval.as_nanos().max(1);
    let tick =
        (c.first + (elapsed / interval + 1) as u64).max(last(kind).load(Ordering::Relaxed) + 1);
    let at = u128::from(tick - c.first) * interval;
    (tick, c.start + Duration::from_nanos(at.min(u128::from(u64::MAX)) as u64))
}

// --- High-Resolution Frame Wait ---

struct HighResTimer(windows::Win32::Foundation::HANDLE);

impl HighResTimer {
    fn new() -> Option<Self> {
        use windows::Win32::System::Threading::{
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, TIMER_ALL_ACCESS,
        };
        // SAFETY: creating a thread-local anonymous waitable timer.
        let handle = unsafe {
            CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0)
        }
        .ok()?;
        (!handle.is_invalid()).then_some(Self(handle))
    }

    fn wait(&self, dur: Duration) -> bool {
        use windows::Win32::Foundation::WAIT_OBJECT_0;
        use windows::Win32::System::Threading::{SetWaitableTimer, WaitForSingleObject};
        let due_100ns = -((dur.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
        // SAFETY: valid owned timer handle and valid relative due-time pointer.
        unsafe {
            if SetWaitableTimer(self.0, &due_100ns, 0, None, None, false).is_err() {
                return false;
            }
            WaitForSingleObject(self.0, u32::MAX) == WAIT_OBJECT_0
        }
    }
}

impl Drop for HighResTimer {
    fn drop(&mut self) {
        // SAFETY: owned waitable timer handle.
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

thread_local! {
    static FRAME_TIMER: RefCell<Option<HighResTimer>> = RefCell::new(HighResTimer::new());
}

/// Blocks until an absolute `deadline` (no drift from lock or bookkeeping time); the time blocked.
fn sleep_until(deadline: Instant) -> Duration {
    let began = Instant::now();
    let margin = Duration::from_micros(450);
    let remaining = deadline.saturating_duration_since(began);
    if remaining > margin {
        let coarse = remaining - margin;
        let waited = FRAME_TIMER.with(|cell| cell.borrow().as_ref().is_some_and(|t| t.wait(coarse)));
        if !waited {
            // The plain sleep overshoots by up to ~1 ms, so it stops earlier and spins longer.
            std::thread::sleep(coarse.saturating_sub(Duration::from_millis(1)));
        }
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
    began.elapsed()
}

/// Resolves `(tick, sleep_duration, signalled)` so missed ticks fire immediately without sleeping.
fn resolve_tick_wait(tick: u64, last_tick: u64, wait: Duration, limit: Duration) -> (u64, Duration, bool) {
    if tick > last_tick + 1 {
        return (tick - 1, Duration::ZERO, true);
    }
    if wait > limit {
        (tick, limit, false)
    } else {
        (tick, wait, true)
    }
}

/// Device method: waits until the next tick (or timeout) and returns an origin token.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    mivc_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let entered = Instant::now();
    let (next, due) = next_tick(kind);
    let raw_wait = due.saturating_duration_since(entered);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    let _timed = crate::framewaits::call(if limit < clock_interval() {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    let prev = last(kind).load(Ordering::Relaxed);
    let (tick, wait, signalled) = resolve_tick_wait(next, prev, raw_wait, limit);
    let blocked = if wait.is_zero() {
        Duration::ZERO
    } else {
        sleep_until(if signalled { due } else { entered + limit })
    };
    crate::framewaits::slept(blocked.as_micros() as u64);
    let hr = if signalled {
        last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    } else {
        TIMEOUT
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, blocked.as_micros() as u64);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        mivc_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick,
        wait_us = wait.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_frame_cap_interval_unlocks_loading_and_high_refresh() {
        assert_eq!(parse_frame_cap_interval(None), None);
        assert_eq!(parse_frame_cap_interval(Some("60")), None);
        assert_eq!(parse_frame_cap_interval(Some("30")), None);
        assert_eq!(parse_frame_cap_interval(Some("120")), Some(Duration::from_micros(8333)));
        assert_eq!(parse_frame_cap_interval(Some("1000")), Some(Duration::from_millis(1)));
        assert_eq!(parse_frame_cap_interval(Some("unlimited")), Some(Duration::from_millis(1)));
        assert_eq!(parse_frame_cap_interval(Some("0")), Some(Duration::from_millis(1)));
    }

    #[test]
    fn locked_interval_scales_raw_frame_pacing_for_active_frame_generation() {
        let fast = Duration::from_micros(8_333);
        assert_eq!(locked_interval(fast, Some(60), 2), Duration::from_micros(33_333));
        assert_eq!(locked_interval(fast, Some(60), 4), Duration::from_micros(66_666));
        assert_eq!(locked_interval(fast, Some(120), 4), Duration::from_micros(33_333));
        assert_eq!(locked_interval(fast, Some(30), 2), Duration::from_micros(66_666));
        assert_eq!(locked_interval(fast, Some(40), 4), Duration::from_micros(100_000));
        assert_eq!(locked_interval(fast, None, 4), fast);
        assert_eq!(locked_interval(fast, Some(1000), 4), fast);
    }

    #[test]
    fn loading_floor_reads_frames_a_second() {
        let sixty = Some(Duration::from_micros(16_666));
        assert_eq!(parse_loading_floor(None), sixty);
        assert_eq!(parse_loading_floor(Some("")), sixty);
        assert_eq!(parse_loading_floor(Some("junk")), sixty);
        assert_eq!(parse_loading_floor(Some("30")), Some(Duration::from_micros(33_333)));
        assert_eq!(parse_loading_floor(Some(" 120 ")), Some(Duration::from_micros(8_333)));
        assert_eq!(parse_loading_floor(Some("5")), Some(Duration::from_millis(100)));
        assert_eq!(parse_loading_floor(Some("0")), None);
        assert_eq!(parse_loading_floor(Some("OFF")), None);
    }

    #[test]
    fn the_floor_holds_only_while_pipelines_are_made_with_no_world() {
        let uncapped = Duration::from_millis(1);
        let floor = Some(Duration::from_micros(16_666));
        // A cold run's title screen: 11 draws a frame, 59,000 queued.
        assert_eq!(wanted_interval(uncapped, floor, 11, true), Duration::from_micros(16_666));
        // The world, nothing to make, or no floor: the title's own interval.
        assert_eq!(wanted_interval(uncapped, floor, 2_755, true), uncapped);
        assert_eq!(wanted_interval(uncapped, floor, 11, false), uncapped);
        assert_eq!(wanted_interval(uncapped, None, 11, true), uncapped);
        // A title paced at 30 is never sped up.
        let thirty = Duration::from_micros(33_333);
        assert_eq!(wanted_interval(thirty, floor, 11, true), thirty);
    }

    #[test]
    fn sleep_until_holds_absolute_deadlines() {
        let past = Instant::now();
        assert!(sleep_until(past) < Duration::from_millis(1));
        let due = Instant::now() + Duration::from_millis(3);
        sleep_until(due);
        assert!(Instant::now() >= due);
    }

    #[test]
    fn resolve_tick_wait_fires_elapsed_ticks_immediately() {
        use super::resolve_tick_wait;
        let wait = Duration::from_millis(12);
        // Missed tick (next > prev + 1): signals immediately even for short poll timeouts.
        assert_eq!(
            resolve_tick_wait(5, 2, wait, Duration::from_millis(4)),
            (4, Duration::ZERO, true)
        );
        assert_eq!(
            resolve_tick_wait(5, 2, wait, Duration::ZERO),
            (4, Duration::ZERO, true)
        );
        // Next tick on schedule with shorter poll limit: times out after limit.
        assert_eq!(
            resolve_tick_wait(3, 2, wait, Duration::from_millis(5)),
            (3, Duration::from_millis(5), false)
        );
        // Next tick within limit: waits and signals.
        assert_eq!(
            resolve_tick_wait(3, 2, wait, Duration::from_millis(20)),
            (3, wait, true)
        );
    }
}
