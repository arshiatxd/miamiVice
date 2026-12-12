//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! shortcut: event offsets are ignored (every event is at the tick); tie
//! the clock to presentation if a title paces by them.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// What a frame of the world draws at least: menus, loading and black
/// screens draw a handful (`cargo xtask logstats` takes under 50 a frame
/// for a loading screen and 500 or more for the world).
const NO_WORLD_DRAWS: u64 = 50;

/// The loading floor's rate when `MIVC_LOADING_FPS` is not set.
const DEFAULT_LOADING_FPS: u64 = 60;

/// Pipelines count as being made this long after the queue last held one,
/// so that a gap between two batches does not lift the floor for a moment.
const MAKING_LINGER: Duration = Duration::from_secs(2);

/// The shortest frame interval while pipelines are being made and no world
/// is on screen: `MIVC_LOADING_FPS` frames a second (60 by default, `0` or
/// `off` for none; junk reads as the default). A run with an empty cache
/// showed its title screen at 500 to 940 frames a second with every
/// processor busy making some 60,000 pipelines; held to the title's usual
/// rate, those processors make pipelines. Loading with nothing to make
/// keeps the rate `MIVC_FRAME_RATE` gives it.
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

/// The interval the clock ticks at: the title's (`asked`, after the
/// environment's cap), or the loading floor when that is longer, while
/// pipelines are being made and the last second drew no world.
fn wanted_interval(asked: Duration, floor: Option<Duration>, draws_per_frame: u64, making: bool) -> Duration {
    match floor {
        Some(floor) if making && draws_per_frame < NO_WORLD_DRAWS => asked.max(floor),
        _ => asked,
    }
}

struct Clock {
    start: Instant,
    interval: Duration,
    /// The title's interval after the environment's cap
    /// ([`effective_interval`]); `interval` is this or the loading floor
    /// ([`wanted_interval`]).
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

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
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

/// The next tick after now and after the last one a wait for `kind` ended
/// on (an event happens once per tick: a wait woken a little early must not
/// let the next one end on the same tick), and how long until it.
fn next_tick(kind: u32) -> (u64, Duration) {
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
    let wanted = wanted_interval(
        c.asked,
        loading_floor(),
        DRAWS_PER_FRAME.load(Ordering::Relaxed),
        making,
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
    (
        tick,
        Duration::from_nanos(at.saturating_sub(elapsed) as u64),
    )
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes. Ticks are absolute (start plus whole intervals), so
/// lateness never accumulates.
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
    let (mut tick, mut wait) = next_tick(kind);
    let limit = Duration::from_millis(u64::from(timeout_ms));
    // A poll: its time is up before the clock's next tick can come.
    let _timed = crate::framewaits::call(if limit < clock_interval() {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    // A blocking wait for an event that has happened since the last wait
    // for it ended (a frame took longer than a tick) ends at once, on the
    // tick that passed: sleeping on to the next one cost 17 ms of every
    // 730 ms frame (one run: "2.0 frame waits sleeping 16.8 ms"). Polls (a
    // time-out shorter than a tick) answer as before.
    if limit >= wait
        && tick > last(kind).load(Ordering::Relaxed) + 1
    {
        tick -= 1;
        wait = Duration::ZERO;
    }
    crate::framewaits::slept(wait.min(limit).as_micros() as u64);
    let hr = if wait > limit {
        std::thread::sleep(limit);
        TIMEOUT
    } else {
        std::thread::sleep(wait);
        last(kind).fetch_max(tick, Ordering::Relaxed);
        S_OK
    };
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait.min(limit).as_micros() as u64);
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
}
