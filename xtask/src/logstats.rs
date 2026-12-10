//! Benchmark numbers from runtime logs: `cargo xtask logstats <log>...`.
//!
//! Reads the lines the runtime already writes (the five-second frame lines,
//! the streamed-memory refusal lines, stall lines and pipeline waits) and turns
//! them into the numbers the benchmark tables use. Nothing here needs the game.
//!
//! Definitions:
//! - a frame window "shows the world" when it ran at least `WORLD_DRAWS`
//!   draws a frame; loading and black screens run a handful.
//! - launch to world: first timestamp of the log to the start of the first
//!   window that shows the world.
//! - average FPS: frames over seconds across the windows that show the world.
//! - 1% low FPS: 1000 over the frame-weighted mean of each window's 99th
//!   percentile frame time (the runtime logs a percentile per window, not
//!   every frame, so this is an estimate).
//! - refusals per minute: every refusal the log reports, over the minutes from
//!   the first world window to the end of the log.
//! - later loads: runs of low-draw windows between two world windows (save
//!   loads, fast travel, long menus).

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};

/// A five-second window with at least this many draws a frame shows the world.
const WORLD_DRAWS: f64 = 500.0;
/// A window with fewer draws a frame than this is a loading or black screen.
const LOADING_DRAWS: f64 = 50.0;
/// Low-draw runs shorter than this many windows are not counted as a load.
const MIN_LOAD_WINDOWS: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// End of the window, in seconds since 1970.
    pub end: f64,
    pub fps: f64,
    pub draws: f64,
    pub frames: Option<f64>,
    pub p99_ms: Option<f64>,
}

impl Window {
    fn seconds(&self) -> f64 {
        match self.frames {
            Some(f) if self.fps > 0.0 => f / self.fps,
            _ => 5.0,
        }
    }

    fn start(&self) -> f64 {
        self.end - self.seconds()
    }

    fn world(&self) -> bool {
        self.draws >= WORLD_DRAWS
    }
}

#[derive(Debug, Default)]
pub struct Stats {
    pub first: Option<f64>,
    pub last: Option<f64>,
    pub windows: Vec<Window>,
    pub refusals: u64,
    pub refused_mb: f64,
    pub refusal_peak_60s: u64,
    /// One entry per stall: the frame it stopped at and the longest wait seen.
    pub stalls: Vec<(u64, f64)>,
    pub waits: u32,
    pub wait_ms_total: f64,
    pub wait_ms_max: f64,
    pub hold_done: Option<f64>,
    pub sequential_warm: bool,
    pub commit_low: u32,
    pub device_removed: bool,
    pub store_paused: bool,
    pub ended: bool,
    /// Minutes the XMA decoder reported its health, and those with an underrun.
    pub audio_minutes: u32,
    pub audio_bad_minutes: u32,
    /// Ring underruns: our decoder late (input there), the title late (none).
    pub audio_late: u64,
    pub audio_starved: u64,
    pub audio_missing: u64,
    pub audio_slow: u64,
    pub audio_slow_max_ms: f64,
    pub audio_gap_max_ms: f64,
    pub audio_long_gaps: u64,
    /// The title found no audio output and went on without sound.
    pub audio_lost: bool,
}

#[derive(Debug, Default)]
pub struct Summary {
    pub minutes: f64,
    pub launch_to_world_s: Option<f64>,
    pub hold_done_s: Option<f64>,
    pub loads_s: Vec<f64>,
    pub avg_fps: Option<f64>,
    pub low1_fps: Option<f64>,
    /// Median of the world windows' FPS: not pulled down by a few long stalls.
    pub median_fps: Option<f64>,
    pub worst_p99_ms: Option<f64>,
    pub refusals_per_min: Option<f64>,
}

pub fn run(logs: &[PathBuf]) -> Result<()> {
    let mut rows = Vec::new();
    for path in logs {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let stats = parse(&String::from_utf8_lossy(&bytes));
        let name = path
            .file_name()
            .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
        rows.push((name, stats));
    }
    print!("{}", render(&rows));
    Ok(())
}

