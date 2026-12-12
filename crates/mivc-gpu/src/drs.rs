//! Dynamic resolution scaling: the render scale DLSS, FSR or XeSS take follows a frame rate to hold
//! (`MIVC_DRS_TARGET_FPS`; off when unset or 0). The scale the settings ask for is the ceiling,
//! `MIVC_DRS_MIN` (0.33 to 1, default 0.5) the floor.
//!
//! The title's frame time over a window of about a second is compared with the target's, with a
//! dead band so it does not flap. A change costs the title a frame reset (its render targets are
//! made again, which players see as a white flash, and the upscaler's history starts over), so:
//!
//! - The scale goes down only while the card is the limit: the host's measure of the card's busy
//!   share ([`note_card_busy`], once a second) is 90 % or more. A frame the CPU holds is not made
//!   shorter by fewer pixels; the earlier controller, which judged the frame time alone, lowered
//!   the scale there, found no gain, raised it again and flashed every half minute.
//! - While the card waits on the CPU (under 75 % busy for three windows) a lowered scale goes back
//!   up toward the settings', since the pixels cost nothing then.
//! - Above 105 % of the target's time for two windows the scale goes down by the square root of
//!   the time ratio (GPU time follows the pixel count), at most 0.10 a step; below 85 % for three
//!   windows it goes up 0.05.
//! - Changes are at least 10 s apart; windows just after one are not judged.
//! - A step up that has to be taken back within 30 s holds off the next step up for a minute,
//!   four times longer after each further one (10 min at most), so the scale does not flap.
//! - A step down is judged on the two settled windows after it: where the frame time did not drop
//!   by a third of the share of pixels it took away (5 % at least) it is undone, and no step down
//!   is tried for 30 s, four times longer after each further one (10 min at most). With a card
//!   figure this rarely happens; without one (none measured yet) it is the only guard.
//! - Windows with a stall (a load, a pause) are not judged.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The span of frames one judgement is made of.
const WINDOW: Duration = Duration::from_millis(1000);
/// After a change: windows this close to it hold the frame reset's hitch and are not judged.
const SETTLE: Duration = Duration::from_millis(1500);
/// The least time between two changes (each is a white flash).
const SPACING: Duration = Duration::from_secs(10);
/// No step down is tried this long after one that did not help...
const CPU_HOLD: Duration = Duration::from_secs(30);
/// ...this many times longer after each further one that did not...
const CPU_HOLD_GROWTH: u32 = 4;
/// ...up to this.
const CPU_HOLD_MAX: Duration = Duration::from_secs(600);
/// Settled windows a step down is judged on.
const JUDGE_WINDOWS: u32 = 2;
/// The least share of the frame time a step down must save to count as helping.
const MIN_GAIN: f64 = 0.05;
/// A frame longer than this is a stall (a load, a pause), not a frame to judge.
const STALL: Duration = Duration::from_millis(250);
const STEP_UP: f64 = 0.05;
const STEP_DOWN_MAX: f64 = 0.10;
/// Above the target's frame time by this much: too slow.
const OVER: f64 = 1.05;
/// Below it by this much: room to spare.
const UNDER: f64 = 0.85;
/// The card's busy share (percent) at which it counts as the limit; only then the scale goes down.
const CARD_BOUND: f64 = 90.0;
/// Under this busy share the card waits on the CPU: a lowered scale goes back up.
const CARD_WAITS: f64 = 75.0;
/// A step down this soon after a step up: the two flap.
const FLAP: Duration = Duration::from_secs(30);
/// After a flap no step up is tried this long...
const UP_HOLD: Duration = Duration::from_secs(60);
/// ...this many times longer after each further flap...
const UP_HOLD_GROWTH: u32 = 4;
/// ...up to this.
const UP_HOLD_MAX: Duration = Duration::from_secs(600);
/// A card figure older than this is not used (the host's line is once a second).
const BUSY_FRESH: Duration = Duration::from_millis(2500);

#[derive(Debug)]
struct Controller {
    target_ms: f64,
    min: f64,
    scale: f64,
    over: u32,
    under: u32,
    /// Windows in a row the card waited on the CPU.
    idle: u32,
    last_change: Option<Instant>,
    last_up: Option<Instant>,
    /// The last step down, while it is judged.
    judged: Option<Judged>,
    no_down_until: Option<Instant>,
    /// How long the next step down that does not help holds off the one after it.
    cpu_hold: Duration,
    no_up_until: Option<Instant>,
    /// How long the next flap holds off the step up after it.
    up_hold: Duration,
}

