//! Dynamic resolution scaling: the render scale DLSS, FSR or XeSS take follows a frame rate to hold
//! (`MIVC_DRS_TARGET_FPS`; off when unset or 0). The scale the settings ask for is the ceiling,
//! `MIVC_DRS_MIN` (0.33 to 1, default 0.5) the floor.
//!
//! The controller is the usual one for dynamic resolution: the title's frame time over a window of
//! about a second is compared with the target's, with a dead band so it does not flap. Above 105 %
//! for two windows the scale goes down by the square root of the time ratio (GPU time follows the
//! pixel count, the square of the scale), at most 0.10 a step; below 85 % for three windows it goes
//! up 0.05. A change costs the title a frame reset (its render targets are made again), so changes
//! are at least 4 s apart and the windows just after one are not judged. Where a step down did not
//! shorten the frame time by 3 %, the frame is held by the CPU, not the card: the step is undone and
//! no step down is tried for 30 s. Windows with a stall (a load, a pause) are not judged.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// The span of frames one judgement is made of.
const WINDOW: Duration = Duration::from_millis(1000);
/// After a change: windows this close to it hold the frame reset's hitch and are not judged.
const SETTLE: Duration = Duration::from_millis(1500);
/// The least time between two changes.
const SPACING: Duration = Duration::from_secs(4);
/// No step down is tried this long after one that did not help (CPU-bound).
const CPU_HOLD: Duration = Duration::from_secs(30);
/// A frame longer than this is a stall (a load, a pause), not a frame to judge.
const STALL: Duration = Duration::from_millis(250);
const STEP_UP: f64 = 0.05;
const STEP_DOWN_MAX: f64 = 0.10;
/// Above the target's frame time by this much: too slow.
const OVER: f64 = 1.05;
/// Below it by this much: room to spare.
const UNDER: f64 = 0.85;

#[derive(Debug)]
struct Controller {
    target_ms: f64,
    min: f64,
    scale: f64,
    over: u32,
    under: u32,
    last_change: Option<Instant>,
    /// The frame time and scale before the last step down, judged at the first settled window.
    judged: Option<(f64, f64)>,
    no_down_until: Option<Instant>,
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
            last_change: None,
            judged: None,
            no_down_until: None,
        }
    }

    fn change(&mut self, next: f64, now: Instant) -> Option<f64> {
        self.scale = next;
        self.last_change = Some(now);
        self.over = 0;
        self.under = 0;
        Some(next)
    }

    /// One window's average frame time `avg_ms` at `now`, with the settings' scale `ceiling`: the
    /// new scale, where it changes.
    fn window(&mut self, avg_ms: f64, ceiling: f64, now: Instant) -> Option<f64> {
        let min = self.min.min(ceiling);
        self.scale = self.scale.clamp(min, ceiling);
        if let Some(t) = self.last_change {
            if now.duration_since(t) < SETTLE {
                return None;
            }
            if let Some((before_ms, before_scale)) = self.judged.take()
                && avg_ms > before_ms * 0.97
            {
                // Fewer pixels did not make the frame shorter: the CPU holds it.
                self.no_down_until = Some(now + CPU_HOLD);
                return self.change(before_scale.clamp(min, ceiling), now);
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
        if self.last_change.is_some_and(|t| now.duration_since(t) < SPACING) {
            return None;
        }
        if self.over >= 2 && self.scale > min + 0.005 && self.no_down_until.is_none_or(|t| now >= t) {
            let wanted = self.scale * (self.target_ms / avg_ms).sqrt();
            let next = grid_down(wanted.max(self.scale - STEP_DOWN_MAX)).clamp(min, ceiling);
            if next < self.scale - 0.005 {
                self.judged = Some((avg_ms, self.scale));
                return self.change(next, now);
            }
        }
        if self.under >= 3 && self.scale < ceiling - 0.005 {
            let next = grid_near(self.scale + STEP_UP).min(ceiling);
            if next > self.scale + 0.005 {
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
            "mivc: dynamic resolution: the render scale follows a frame rate to hold (MIVC_DRS_TARGET_FPS, MIVC_DRS_MIN)"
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
    if let Some(next) = state.ctl.window(avg_ms, ceiling, now) {
        crate::dlss::set_dynamic_scale(Some(next));
        tracing::info!(
            scale = next,
            avg_ms = format_args!("{avg_ms:.1}"),
            target_ms = format_args!("{:.1}", state.ctl.target_ms),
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
    fn too_slow_steps_down_at_most_a_tenth_then_waits() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        assert_eq!(c.window(25.0, 1.0, at(t0, 1000)), None);
        let s = c.window(25.0, 1.0, at(t0, 2000)).expect("a step down");
        assert!((s - 0.9).abs() < 1e-9, "{s}");
        // It helped: no undo; the next change waits for the spacing.
        assert_eq!(c.window(20.0, 1.0, at(t0, 4000)), None);
        assert_eq!(c.window(20.0, 1.0, at(t0, 5000)), None);
        let s2 = c.window(20.0, 1.0, at(t0, 6000)).expect("another step down");
        assert!(s2 < 0.9 && s2 >= 0.8, "{s2}");
    }

    #[test]
    fn a_step_down_that_does_not_help_is_undone_and_held() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.window(25.0, 1.0, at(t0, 1000));
        assert!(c.window(25.0, 1.0, at(t0, 2000)).is_some());
        assert_eq!(c.window(25.0, 1.0, at(t0, 4000)), Some(1.0));
        for ms in [9000, 10000, 11000, 12000] {
            assert_eq!(c.window(25.0, 1.0, at(t0, ms)), None);
        }
    }

    #[test]
    fn room_to_spare_steps_up_to_the_ceiling() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.scale = 0.7;
        assert_eq!(c.window(10.0, 1.0, at(t0, 1000)), None);
        assert_eq!(c.window(10.0, 1.0, at(t0, 2000)), None);
        let s = c.window(10.0, 1.0, at(t0, 3000)).expect("a step up");
        assert!(s > 0.7 && s <= 0.76, "{s}");
        c.scale = 0.98;
        c.last_change = None;
        for ms in [10000, 11000] {
            c.window(10.0, 1.0, at(t0, ms));
        }
        assert_eq!(c.window(10.0, 1.0, at(t0, 12000)), Some(1.0));
    }

    #[test]
    fn inside_the_dead_band_nothing_changes() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 0.67);
        for i in 1..30 {
            assert_eq!(c.window(16.8, 0.67, at(t0, i * 1000)), None);
        }
        assert!((c.scale - 0.67).abs() < 1e-9);
    }

    #[test]
    fn never_below_the_floor() {
        let t0 = Instant::now();
        let mut c = Controller::new(60.0, 0.5, 1.0);
        c.scale = 0.52;
        c.window(40.0, 1.0, at(t0, 1000));
        assert_eq!(c.window(40.0, 1.0, at(t0, 2000)), Some(0.5));
    }
}
