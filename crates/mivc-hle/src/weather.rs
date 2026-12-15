//! Weather and the time of day in free roam (`MIVC_DYNAMIC_WEATHER`, F2 World page).

use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use mivc_game::hooks::Weather;

/// In-game minutes without a natural change before Auto runs the scheduler.
pub const AUTO_AFTER_MIN: u64 = 30;
/// Bounds of the scheduler's interval, in in-game minutes.
pub const INTERVAL_MIN: u64 = 20;
pub const INTERVAL_MAX: u64 = 40;
/// Real seconds per in-game minute where the clock cannot be read or stands still.
const REAL_SECS_PER_MIN: f32 = 2.0;
/// Real seconds of a clock standing still before minutes are counted from real time.
const STILL_SECS: f32 = 60.0;
const DEFAULT_STALE_LOCK_MIN: u64 = 180;
pub const SPEEDS: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 0.5];

/// The World page of the F2 menu: key and label.
pub const MENU: [(&str, &str); 6] = [
    ("_w_type", "Weather"),
    ("_w_cycle", "Weather Cycle"),
    ("_w_hour", "Time of Day"),
    ("_w_freeze", "Freeze Time"),
    ("_w_speed", "Time Speed"),
    ("_w_release", "Script Weather Lock"),
];

/// `MIVC_DYNAMIC_WEATHER`: when the scheduler runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    On,
    Off,
}

pub fn parse_mode(raw: Option<&str>) -> Mode {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("on" | "1" | "true") => Mode::On,
        Some("off" | "0" | "false") => Mode::Off,
        _ => Mode::Auto,
    }
}

/// What a weather type looks like, from its properties.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Clear,
    Cloudy,
    Rain,
    Storm,
    Fog,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Clear, Kind::Cloudy, Kind::Rain, Kind::Storm, Kind::Fog];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Clear => "clear",
            Kind::Cloudy => "cloudy",
            Kind::Rain => "rain",
            Kind::Storm => "storm",
            Kind::Fog => "fog",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Clear => "Clear",
            Kind::Cloudy => "Cloudy",
            Kind::Rain => "Rain",
            Kind::Storm => "Storm",
            Kind::Fog => "Fog",
        }
    }

    /// The scheduler's weight: clear 40, cloudy 30, rain 15, storm 10, fog 5.
    pub fn weight(self) -> u32 {
        match self {
            Kind::Clear => 40,
            Kind::Cloudy => 30,
            Kind::Rain => 15,
            Kind::Storm => 10,
            Kind::Fog => 5,
        }
    }
}

/// Each type's kind from its properties `(sun, rain, fog)`: rain where it
/// rains (the wettest, where two or more types rain, storm), fog where the
/// fog is thick and it is dry, clear where the sun is out, cloudy otherwise.
pub fn classify(props: &[(f32, f32, f32)]) -> Vec<Kind> {
    let max_rain = props.iter().map(|p| p.1).fold(0.0f32, f32::max);
    let wet = props.iter().filter(|p| p.1 > 0.0).count();
    props
        .iter()
        .map(|&(sun, rain, fog)| {
            if rain > 0.0 {
                if wet >= 2 && rain >= max_rain { Kind::Storm } else { Kind::Rain }
            } else if fog > 0.5 {
                Kind::Fog
            } else if sun > 0.5 {
                Kind::Clear
            } else {
                Kind::Cloudy
            }
        })
        .collect()
}

/// The interval to the next pick, 20 to 40 in-game minutes, from a random number.
pub fn interval(r: u64) -> u64 {
    INTERVAL_MIN + r % (INTERVAL_MAX - INTERVAL_MIN + 1)
}