pub fn parse(text: &str) -> Stats {
    let mut s = Stats::default();
    // The "times between presents" line comes just before its frame line.
    let mut pending: Option<(f64, f64, f64)> = None;
    for raw in text.lines() {
        // Log files keep the console's colour codes around each field.
        let clean = strip_ansi(raw);
        let line: &str = &clean;
        let t = timestamp(line);
        if let Some(t) = t {
            if s.first.is_none() {
                s.first = Some(t);
            }
            s.last = Some(t);
        }
        if line.contains("times between presents over ") {
            if let (Some(t), Some(frames), Some(p99)) =
                (t, num_after(line, "presents over "), num_after(line, "99th "))
            {
                pending = Some((t, frames, p99));
            }
        } else if line.contains(" fps, ") && line.contains(" draws/frame") {
            if let (Some(t), Some(fps), Some(draws)) =
                (t, num_before(line, " fps, "), num_before(line, " draws/frame"))
            {
                let paired = pending.take().filter(|p| (t - p.0).abs() < 1.0);
                s.windows.push(Window {
                    end: t,
                    fps,
                    draws,
                    frames: paired.map(|p| p.1),
                    p99_ms: paired.map(|p| p.2),
                });
            }
        } else if line.contains("streamed memory: ") && line.contains(" refusals of ") {
            let title = num_before(line, " refusals of ").unwrap_or(0.0);
            let title_mb = num_after(line, " refusals of ").unwrap_or(0.0);
            let (arena, arena_mb) = arena_refusals(line);
            let n = (title + arena) as u64;
            s.refusals += n;
            s.refused_mb += title_mb + arena_mb;
            if line.contains("in the last 60 s") {
                s.refusal_peak_60s = s.refusal_peak_60s.max(n);
            }
        } else if line.contains("stall: no frame begun for ") {
            if let (Some(secs), Some(frame)) = (num_after(line, "begun for "), num_after(line, "(frame ")) {
                let frame = frame as u64;
                match s.stalls.iter_mut().find(|x| x.0 == frame) {
                    Some(x) => x.1 = x.1.max(secs),
                    None => s.stalls.push((frame, secs)),
                }
            }
        } else if line.contains("waited for its pipeline in play ms=") {
            if let Some(ms) = num_after(line, "in play ms=") {
                s.waits += 1;
                s.wait_ms_total += ms;
                s.wait_ms_max = s.wait_ms_max.max(ms);
            }
        } else if line.contains("audio: in the last 60 s: ") {
            let late = num_after(line, "in the last 60 s: ").unwrap_or(0.0) as u64;
            let starved = num_before(line, " with no input").unwrap_or(0.0) as u64;
            s.audio_minutes += 1;
            s.audio_bad_minutes += u32::from(late + starved > 0);
            s.audio_late += late;
            s.audio_starved += starved;
            s.audio_missing += num_before(line, " blocks missing").unwrap_or(0.0) as u64;
            s.audio_slow += num_before(line, " slow decoding passes").unwrap_or(0.0) as u64;
            s.audio_slow_max_ms = s.audio_slow_max_ms.max(num_after(line, "(longest ").unwrap_or(0.0));
            s.audio_gap_max_ms = s.audio_gap_max_ms.max(num_after(line, "gap longest ").unwrap_or(0.0));
            s.audio_long_gaps += num_before(line, " over 20 ms").unwrap_or(0.0) as u64;
        } else if line.contains("found no audio output it could use") {
            s.audio_lost = true;
        } else if line.contains("render phases are built") {
            if s.hold_done.is_none() {
                s.hold_done = t;
            }
        } else if line.contains("hdd archive warm: sequential") {
            s.sequential_warm = true;
        } else if line.contains("commit headroom fell below") {
            s.commit_low += 1;
        } else if line.contains("host GPU device removed") {
            s.device_removed = true;
        } else if line.contains("below free-space floor") {
            s.store_paused = true;
        } else if line.contains("title: ending") {
            s.ended = true;
        }
    }
    s
}