/// A step down being judged: the frame time and scale before it, and the settled windows since.
#[derive(Clone, Copy, Debug)]
struct Judged {
    before_ms: f64,
    before_scale: f64,
    sum_ms: f64,
    windows: u32,
}

/// The share of the frame time a step from `before` to `after` must save to count as helping: a
/// third of the share of pixels it takes away (GPU time follows the pixel count), [`MIN_GAIN`] at
/// least, so that a window's noise does not keep a step the CPU made useless.
fn needed_gain(before: f64, after: f64) -> f64 {
    let pixels = if before > 0.0 { (after / before).powi(2) } else { 1.0 };
    ((1.0 - pixels) / 3.0).max(MIN_GAIN)
}

fn grid_down(x: f64) -> f64 {
    ((x * 50.0) + 1e-9).floor() / 50.0
}

fn grid_near(x: f64) -> f64 {
    (x * 50.0).round() / 50.0
}

impl Controller {
    fn new(target_fps: f64, min: f64, ceiling: f64) -> Self {
        Controller {
            target_ms: 1000.0 / target_fps,
            min,
            scale: ceiling,
            over: 0,
            under: 0,
            idle: 0,
            last_change: None,
            last_up: None,
            judged: None,
            no_down_until: None,
            cpu_hold: CPU_HOLD,
            no_up_until: None,
            up_hold: UP_HOLD,
        }
    }

    fn change(&mut self, next: f64, now: Instant) -> Option<f64> {
        self.scale = next;
        self.last_change = Some(now);
        self.over = 0;
        self.under = 0;
        self.idle = 0;
        Some(next)
    }

    /// One window's average frame time `avg_ms` at `now`, with the settings' scale `ceiling` and the
    /// card's busy share in percent (`busy`; `None`: not measured): the new scale, where it changes.
    fn window(&mut self, avg_ms: f64, ceiling: f64, busy: Option<f64>, now: Instant) -> Option<f64> {
        let min = self.min.min(ceiling);
        self.scale = self.scale.clamp(min, ceiling);
        if let Some(t) = self.last_change {
            if now.duration_since(t) < SETTLE {
                return None;
            }
            if let Some(mut judged) = self.judged.take() {
                judged.sum_ms += avg_ms;
                judged.windows += 1;
                if judged.windows < JUDGE_WINDOWS {
                    self.judged = Some(judged);
                    return None;
                }
                let after_ms = judged.sum_ms / f64::from(judged.windows);
                if after_ms > judged.before_ms * (1.0 - needed_gain(judged.before_scale, self.scale)) {
                    // Fewer pixels did not make the frame shorter: the CPU holds it.
                    self.no_down_until = Some(now + self.cpu_hold);
                    self.cpu_hold = (self.cpu_hold * CPU_HOLD_GROWTH).min(CPU_HOLD_MAX);
                    return self.change(judged.before_scale.clamp(min, ceiling), now);
                }
                self.cpu_hold = CPU_HOLD;
            }
        }
        if avg_ms > self.target_ms * OVER {
            self.over += 1;
            self.under = 0;
        } else if avg_ms < self.target_ms * UNDER {
            self.under += 1;
            self.over = 0;
        } else {
            self.over = 0;
            self.under = 0;
        }
        if busy.is_some_and(|b| b < CARD_WAITS) {
            self.idle += 1;
        } else {
            self.idle = 0;
        }
        if self.last_change.is_some_and(|t| now.duration_since(t) < SPACING) {
            return None;
        }
        let card_bound = busy.is_none_or(|b| b >= CARD_BOUND);
        if self.over >= 2
            && card_bound
            && self.scale > min + 0.005
            && self.no_down_until.is_none_or(|t| now >= t)
        {
            let wanted = self.scale * (self.target_ms / avg_ms).sqrt();
            let next = grid_down(wanted.max(self.scale - STEP_DOWN_MAX)).clamp(min, ceiling);
            if next < self.scale - 0.005 {
                if self.last_up.is_some_and(|t| now.duration_since(t) < FLAP) {
                    self.no_up_until = Some(now + self.up_hold);
                    self.up_hold = (self.up_hold * UP_HOLD_GROWTH).min(UP_HOLD_MAX);
                }
                self.judged = Some(Judged {
                    before_ms: avg_ms,
                    before_scale: self.scale,
                    sum_ms: 0.0,
                    windows: 0,
                });
                return self.change(next, now);
            }
        }
        if (self.under >= 3 || self.idle >= 3)
            && self.scale < ceiling - 0.005
            && self.no_up_until.is_none_or(|t| now >= t)
        {
            let next = grid_near(self.scale + STEP_UP).min(ceiling);
            if next > self.scale + 0.005 {
                self.last_up = Some(now);
                return self.change(next, now);
            }
        }
        None
    }
}