/// The next kind by weight among those `available`, other than `current`
/// where another is there.
pub fn pick(r: u64, available: &[Kind], current: Option<Kind>) -> Option<Kind> {
    let mut choices: Vec<Kind> = Kind::ALL
        .iter()
        .copied()
        .filter(|k| available.contains(k) && Some(*k) != current)
        .collect();
    if choices.is_empty() {
        choices = Kind::ALL.iter().copied().filter(|k| available.contains(k)).collect();
    }
    let total: u32 = choices.iter().map(|k| k.weight()).sum();
    if total == 0 {
        return None;
    }
    let mut x = (r % u64::from(total)) as u32;
    for k in choices {
        if x < k.weight() {
            return Some(k);
        }
        x -= k.weight();
    }
    None
}

/// Whether the scheduler runs: always with On, never with Off, and with
/// Auto once 30 in-game minutes have passed without a natural change.
pub fn scheduler_runs(mode: Mode, minutes: u64, natural_changes: u32) -> bool {
    match mode {
        Mode::On => true,
        Mode::Off => false,
        Mode::Auto => natural_changes == 0 && minutes >= AUTO_AFTER_MIN,
    }
}

/// In-game minutes from one reading of the clock (minute of the day) to the
/// next: forward across midnight, none for a step back or a jump of more
/// than 12 hours.
pub fn clock_delta(was: u32, now: u32) -> u32 {
    let d = (now + 1440 - was % 1440) % 1440;
    if d > 720 { 0 } else { d }
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| parse_mode(mivc_core::env("MIVC_DYNAMIC_WEATHER").ok().as_deref()))
}

fn stale_lock_min() -> u64 {
    static STALE: OnceLock<u64> = OnceLock::new();
    *STALE.get_or_init(|| {
        mivc_core::env("MIVC_WEATHER_STALE_LOCK_MIN")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(DEFAULT_STALE_LOCK_MIN)
    })
}

/// Title memory at an address the table or the title's own pointers give.
#[derive(Clone, Copy)]
struct Mem(usize);

impl Mem {
    fn read<T: Copy>(self, at: usize) -> T {
        // SAFETY: `Mem` holds the mapped image's base given to `install`, or a
        // pointer the title's type table holds; the offsets are this build's.
        unsafe { ((self.0 + at) as *const T).read_volatile() }
    }

    fn write<T: Copy>(self, at: usize, value: T) {
        // SAFETY: as `read`; a global of the title's weather or clock, written on
        // the title's weather thread before its update.
        unsafe { ((self.0 + at) as *mut T).write_volatile(value) }
    }
}

struct State {
    started: bool,
    kinds: Vec<Kind>,
    last_next: i32,
    minutes: u64,
    last_clock: Option<u32>,
    clock_now: Option<u32>,
    last_real: Option<Instant>,
    still: f32,
    real_acc: f32,
    frac: f32,
    natural: u32,
    scheduler_on: bool,
    next_pick_at: u64,
    rng: u64,
    cause: Option<&'static str>,
    lock_since: Option<u64>,
    stale_done: bool,
    want_kind: Option<Kind>,
    type_request: bool,
    cycle_frozen: bool,
    cycle_request: Option<bool>,
    we_froze: bool,
    shown_kind: Option<Kind>,
    shown_locked: bool,
    set_hour: Option<u32>,
    frozen_at: Option<u32>,
    freeze_request: Option<bool>,
    speed: usize,
    release_request: bool,
}