impl Stats {
    pub fn summary(&self) -> Summary {
        let start = self.first.unwrap_or(0.0);
        let minutes = (self.last.unwrap_or(start) - start) / 60.0;
        let first_world = self.windows.iter().position(Window::world);
        let world_start = first_world.map(|i| self.windows[i].start());

        let mut loads_s = Vec::new();
        if let Some(i) = first_world {
            let mut run: Option<(f64, usize)> = None;
            for w in &self.windows[i + 1..] {
                if w.world() {
                    if let Some((begun, n)) = run.take()
                        && n >= MIN_LOAD_WINDOWS
                    {
                        loads_s.push(w.start() - begun);
                    }
                } else if let Some((begun, n)) = run {
                    run = Some((begun, n + 1));
                } else if w.draws < LOADING_DRAWS {
                    run = Some((w.start(), 1));
                }
            }
        }

        let world: Vec<&Window> = self.windows.iter().filter(|w| w.world()).collect();
        let secs: f64 = world.iter().map(|w| w.seconds()).sum();
        let avg_fps = (secs > 0.0).then(|| world.iter().map(|w| w.fps * w.seconds()).sum::<f64>() / secs);
        let mut sorted: Vec<f64> = world.iter().map(|w| w.fps).collect();
        sorted.sort_by(f64::total_cmp);
        let median_fps = (!sorted.is_empty()).then(|| sorted[sorted.len() / 2]);
        let timed: Vec<(f64, f64)> = world.iter().filter_map(|w| Some((w.frames?, w.p99_ms?))).collect();
        let frames: f64 = timed.iter().map(|x| x.0).sum();
        let low1_fps = (frames > 0.0).then(|| 1000.0 / (timed.iter().map(|x| x.0 * x.1).sum::<f64>() / frames));
        let worst_p99_ms = timed.iter().map(|x| x.1).reduce(f64::max);
        let refusals_per_min = world_start.and_then(|w| {
            let m = (self.last? - w) / 60.0;
            (m > 0.0).then(|| self.refusals as f64 / m)
        });

        Summary {
            minutes,
            launch_to_world_s: world_start.map(|w| w - start),
            hold_done_s: self.hold_done.map(|h| h - start),
            loads_s,
            avg_fps,
            low1_fps,
            median_fps,
            worst_p99_ms,
            refusals_per_min,
        }
    }
}

pub fn render(rows: &[(String, Stats)]) -> String {
    let mut out = String::new();
    out.push_str(
        "| Log | Length (min) | Launch to world (s) | Pipeline hold done (s) | Avg FPS | 1% low FPS | Median FPS \
         | Refusals/min | Peak refusals/60 s | Stalls (longest s) | Pipeline waits (max ms) | Audio underruns (decoder/title) | Audio gap max (ms) | Seq. warm | Notes |\n",
    );
    out.push_str("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for (name, s) in rows {
        let m = s.summary();
        let longest = s.stalls.iter().map(|x| x.1).fold(0.0_f64, f64::max);
        let _ = writeln!(
            out,
            "| {name} | {:.1} | {} | {} | {} | {} | {} | {} | {} | {} ({:.0}) | {} ({:.0}) | {} | {} | {} | {} |",
            m.minutes,
            opt(m.launch_to_world_s, 0),
            opt(m.hold_done_s, 0),
            opt(m.avg_fps, 1),
            opt(m.low1_fps, 1),
            opt(m.median_fps, 1),
            opt(m.refusals_per_min, 0),
            s.refusal_peak_60s,
            s.stalls.len(),
            longest,
            s.waits,
            s.wait_ms_max,
            audio_underruns(s),
            if s.audio_minutes == 0 { "n/a".to_owned() } else { format!("{:.0}", s.audio_gap_max_ms) },
            if s.sequential_warm { "on" } else { "off" },
            notes(s),
        );
    }
    for (name, s) in rows {
        let m = s.summary();
        let loads = if m.loads_s.is_empty() {
            "none".to_owned()
        } else {
            m.loads_s.iter().map(|l| format!("{l:.0} s")).collect::<Vec<_>>().join(", ")
        };
        let _ = writeln!(out, "\n### {name}\n");
        let _ = writeln!(
            out,
            "- frame windows: {} ({} showing the world)",
            s.windows.len(),
            s.windows.iter().filter(|w| w.world()).count()
        );
        let _ = writeln!(out, "- worst 99th percentile frame time in the world: {} ms", opt(m.worst_p99_ms, 1));
        let _ = writeln!(out, "- later loads (low-draw gaps between world windows): {loads}");
        let _ = writeln!(out, "- refusals in all: {} of {:.1} MB", s.refusals, s.refused_mb);
        let _ = writeln!(out, "- pipeline waits in play: {} totalling {:.0} ms", s.waits, s.wait_ms_total);
        if s.audio_minutes > 0 {
            let _ = writeln!(
                out,
                "- audio: {} of {} minutes with an underrun, {} blocks missing; {} slow decoding passes (longest {:.1} ms); {} decoder wake gaps over 20 ms",
                s.audio_bad_minutes,
                s.audio_minutes,
                s.audio_missing,
                s.audio_slow,
                s.audio_slow_max_ms,
                s.audio_long_gaps,
            );
        }
    }
    out
}