struct State {
    ctl: Controller,
    window_start: Instant,
    last: Instant,
    sum_ms: f64,
    frames: u32,
    stalls: u32,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

/// The card's busy share in percent and when the host measured it ([`note_card_busy`]).
static CARD_BUSY: Mutex<Option<(f64, Instant)>> = Mutex::new(None);

/// The host's second: the card's busy share in percent (`host` `card_clock_line`).
pub(crate) fn note_card_busy(percent: f64) {
    if percent.is_finite() {
        *CARD_BUSY.lock().unwrap_or_else(|e| e.into_inner()) = Some((percent.clamp(0.0, 100.0), Instant::now()));
    }
}

/// The card's busy share, where measured in the last [`BUSY_FRESH`].
fn card_busy(now: Instant) -> Option<f64> {
    let busy = *CARD_BUSY.lock().unwrap_or_else(|e| e.into_inner());
    busy.and_then(|(b, at)| (now.saturating_duration_since(at) <= BUSY_FRESH).then_some(b))
}

/// The target frame rate and the floor, once; `None`: off.
fn settings() -> Option<(f64, f64)> {
    static SETTINGS: OnceLock<Option<(f64, f64)>> = OnceLock::new();
    *SETTINGS.get_or_init(|| {
        let fps = mivc_core::env("MIVC_DRS_TARGET_FPS").ok()?.trim().parse::<f64>().ok().filter(|f| (10.0..=500.0).contains(f))?;
        let min = mivc_core::env("MIVC_DRS_MIN")
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|v| (0.33..=1.0).contains(v))
            .unwrap_or(0.5);
        tracing::info!(
            target_fps = fps,
            min_scale = min,
            "mivc: dynamic resolution: the render scale follows a frame rate to hold, lowered only while the card is the limit (MIVC_DRS_TARGET_FPS, MIVC_DRS_MIN)"
        );
        Some((fps, min))
    })
}