impl State {
    const fn new() -> Self {
        Self {
            started: false,
            kinds: Vec::new(),
            last_next: -1,
            minutes: 0,
            last_clock: None,
            clock_now: None,
            last_real: None,
            still: 0.0,
            real_acc: 0.0,
            frac: 0.0,
            natural: 0,
            scheduler_on: false,
            next_pick_at: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            cause: None,
            lock_since: None,
            stale_done: false,
            want_kind: None,
            type_request: false,
            cycle_frozen: false,
            cycle_request: None,
            we_froze: false,
            shown_kind: None,
            shown_locked: false,
            set_hour: None,
            frozen_at: None,
            freeze_request: None,
            speed: 0,
            release_request: false,
        }
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    /// A type of `kind`, at random among those of it.
    fn pick_type(&mut self, kind: Kind) -> Option<i32> {
        let of: Vec<i32> = (0..self.kinds.len()).filter(|&i| self.kinds[i] == kind).map(|i| i as i32).collect();
        if of.is_empty() {
            return None;
        }
        let r = self.next_rand();
        Some(of[(r % of.len() as u64) as usize])
    }

    fn kind_of(&self, i: i32) -> Option<Kind> {
        usize::try_from(i).ok().and_then(|i| self.kinds.get(i)).copied()
    }

    fn label(&self, i: i32) -> String {
        match self.kind_of(i) {
            Some(k) => format!("{} (type {i})", k.name()),
            None => "none".into(),
        }
    }

    fn time_text(&self) -> String {
        self.clock_now.map_or_else(|| "unknown".into(), |d| format!("{:02}:{:02}", d / 60, d % 60))
    }
}

static TABLE: OnceLock<(&'static Weather, usize)> = OnceLock::new();
static STATE: Mutex<State> = Mutex::new(State::new());

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The title's weather update is hooked for this build, mapped at `base`.
pub fn install(table: &'static Weather, base: usize) {
    if TABLE.set((table, base)).is_ok() {
        tracing::info!(
            mode = ?mode(),
            stale_lock_min = stale_lock_min(),
            "weather: watching the title's weather and clock (F2 World page, MIVC_DYNAMIC_WEATHER)"
        );
    }
}

/// Whether the weather hooks are in place in this run.
pub fn installed() -> bool {
    TABLE.get().is_some()
}

fn transition(w: &Weather, base: usize, from: i32, to: i32) {
    // SAFETY: the title's transition start for this build (the table), a leaf
    // taking (from, to, blend, freeze) in ecx, edx, xmm2 and r9b, called on the
    // title's weather thread before its update.
    let start: extern "system" fn(u32, u32, f32, u8) = unsafe { std::mem::transmute(base + w.transition) };
    start(from as u32, to as u32, 0.0, 0);
}

/// Releases a persisted type and a script's type through the title's own functions.
fn release_locks(w: &Weather, base: usize, m: Mem) {
    if m.read::<i32>(w.persist_at) >= 0 {
        // SAFETY: the title's own release for this build, no arguments.
        let release: extern "system" fn() = unsafe { std::mem::transmute(base + w.release_persist) };
        release();
    }
    if m.read::<i32>(w.script_at) >= 0 {
        // SAFETY: as above.
        let clear: extern "system" fn() = unsafe { std::mem::transmute(base + w.clear_script) };
        clear();
    }
}

fn put_clock(w: &Weather, m: Mem, day: u32) {
    m.write::<u32>(w.hour_at, day / 60);
    m.write::<u32>(w.minute_at, day % 60);
}

/// The first update with the type table in place: the types' kinds and the state, logged.
fn start(s: &mut State, w: &Weather, m: Mem, count: u32) -> bool {
    let table = m.read::<u64>(w.table_at) as usize;
    if table < 0x1_0000 {
        return false;
    }
    let mut props = Vec::with_capacity(count as usize);
    let mut lines = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let e = Mem(table + i * w.entry_size);
        let hash = e.read::<u32>(0);
        let p = e.read::<u64>(w.props_at) as usize;
        let v = if p < 0x1_0000 || p % 4 != 0 {
            (0.0, 0.0, 0.0)
        } else {
            let q = Mem(p);
            (q.read::<f32>(w.sun_at), q.read::<f32>(w.rain_at), q.read::<f32>(w.fog_at))
        };
        props.push(v);
        lines.push(format!("{i}: name {hash:#010x} sun {:.2} rain {:.2} fog {:.2}", v.0, v.1, v.2));
    }
    s.kinds = classify(&props);
    for (line, kind) in lines.iter().zip(&s.kinds) {
        tracing::info!("weather: type {line}, taken as {}", kind.name());
    }
    tracing::info!(
        types = count,
        schedule = format_args!("{:#x}", m.read::<u64>(w.schedule_at)),
        schedule_word = m.read::<u32>(w.schedule_len_at),
        skip = m.read::<u32>(w.skip_at),
        frozen = m.read::<u8>(w.freeze_at),
        script = m.read::<i32>(w.script_at),
        persisted = m.read::<i32>(w.persist_at),
        previous = m.read::<i32>(w.prev_at),
        next = m.read::<i32>(w.next_at),
        mode = ?mode(),
        "weather: the title's first weather update"
    );
    s.last_next = m.read::<i32>(w.next_at);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64);
    s.rng ^= seed | 1;
    s.started = true;
    true
}