fn notes(s: &Stats) -> String {
    let mut n = Vec::new();
    if s.device_removed {
        n.push("device removed".to_owned());
    }
    if s.commit_low > 0 {
        n.push(format!("commit headroom low x{}", s.commit_low));
    }
    if s.store_paused {
        n.push("cache writes paused".to_owned());
    }
    if s.audio_lost {
        n.push("sound lost".to_owned());
    }
    if !s.ended {
        n.push("no clean end".to_owned());
    }
    if n.is_empty() { "-".to_owned() } else { n.join("; ") }
}

fn audio_underruns(s: &Stats) -> String {
    if s.audio_minutes == 0 {
        return "n/a".to_owned();
    }
    format!("{} ({}/{})", s.audio_late + s.audio_starved, s.audio_late, s.audio_starved)
}

fn opt(v: Option<f64>, places: usize) -> String {
    v.map_or_else(|| "n/a".to_owned(), |v| format!("{v:.places$}"))
}

fn arena_refusals(line: &str) -> (f64, f64) {
    let Some(i) = line.find("budget and ") else {
        return (0.0, 0.0);
    };
    let mut words = line[i + "budget and ".len()..].split_whitespace();
    let n = words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0);
    let mb = match words.next() {
        Some("of") => words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0),
        _ => 0.0,
    };
    (n, mb)
}

/// Drops ANSI escape sequences (`ESC [ params final`) from a line.
fn strip_ansi(line: &str) -> std::borrow::Cow<'_, str> {
    if !line.contains('\u{1b}') {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.clone().next() == Some('[') {
            chars.next();
            for d in chars.by_ref() {
                if ('@'..='~').contains(&d) {
                    break;
                }
            }
        }
    }
    std::borrow::Cow::Owned(out)
}

fn num_after(line: &str, marker: &str) -> Option<f64> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].trim_end_matches('.').parse().ok()
}

fn num_before(line: &str, marker: &str) -> Option<f64> {
    let head = &line[..line.find(marker)?];
    head.rsplit(|c: char| c.is_whitespace() || c == '(').next()?.parse().ok()
}

/// `2026-12-09T20:38:28.153696Z ...` as seconds since 1970 (UTC).
fn timestamp(line: &str) -> Option<f64> {
    let ts = line.split_whitespace().next()?.strip_suffix('Z')?;
    let (date, time) = ts.split_once('T')?;
    let mut d = date.split('-');
    let y: i64 = d.next()?.parse().ok()?;
    let m: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':');
    let h: f64 = t.next()?.parse().ok()?;
    let mi: f64 = t.next()?.parse().ok()?;
    let sec: f64 = t.next()?.parse().ok()?;
    Some(days_from_civil(y, m, day) as f64 * 86_400.0 + h * 3600.0 + mi * 60.0 + sec)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