/// The title presented a frame (`crate::queue`): counts it, and at each window's end judges the
/// window and asks the upscaler for a new scale where it changes.
pub(crate) fn presented() {
    let Some((fps, min)) = settings() else { return };
    if !crate::dlss::answers() {
        return;
    }
    let now = Instant::now();
    let ceiling = crate::dlss::asked_scale();
    let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let state = guard.get_or_insert_with(|| State {
        ctl: Controller::new(fps, min, ceiling),
        window_start: now,
        last: now,
        sum_ms: 0.0,
        frames: 0,
        stalls: 0,
    });
    let dt = now.duration_since(state.last);
    state.last = now;
    if dt > STALL {
        state.stalls += 1;
    } else {
        state.sum_ms += dt.as_secs_f64() * 1000.0;
        state.frames += 1;
    }
    if now.duration_since(state.window_start) < WINDOW {
        return;
    }
    let (sum, frames, stalls) = (state.sum_ms, state.frames, state.stalls);
    state.window_start = now;
    state.sum_ms = 0.0;
    state.frames = 0;
    state.stalls = 0;
    if frames < 5 || stalls > 0 {
        return;
    }
    let avg_ms = sum / f64::from(frames);
    let busy = card_busy(now);
    if let Some(next) = state.ctl.window(avg_ms, ceiling, busy, now) {
        crate::dlss::set_dynamic_scale(Some(next));
        tracing::info!(
            scale = next,
            avg_ms = format_args!("{avg_ms:.1}"),
            target_ms = format_args!("{:.1}", state.ctl.target_ms),
            card_busy = ?busy.map(|b| b.round()),
            next_cpu_hold_s = state.ctl.cpu_hold.as_secs(),
            next_up_hold_s = state.ctl.up_hold.as_secs(),
            "mivc: dynamic resolution: render scale changed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::Controller;
    use std::time::{Duration, Instant};

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn a_card_bound_frame_steps_down_at_most_a_tenth_then_waits_ten_seconds() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        assert_eq!(c.window(25.0, 1.0, Some(98.0), at(t0, 1000)), None);
        let s = c.window(25.0, 1.0, Some(98.0), at(t0, 2000)).expect("a step down");
        assert!((s - 0.9).abs() < 1e-9, "{s}");
        // 81 % of the pixels: 20.3 ms, shorter, so the step stays; the next waits for the spacing.
        for s in 3..=11u64 {
            assert_eq!(c.window(20.3, 1.0, Some(98.0), at(t0, s * 1000)), None, "at {s} s");
        }
        let s = c.window(20.3, 1.0, Some(98.0), at(t0, 12_000)).expect("a second step down");
        assert!((s - 0.8).abs() < 1e-9, "{s}");
    }

    #[test]
    fn a_frame_the_cpu_holds_never_lowers_the_scale() {
        // 13 fps against a 30 fps target, the card 55 % busy, for ten minutes: no change, no flash.
        let t0 = Instant::now();
        let mut c = Controller::new(30.0, 0.5, 1.0);
        for s in 1..=600u64 {
            assert_eq!(c.window(75.0, 1.0, Some(55.0), at(t0, s * 1000)), None, "at {s} s");
        }
    }

    #[test]
    fn a_lowered_scale_goes_back_up_while_the_card_waits() {
        let t0 = Instant::now();
        let mut c = Controller::new(30.0, 0.5, 1.0);
        c.scale = 0.7;
        assert_eq!(c.window(75.0, 1.0, Some(50.0), at(t0, 1000)), None);
        assert_eq!(c.window(75.0, 1.0, Some(50.0), at(t0, 2000)), None);
        let s = c.window(75.0, 1.0, Some(50.0), at(t0, 3000)).expect("a step up");
        assert!(s > 0.73 && s < 0.77, "{s}");
        for s in 4..=12u64 {
            assert_eq!(c.window(75.0, 1.0, Some(50.0), at(t0, s * 1000)), None, "at {s} s");
        }
        assert!(c.window(75.0, 1.0, Some(50.0), at(t0, 13_000)).is_some_and(|x| x > s));
    }

    #[test]
    fn without_a_card_figure_an_unhelpful_step_is_undone_and_backs_off() {
        // 75 ms frames (13 fps) the CPU holds, against a 30 fps target, for 30 minutes.
        let t0 = Instant::now();
        let mut c = Controller::new(30.0, 0.5, 1.0);
        let changes: Vec<u64> = (1..=1800u64)
            .filter(|&s| c.window(75.0, 1.0, None, at(t0, s * 1000)).is_some())
            .collect();
        assert_eq!(changes, [2, 5, 35, 38, 158, 161, 641, 644, 1244, 1247]);
    }

    #[test]
    fn a_step_up_taken_back_soon_holds_off_the_next_one() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.scale = 0.8;
        let frame = |s: u64| match s {
            ..=3 => 12.0,
            4..=13 => 20.0,
            _ => 12.0,
        };
        let changes: Vec<u64> = (1..=80u64)
            .filter(|&s| c.window(frame(s), 1.0, Some(95.0), at(t0, s * 1000)).is_some())
            .collect();
        // Up at 3, back down at 13 (a flap): no step up for a minute, then up at 73.
        assert_eq!(changes, [3, 13, 73]);
        assert_eq!(c.up_hold, Duration::from_secs(240));
    }

    #[test]
    fn never_below_the_floor() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.scale = 0.55;
        c.window(40.0, 1.0, Some(99.0), at(t0, 1000));
        assert_eq!(c.window(40.0, 1.0, Some(99.0), at(t0, 2000)), Some(0.5));
    }

    #[test]
    fn inside_the_dead_band_nothing_changes() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.scale = 0.8;
        for s in 1..=100u64 {
            assert_eq!(c.window(16.0, 1.0, Some(99.0), at(t0, s * 1000)), None, "at {s} s");
        }
    }

    #[test]
    fn room_to_spare_steps_up_to_the_ceiling_and_no_further() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 0.9);
        c.scale = 0.6;
        for s in 1..=200u64 {
            if let Some(x) = c.window(10.0, 0.9, Some(60.0), at(t0, s * 1000)) {
                assert!(x <= 0.9 + 1e-9, "{x}");
            }
        }
        assert!((c.scale - 0.9).abs() < 1e-9, "{}", c.scale);
    }
}