fn count_real(s: &mut State, real: f32) {
    s.real_acc += real;
    while s.real_acc >= REAL_SECS_PER_MIN {
        s.real_acc -= REAL_SECS_PER_MIN;
        s.minutes += 1;
    }
}

/// The game clock: F2's hour, freeze and speed applied, and the in-game
/// minutes counted (from real time where the clock cannot be read, is
/// frozen, or has stood still for a minute).
fn tick_clock(s: &mut State, w: &Weather, m: Mem) {
    let now = Instant::now();
    let real = s.last_real.map_or(0.0, |t| now.duration_since(t).as_secs_f32()).min(5.0);
    s.last_real = Some(now);
    let hour = m.read::<u32>(w.hour_at);
    let minute = m.read::<u32>(w.minute_at);
    if hour >= 24 || minute >= 60 {
        s.clock_now = None;
        count_real(s, real);
        return;
    }
    let mut day = hour * 60 + minute;
    if let Some(h) = s.set_hour.take() {
        day = h * 60;
        put_clock(w, m, day);
        if s.frozen_at.is_some() {
            s.frozen_at = Some(day);
        }
        s.last_clock = Some(day);
        tracing::info!(time = format_args!("{:02}:00", h), "weather: time of day set (F2)");
    }
    if let Some(f) = s.freeze_request.take() {
        s.frozen_at = f.then_some(day);
        tracing::info!(frozen = f, time = format_args!("{:02}:{:02}", day / 60, day % 60), "weather: time of day freeze (F2)");
    }
    if let Some(at) = s.frozen_at {
        if day != at {
            put_clock(w, m, at);
            day = at;
        }
        s.last_clock = Some(day);
        s.clock_now = Some(day);
        count_real(s, real);
        return;
    }
    let d = s.last_clock.map_or(0, |was| clock_delta(was, day));
    s.last_clock = Some(day);
    if d == 0 {
        s.still += real;
        if s.still >= STILL_SECS {
            count_real(s, real);
        }
    } else {
        s.still = 0.0;
        s.minutes += u64::from(d);
        let speed = SPEEDS[s.speed];
        if speed != 1.0 {
            let extra = d as f32 * (speed - 1.0) + s.frac;
            let whole = extra.floor();
            s.frac = extra - whole;
            let adjusted = (i64::from(day) + whole as i64).rem_euclid(1440) as u32;
            if adjusted != day {
                put_clock(w, m, adjusted);
                day = adjusted;
                s.last_clock = Some(day);
            }
        }
    }
    s.clock_now = Some(day);
}