2026-12-09T20:00:00.000000Z  INFO mivc_hle::modules::files: hdd archive warm: sequential OS standby fill done path=x mb=392 ms=3265
settings       a line with no timestamp
2026-12-09T20:00:30.000000Z  INFO mivc_gpu::pipeline::make: pipelines: the title's render phases are built, it was held until every queued pipeline was made queued_at_its_start=0 ms=0
2026-12-09T20:01:00.000000Z  INFO mivc_gpu::host: times between presents over 300 frames: shortest 10.0 ms, median 16.6, 95th percentile 20.0, 99th 25.0, longest 30.0; change from one to the next: median 1.0 ms
2026-12-09T20:01:00.000100Z  INFO mivc_gpu::host: 60.0 fps, 16.6 ms/frame (1.0 ms preparing: copies 0.1 ms 0.1 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3000 draws/frame; dropped per frame: 0
2026-12-09T20:01:05.000000Z  INFO mivc_gpu::host: times between presents over 150 frames: shortest 20.0 ms, median 33.3, 95th percentile 40.0, 99th 50.0, longest 60.0; change from one to the next: median 1.0 ms
2026-12-09T20:01:05.000100Z  INFO mivc_gpu::host: 30.0 fps, 33.3 ms/frame (1.0 ms preparing: copies 0.1 ms 0.1 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 2800 draws/frame; dropped per frame: 0
2026-12-09T20:01:10.000000Z  INFO mivc_gpu::host: 900.0 fps, 1.1 ms/frame (0.1 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 draws/frame; dropped per frame: 0
2026-12-09T20:01:15.000000Z  INFO mivc_gpu::host: 900.0 fps, 1.1 ms/frame (0.1 ms preparing: copies 0.0 ms 0.0 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3 draws/frame; dropped per frame: 0
2026-12-09T20:01:20.000000Z  INFO mivc_gpu::host: times between presents over 300 frames: shortest 10.0 ms, median 16.6, 95th percentile 20.0, 99th 25.0, longest 30.0; change from one to the next: median 1.0 ms
2026-12-09T20:01:20.000100Z  INFO mivc_gpu::host: 60.0 fps, 16.6 ms/frame (1.0 ms preparing: copies 0.1 ms 0.1 MB; 0.0 ms on the GPU; 0.0 ms copying back 0.0 MB), 3100 draws/frame; dropped per frame: 0
2026-12-09T20:01:30.000000Z  INFO mivc_gpu::pager: streamed memory: 368 refusals of 52.9 MB in all for the title's budget and 0 of 0.0 MB for room in the arena since the start (in use 3976.7 MB of a 3977.0 MB budget)
2026-12-09T20:02:30.000000Z  INFO mivc_gpu::pager: streamed memory: 11394 refusals of 1947.8 MB in all for the title's budget and 6 of 1.2 MB for room in the arena in the last 60 s (in use 3972.3 MB of a 3977.0 MB budget)
2026-12-09T20:02:40.000000Z  INFO mivc_gpu::pipeline::make: pipeline: a draw or dispatch waited for its pipeline in play ms=305 made_by_this_thread=false compute=false
2026-12-09T20:02:41.000000Z  INFO mivc_gpu::pipeline::make: pipeline: a draw or dispatch waited for its pipeline in play ms=638 made_by_this_thread=true compute=true
2026-12-09T20:03:00.000000Z  WARN mivc_gpu::stall: stall: no frame begun for 20 s (frame 485809); the submitting thread is between submissions
2026-12-09T20:03:40.000000Z  WARN mivc_gpu::stall: stall: no frame begun for 60 s (frame 485809); the submitting thread is between submissions
2026-12-09T20:04:00.000000Z  WARN mivc_gpu::stall: stall: no frame begun for 20 s (frame 485810); the submitting thread is between submissions
2026-12-09T20:04:00.000100Z  WARN mivc_gpu::stall:   stall: thread 1552 \"\": PipelineWait at 0x7e0a for 200 ms
2026-12-09T20:04:30.000000Z  WARN mivc_gpu::pipeline::make: pipelines: Windows commit headroom fell below 4 GiB; pausing drawn-pipeline and quad mask variant retention to avoid OOM used_mib=29484
2026-12-09T20:05:00.000000Z  INFO mivc_hle::modules::lifecycle: title: ending (suspended)
";

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn timestamps_are_seconds_since_1970() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        let a = timestamp("2026-12-31T23:59:59.500000Z  INFO x").unwrap();
        let b = timestamp("2027-01-01T00:00:00.000000Z  INFO x").unwrap();
        assert!(close(b - a, 0.5));
        assert!(timestamp("settings       no time here").is_none());
    }

    #[test]
    fn frame_lines_pair_with_their_percentile_line() {
        let s = parse(LOG);
        assert_eq!(s.windows.len(), 5);
        assert_eq!(s.windows[0].frames, Some(300.0));
        assert_eq!(s.windows[0].p99_ms, Some(25.0));
        assert_eq!(s.windows[2].frames, None);
        assert!(close(s.windows[0].draws, 3000.0));
    }

    #[test]
    fn summary_gives_fps_low_and_loading_numbers() {
        let s = parse(LOG);
        let m = s.summary();
        assert!(close(m.launch_to_world_s.unwrap(), 55.0));
        assert!(close(m.hold_done_s.unwrap(), 30.0));
        assert!(close(m.avg_fps.unwrap(), 50.0));
        assert!(close(m.low1_fps.unwrap(), 1000.0 / 30.0));
        assert!(close(m.worst_p99_ms.unwrap(), 50.0));
        assert!(close(m.median_fps.unwrap(), 60.0));
        assert_eq!(m.loads_s.len(), 1);
        assert!(close(m.loads_s[0], 10.0));
        assert!(close(m.minutes, 5.0));
    }

    #[test]
    fn refusals_add_up_across_lines_and_keep_the_peak() {
        let s = parse(LOG);
        assert_eq!(s.refusals, 368 + 11_394 + 6);
        assert_eq!(s.refusal_peak_60s, 11_400);
        assert!(close(s.refused_mb, 52.9 + 1947.8 + 1.2));
        let per_min = s.summary().refusals_per_min.unwrap();
        assert!(close(per_min, 11_768.0 / (245.0 / 60.0)));
    }

    #[test]
    fn a_stall_is_counted_once_with_its_longest_wait() {
        let s = parse(LOG);
        assert_eq!(s.stalls, vec![(485_809, 60.0), (485_810, 20.0)]);
        assert_eq!(s.waits, 2);
        assert!(close(s.wait_ms_max, 638.0));
        assert!(close(s.wait_ms_total, 943.0));
    }

    const AUDIO_LOG: &str = "\
2026-12-09T20:00:00.000000Z  INFO mivc_hle::modules::audio: audio: in the last 60 s: 0 ring underruns with input (decoder late), 0 with no input (title late), 0 blocks missing; 0 slow decoding passes (longest 0.0 ms); decoder wake gap longest 3.1 ms, 0 over 20 ms
2026-12-09T20:01:00.000000Z  INFO mivc_hle::modules::audio: audio: in the last 60 s: 3 ring underruns with input (decoder late), 1 with no input (title late), 7 blocks missing; 2 slow decoding passes (longest 6.5 ms); decoder wake gap longest 41.3 ms, 4 over 20 ms
2026-12-09T20:01:30.000000Z  WARN MiamiViceRuntime::hooks: audio: the title found no audio output it could use and runs without sound (it may stay silent until the playback device changes or the game restarts)
";

    #[test]
    fn audio_health_lines_add_up() {
        let s = parse(AUDIO_LOG);
        assert_eq!(s.audio_minutes, 2);
        assert_eq!(s.audio_bad_minutes, 1);
        assert_eq!((s.audio_late, s.audio_starved, s.audio_missing), (3, 1, 7));
        assert_eq!(s.audio_slow, 2);
        assert!(close(s.audio_slow_max_ms, 6.5));
        assert!(close(s.audio_gap_max_ms, 41.3));
        assert_eq!(s.audio_long_gaps, 4);
        assert!(s.audio_lost);
        let out = render(&[("b.log".to_owned(), s)]);
        assert!(out.contains("| 4 (3/1) | 41 |"), "{out}");
        assert!(out.contains("sound lost"));
        assert!(out.contains("- audio: 1 of 2 minutes with an underrun, 7 blocks missing"));
    }

    #[test]
    fn a_log_without_audio_lines_says_so() {
        let out = render(&[("a.log".to_owned(), parse(LOG))]);
        assert!(out.contains("| 2 (638) | n/a | n/a | on |"), "{out}");
        assert!(!out.contains("- audio:"));
    }

    #[test]
    fn flags_follow_their_lines() {
        let s = parse(LOG);
        assert!(s.sequential_warm);
        assert_eq!(s.commit_low, 1);
        assert!(s.ended);
        assert!(!s.device_removed);
        assert!(!s.store_paused);
        // The startup advice names the error code; only the removal itself counts.
        let advice = "[advisor] NVIDIA shader heap is at default 512 MiB (can cause 0x887A0005 Device Lost crashes).";
        assert!(!parse(advice).device_removed);
    }

    #[test]
    fn colour_codes_around_fields_are_ignored() {
        let line = "\u{1b}[2m2026-12-09T20:38:54.772305Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m \u{1b}[2mmivc_gpu::host\u{1b}[0m\u{1b}[2m:\u{1b}[0m 60.0 fps, 16.6 ms/frame (1.0 ms preparing), 3000 draws/frame; dropped per frame: 0";
        assert_eq!(strip_ansi("plain"), "plain");
        let s = parse(line);
        assert_eq!(s.windows.len(), 1);
        assert!(close(s.windows[0].fps, 60.0));
        assert!(s.first.is_some());
    }

    #[test]
    fn render_writes_one_row_per_log() {
        let rows = vec![("a.log".to_owned(), parse(LOG)), ("b.log".to_owned(), parse(""))];
        let out = render(&rows);
        assert!(out.contains("| a.log | 5.0 | 55 | 30 | 50.0 | 33.3 | 60.0 |"));
        assert!(out.contains("| b.log | 0.0 | n/a | n/a | n/a | n/a |"));
        assert!(out.contains("commit headroom low x1"));
    }
}