/// At the entry of the title's weather update, on the title's thread.
pub fn updating() {
    let Some(&(w, base)) = TABLE.get() else { return };
    let m = Mem(base);
    let mut guard = state();
    let s = &mut *guard;
    let count = m.read::<u32>(w.count_at);
    if count == 0 || count > 64 {
        return;
    }
    if !s.started && !start(s, w, m, count) {
        return;
    }
    tick_clock(s, w, m);
    if s.release_request {
        s.release_request = false;
        s.cause = Some("lock released (F2)");
        release_locks(w, base, m);
        tracing::info!(time = %s.time_text(), "weather: the script's weather lock released (F2)");
    }
    let locked = |m: Mem| m.read::<i32>(w.script_at) >= 0 || m.read::<i32>(w.persist_at) >= 0;
    if locked(m) {
        let minutes = s.minutes;
        let since = *s.lock_since.get_or_insert(minutes);
        let stale = stale_lock_min();
        if stale > 0 && !s.stale_done && minutes.saturating_sub(since) >= stale {
            s.stale_done = true;
            tracing::info!(
                script = m.read::<i32>(w.script_at),
                persisted = m.read::<i32>(w.persist_at),
                held_min = minutes - since,
                time = %s.time_text(),
                "weather: a script's weather was held past MIVC_WEATHER_STALE_LOCK_MIN in-game minutes; released so the cycle runs again"
            );
            s.cause = Some("stale lock released");
            release_locks(w, base, m);
        }
    } else {
        s.lock_since = None;
        s.stale_done = false;
    }
    let is_locked = locked(m);
    let prev = m.read::<i32>(w.prev_at);
    let next = m.read::<i32>(w.next_at);
    let blend = m.read::<f32>(w.blend_at);
    let current = if blend >= 0.5 { next } else { prev };
    s.shown_kind = s.kind_of(current);
    s.shown_locked = is_locked;
    if next != s.last_next {
        let cause = s.cause.take().unwrap_or(if is_locked { "script" } else { "natural" });
        if cause == "natural" {
            s.natural += 1;
        }
        tracing::info!(
            from = %s.label(s.last_next),
            to = %s.label(next),
            time = %s.time_text(),
            cause,
            "weather: change"
        );
        s.last_next = next;
    }
    if is_locked {
        // A mission's weather goes first: the freeze is lifted for it.
        if s.we_froze {
            m.write::<u8>(w.freeze_at, 0);
            s.we_froze = false;
        }
        return;
    }
    if let Some(f) = s.cycle_request.take() {
        s.cycle_frozen = f;
        if !f && s.we_froze {
            m.write::<u8>(w.freeze_at, 0);
            s.we_froze = false;
        }
        tracing::info!(frozen = f, time = %s.time_text(), "weather: natural cycle (F2)");
    }
    let mut started = false;
    if s.type_request {
        s.type_request = false;
        if let Some(k) = s.want_kind.take()
            && let Some(t) = s.pick_type(k)
        {
            s.cause = Some("F2");
            s.we_froze = false;
            transition(w, base, current.max(0), t);
            started = true;
        }
    }
    if s.cycle_frozen {
        if !started && blend >= 0.999 && m.read::<u8>(w.freeze_at) == 0 {
            m.write::<u8>(w.freeze_at, 1);
            s.we_froze = true;
        }
        return;
    }
    let runs = scheduler_runs(mode(), s.minutes, s.natural);
    if runs != s.scheduler_on {
        s.scheduler_on = runs;
        if runs {
            s.next_pick_at = s.minutes;
            tracing::info!(
                mode = ?mode(),
                minutes = s.minutes,
                natural_changes = s.natural,
                "weather: the local scheduler runs (no natural change was seen, or MIVC_DYNAMIC_WEATHER=on)"
            );
        }
    }
    if runs && !started && s.minutes >= s.next_pick_at && (blend >= 0.999 || m.read::<i32>(w.from_at) < 0) {
        let available = s.kinds.clone();
        let current_kind = s.kind_of(current);
        let r = s.next_rand();
        if let Some(k) = pick(r, &available, current_kind)
            && let Some(t) = s.pick_type(k)
        {
            s.cause = Some("scheduler");
            transition(w, base, current.max(0), t);
        }
        let r = s.next_rand();
        s.next_pick_at = s.minutes + interval(r);
    }
}

/// The value the F2 World page shows for `key`.
pub fn menu_value(key: &str) -> String {
    if !installed() {
        return "Not on this build".into();
    }
    let s = state();
    match key {
        "_w_type" => {
            let shown = match (s.type_request, s.want_kind) {
                (true, Some(k)) => format!("{} (starting)", k.title()),
                _ => s.shown_kind.map_or("Unknown", Kind::title).to_owned(),
            };
            if s.shown_locked { format!("{shown} (mission)") } else { shown }
        }
        "_w_cycle" => if s.cycle_request.unwrap_or(s.cycle_frozen) { "Frozen" } else { "Natural" }.into(),
        "_w_hour" => s.time_text(),
        "_w_freeze" => if s.freeze_request.unwrap_or(s.frozen_at.is_some()) { "On" } else { "Off" }.into(),
        "_w_speed" => format!("{}x", SPEEDS[s.speed]),
        "_w_release" => if s.shown_locked { "Held: press to release" } else { "None" }.into(),
        _ => String::new(),
    }
}

/// A step of the F2 World page's `key`: the change waits for the title's next weather update.
pub fn menu_step(key: &str, forward: bool) {
    if !installed() {
        return;
    }
    let mut guard = state();
    let s = &mut *guard;
    match key {
        "_w_type" => {
            let available: Vec<Kind> = Kind::ALL.iter().copied().filter(|k| s.kinds.contains(k)).collect();
            if available.is_empty() {
                return;
            }
            let base = s.want_kind.or(s.shown_kind);
            let i = base.and_then(|b| available.iter().position(|k| *k == b));
            let n = available.len();
            let j = match i {
                Some(i) if forward => (i + 1) % n,
                Some(i) => (i + n - 1) % n,
                None => 0,
            };
            s.want_kind = Some(available[j]);
            s.type_request = true;
        }
        "_w_cycle" => s.cycle_request = Some(!s.cycle_request.unwrap_or(s.cycle_frozen)),
        "_w_hour" => {
            let h = s.clock_now.map_or(12, |d| d / 60);
            s.set_hour = Some((h + if forward { 1 } else { 23 }) % 24);
        }
        "_w_freeze" => s.freeze_request = Some(!s.freeze_request.unwrap_or(s.frozen_at.is_some())),
        "_w_speed" => {
            let n = SPEEDS.len();
            s.speed = if forward { (s.speed + 1) % n } else { (s.speed + n - 1) % n };
        }
        "_w_release" => s.release_request = true,
        _ => {}
    }
}

// --- Co-op Weather & Clock Sync ---

/// Returns `(day_minute, kind_idx, frozen)` for Co-op host broadcast.
pub fn coop_snapshot() -> Option<(u16, u8, bool)> {
    if !installed() {
        return None;
    }
    let s = state();
    let min = s.clock_now? as u16;
    let kind_idx = s.shown_kind.and_then(|k| Kind::ALL.iter().position(|&x| x == k)).unwrap_or(0) as u8;
    let frozen = s.frozen_at.is_some();
    Some((min, kind_idx, frozen))
}

/// Applies host `(day_minute, kind_idx, frozen)` on Co-op client inside weather::updating().
pub fn coop_apply(day_minute: u16, weather_kind: u8, frozen: bool) {
    let Some(&(w, base)) = TABLE.get() else { return };
    let day = u32::from(day_minute).min(1439);
    let m = Mem(base);
    let mut guard = state();
    let s = &mut *guard;
    if !s.started {
        return;
    }
    let cur = s.clock_now.unwrap_or(day);
    let fwd = (day + 1440 - cur) % 1440;
    let bwd = (cur + 1440 - day) % 1440;
    if fwd.min(bwd) > 2 {
        put_clock(w, m, day);
        s.clock_now = Some(day);
        s.last_clock = Some(day);
    }
    if frozen != s.frozen_at.is_some() {
        s.freeze_request = Some(frozen);
    }
    if let Some(&target_kind) = Kind::ALL.get(weather_kind as usize)
        && s.shown_kind != Some(target_kind)
        && s.kinds.contains(&target_kind)
    {
        s.want_kind = Some(target_kind);
        s.type_request = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduler_weights_and_interval_bounds() {
        assert_eq!(Kind::ALL.iter().map(|k| k.weight()).sum::<u32>(), 100);
        for r in 0..1000u64 {
            assert!((INTERVAL_MIN..=INTERVAL_MAX).contains(&interval(r)));
        }
        assert_eq!(interval(0), 20);
        assert_eq!(interval(20), 40);
        let mut counts = [0u32; 5];
        for r in 0..100u64 {
            let k = pick(r, &Kind::ALL, None).unwrap();
            counts[Kind::ALL.iter().position(|x| *x == k).unwrap()] += 1;
        }
        assert_eq!(counts, [40, 30, 15, 10, 5]);
        for r in 0..200u64 {
            assert_ne!(pick(r, &Kind::ALL, Some(Kind::Clear)), Some(Kind::Clear));
        }
        assert_eq!(pick(7, &[Kind::Rain], Some(Kind::Rain)), Some(Kind::Rain));
        assert_eq!(pick(7, &[], None), None);
    }

    #[test]
    fn auto_mode_starts_after_thirty_minutes_without_a_natural_change() {
        assert!(!scheduler_runs(Mode::Auto, 29, 0));
        assert!(scheduler_runs(Mode::Auto, 30, 0));
        assert!(!scheduler_runs(Mode::Auto, 300, 1));
        assert!(scheduler_runs(Mode::On, 0, 5));
        assert!(!scheduler_runs(Mode::Off, 999, 0));
        assert_eq!(parse_mode(None), Mode::Auto);
        assert_eq!(parse_mode(Some(" ON ")), Mode::On);
        assert_eq!(parse_mode(Some("off")), Mode::Off);
        assert_eq!(parse_mode(Some("sometimes")), Mode::Auto);
    }

    #[test]
    fn clock_counts_forward_across_midnight_only() {
        assert_eq!(clock_delta(600, 605), 5);
        assert_eq!(clock_delta(1439, 2), 3);
        assert_eq!(clock_delta(605, 600), 0);
        assert_eq!(clock_delta(0, 800), 0);
    }

    #[test]
    fn types_are_classified_from_their_properties() {
        let k = classify(&[(1.0, 0.0, 0.0), (0.2, 0.0, 0.1), (0.0, 0.4, 0.2), (0.0, 1.0, 0.3), (0.1, 0.0, 0.9)]);
        assert_eq!(k, vec![Kind::Clear, Kind::Cloudy, Kind::Rain, Kind::Storm, Kind::Fog]);
        assert_eq!(classify(&[(0.0, 0.5, 0.0)]), vec![Kind::Rain]);
    }

    #[test]
    fn world_page_items_and_unknown_builds() {
        assert_eq!(MENU.len(), 6);
        assert!(MENU.iter().all(|(k, _)| k.starts_with("_w_")));
        // Without the hooks every item says so and a step changes nothing.
        for (k, _) in MENU {
            menu_step(k, true);
            assert_eq!(menu_value(k), "Not on this build");
        }
        assert!(mivc_game::hooks::hooks("0000").and_then(|h| h.weather.as_ref()).is_none());
        let w = mivc_game::hooks::hooks("b99f876b74d4a77f03af5f878223b27bd647b5c35a79d5decd9f716504239e93")
            .and_then(|h| h.weather.as_ref())
            .expect("weather hooks for the known build");
        assert_eq!(w.update.entry, &[0x56, 0x48, 0x83, 0xEC, 0x50]);
        assert!(w.prev_at < w.next_at && w.next_at < w.blend_at);
    }
}
