// --- Downloads: one event channel and one progress table for every launcher fetch ---
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use crate::runner::{ActiveTask, StopMode, WorkerState};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const POLL: Duration = Duration::from_millis(150);
/// How long a finished card stays up: after success, then after a failure or cancel.
const LINGER_OK: Duration = Duration::from_secs(5);
const LINGER_ERR: Duration = Duration::from_secs(12);
pub const CANCELLED: &str = "Cancelled: the partial download was deleted and nothing was installed.";
const STOPPED: &str = "Stopped before it finished; nothing was installed.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Download,
    Verify,
    Extract,
    Install,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Download => "Downloading",
            Stage::Verify => "Verifying",
            Stage::Extract => "Extracting",
            Stage::Install => "Installing",
        }
    }

    /// Share of the whole job reached when this stage starts.
    fn base(self) -> f32 {
        match self {
            Stage::Download => 0.0,
            Stage::Verify => 0.86,
            Stage::Extract => 0.9,
            Stage::Install => 0.96,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub stage: Stage,
    pub detail: String,
    pub done: u64,
    pub total: u64,
}

impl Progress {
    /// 0..1 over the whole job: bytes fill the download stage, later stages are steps.
    pub fn fraction(&self) -> f32 {
        if self.stage == Stage::Download && self.total > 0 {
            0.86 * (self.done as f32 / self.total as f32).min(1.0)
        } else {
            self.stage.base()
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    Started { id: u64, label: String },
    Update { id: u64, progress: Progress },
    Finished { id: u64, result: Result<String, String> },
}

// --- Event Channel ---
struct Hub {
    tx: Mutex<Sender<Event>>,
    rx: Mutex<Receiver<Event>>,
    ctx: Mutex<Option<egui::Context>>,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| {
        let (tx, rx) = channel();
        Hub { tx: Mutex::new(tx), rx: Mutex::new(rx), ctx: Mutex::new(None) }
    })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn emit(ev: Event) {
    let h = hub();
    let _ = lock(&h.tx).send(ev);
    if let Some(c) = lock(&h.ctx).as_ref() {
        c.request_repaint();
    }
}

/// Lets job events wake an idle launcher window.
pub fn set_context(ctx: &egui::Context) {
    *lock(&hub().ctx) = Some(ctx.clone());
}

/// Wakes an idle launcher window from any background thread.
pub fn request_repaint() {
    if let Some(c) = lock(&hub().ctx).as_ref() {
        c.request_repaint();
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static CANCELS: Mutex<Vec<(u64, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

/// Asks a running job to stop; it deletes its partial file and reports [`CANCELLED`].
pub fn cancel(id: u64) {
    if let Some((_, flag)) = lock(&CANCELS).iter().find(|(i, _)| *i == id) {
        flag.store(true, Ordering::Release);
    }
}

// --- Job Handle (worker side) ---
type StopFn = Box<dyn Fn() -> bool + Send>;
type MirrorFn = Box<dyn Fn(&Progress) + Send>;

/// One download/verify/extract/install run; dropping it unfinished reports a failure,
/// so no card is ever left open.
pub struct Job {
    id: u64,
    cancel: Arc<AtomicBool>,
    stop: Option<StopFn>,
    mirror: Option<MirrorFn>,
    progress: Progress,
    finished: bool,
}

impl Job {
    pub fn start(label: impl Into<String>) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        lock(&CANCELS).push((id, Arc::clone(&cancel)));
        emit(Event::Started { id, label: label.into() });
        Self { id, cancel, stop: None, mirror: None, progress: Progress::default(), finished: false }
    }

    #[cfg(test)]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Also stops when `f` says so (the worker's Cancel button).
    pub fn with_stop(mut self, f: impl Fn() -> bool + Send + 'static) -> Self {
        self.stop = Some(Box::new(f));
        self
    }

    /// Copies every progress step into another view (the worker bar, the update banner).
    pub fn with_mirror(mut self, f: impl Fn(&Progress) + Send + 'static) -> Self {
        self.mirror = Some(Box::new(f));
        self
    }

    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || self.stop.as_ref().is_some_and(|f| f())
    }

    /// `Err(CANCELLED)` once the job was asked to stop.
    pub fn check(&self) -> Result<(), String> {
        if self.stopped() { Err(CANCELLED.into()) } else { Ok(()) }
    }

    fn publish(&self) {
        if let Some(m) = &self.mirror {
            m(&self.progress);
        }
        emit(Event::Update { id: self.id, progress: self.progress.clone() });
    }

    pub fn stage(&mut self, stage: Stage, detail: impl Into<String>) {
        self.progress = Progress { stage, detail: detail.into(), done: 0, total: 0 };
        self.publish();
    }

    fn bytes(&mut self, done: u64, total: u64) {
        self.progress.done = done;
        self.progress.total = total;
        self.publish();
    }

    /// Downloads `url` (HTTPS only) to `dest` with live byte counts; `expected` 0 asks the server.
    pub fn fetch(&mut self, url: &str, dest: &Path, expected: u64) -> Result<(), String> {
        self.check().inspect_err(|_| {
            let _ = std::fs::remove_file(dest);
        })?;
        let name = url.rsplit('/').next().unwrap_or(url).to_owned();
        self.stage(Stage::Download, name);
        let total = if expected > 0 { expected } else { remote_size(url) };
        let _ = std::fs::remove_file(dest);
        let mut child = Command::new("curl.exe")
            .args(["-sSL", "--proto", "=https", "--proto-redir", "=https", "--fail"])
            .args(["--connect-timeout", "20", "--speed-limit", "1024", "--speed-time", "60", "--max-time", "3600", "-o"])
            .arg(dest)
            .arg(url)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("The download did not start: {e}"))?;
        self.bytes(0, total);
        let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        loop {
            if self.stopped() {
                abort(&mut child, dest);
                return Err(CANCELLED.into());
            }
            match child.try_wait() {
                Ok(Some(exit)) => {
                    let got = settle(dest, exit.success(), exit.code(), expected)?;
                    self.bytes(got, total.max(got));
                    return Ok(());
                }
                Ok(None) => {
                    self.bytes(size(dest), total);
                    std::thread::sleep(POLL);
                }
                Err(e) => {
                    abort(&mut child, dest);
                    return Err(format!("The download stopped: {e}"));
                }
            }
        }
    }

    /// SHA-256 of `path` against `want`; a mismatch deletes the file.
    pub fn verify(&mut self, path: &Path, want: &str) -> Result<(), String> {
        self.check()?;
        self.stage(Stage::Verify, "SHA-256");
        let got = crate::modmanifest::sha256_file(path).map_err(|e| format!("Reading the download: {e}"))?;
        if got.eq_ignore_ascii_case(want) {
            return Ok(());
        }
        let _ = std::fs::remove_file(path);
        Err(format!("SHA-256 mismatch (got {got}, expected {want}); the file was deleted and nothing was installed."))
    }

    pub fn finish(mut self, result: Result<String, String>) -> Result<String, String> {
        self.finished = true;
        emit(Event::Finished { id: self.id, result: result.clone() });
        result
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        lock(&CANCELS).retain(|(i, _)| *i != self.id);
        if !self.finished {
            emit(Event::Finished { id: self.id, result: Err(STOPPED.into()) });
        }
    }
}

// --- Worker Bridge: SDK installs keep the shared busy flag and its Cancel button ---
/// Marks the worker busy for an install; `false` while another task holds it.
pub fn claim_worker(worker: &Arc<Mutex<WorkerState>>, label: &str) -> bool {
    let mut st = lock(worker);
    if st.busy {
        return false;
    }
    st.busy = true;
    st.paused = false;
    st.stop_mode = StopMode::None;
    st.active_task = ActiveTask::InstallingSdk;
    st.progress = 0.02;
    st.status = format!("Downloading {label}...");
    true
}

/// A job that stops on the worker's Cancel and mirrors its stage into the worker bar.
pub fn worker_job(label: &str, worker: &Arc<Mutex<WorkerState>>) -> Job {
    let (w1, w2, name) = (Arc::clone(worker), Arc::clone(worker), label.to_owned());
    Job::start(label)
        .with_stop(move || lock(&w1).stop_mode == StopMode::Cancel)
        .with_mirror(move |p| {
            let mut st = lock(&w2);
            st.progress = p.fraction().max(0.02);
            st.status = if p.stage == Stage::Download && p.total > 0 {
                format!("Downloading {name}: {} / {}", human_bytes(p.done), human_bytes(p.total))
            } else {
                format!("{} {name}...", p.stage.label())
            };
        })
}

/// Logs the outcome and frees the worker, whatever happened; a Play pressed meanwhile starts now.
pub fn release_worker(worker: &Arc<Mutex<WorkerState>>, tag: &str, msg: &str) {
    let mut st = lock(worker);
    st.push_log(format!("[{tag}] {msg}"));
    st.status = msg.to_owned();
    st.busy = false;
    st.paused = false;
    st.stop_mode = StopMode::None;
    st.active_task = ActiveTask::Idle;
    st.progress = 1.0;
    st.stats_dirty = true;
    if st.launch_after_compile {
        st.launch_after_compile = false;
        st.launch_ready = true;
    }
}

/// Kills curl, waits so Windows releases its handle, then deletes the partial file.
fn abort(child: &mut std::process::Child, dest: &Path) {
    let _ = child.kill();
    let _ = child.wait();
    let _ = std::fs::remove_file(dest);
}

/// Keeps a finished download only when curl succeeded and the size is right; else deletes it.
fn settle(dest: &Path, success: bool, code: Option<i32>, expected: u64) -> Result<u64, String> {
    let got = std::fs::metadata(dest).map_or(0, |m| m.len());
    let err = if !success || got == 0 {
        curl_error(code)
    } else if expected > 0 && got != expected {
        let (g, e) = (human_bytes(got), human_bytes(expected));
        format!("The download has the wrong size ({g} instead of {e}); it was deleted and nothing was installed.")
    } else {
        return Ok(got);
    };
    let _ = std::fs::remove_file(dest);
    Err(err)
}

fn curl_error(code: Option<i32>) -> String {
    match code {
        Some(6) => "The server's name could not be resolved: check the connection.".into(),
        Some(7) => "Could not connect to the server: check the connection or a firewall.".into(),
        Some(22) => "The server answered with an error (the file may have moved).".into(),
        Some(23) => "Writing the download failed: check the free disk space.".into(),
        Some(28) => "The download timed out (no data for 60 s).".into(),
        Some(35 | 60) => "The secure connection failed (TLS).".into(),
        Some(56) => "The connection dropped during the download.".into(),
        c => format!("The download failed (curl exit {}): check the connection or GitHub.", c.unwrap_or(-1)),
    }
}

/// The file's size from a HEAD request (last `content-length` after redirects); 0 if unknown.
fn remote_size(url: &str) -> u64 {
    Command::new("curl.exe")
        .args(["-sIL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "5", "--max-time", "8"])
        .arg(url)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| content_length(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(0)
}

fn content_length(headers: &str) -> u64 {
    headers
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim().eq_ignore_ascii_case("content-length").then(|| v.trim().parse::<u64>().ok()).flatten()
        })
        .last()
        .unwrap_or(0)
}

// --- Progress Table (UI side) ---
#[derive(Clone, Debug)]
pub struct JobView {
    pub id: u64,
    pub label: String,
    pub progress: Progress,
    /// Smoothed bytes per second while downloading.
    pub speed: f64,
    pub ended: Option<(Instant, Result<String, String>)>,
    sample: (Instant, u64),
}

fn linger(r: &Result<String, String>) -> Duration {
    if r.is_ok() { LINGER_OK } else { LINGER_ERR }
}

impl JobView {
    pub fn eta(&self) -> Option<Duration> {
        let p = &self.progress;
        (self.ended.is_none() && p.stage == Stage::Download && p.total > p.done && self.speed > 1.0)
            .then(|| Duration::from_secs_f64((p.total - p.done) as f64 / self.speed))
    }

    /// Stage, bytes, speed and ETA while running; the outcome once finished.
    pub fn line(&self) -> String {
        match &self.ended {
            Some((_, Ok(_))) => crate::i18n::t("download.done"),
            Some((_, Err(e))) => crate::i18n::translate_ui(e),
            None => {
                let p = &self.progress;
                let stage_key = match p.stage {
                    Stage::Download => "download.stage.download",
                    Stage::Verify => "download.stage.verify",
                    Stage::Extract => "download.stage.extract",
                    Stage::Install => "download.stage.install",
                };
                let mut s = crate::i18n::plain(stage_key, &[]);
                if p.stage == Stage::Download {
                    s += &if p.total > 0 {
                        format!(" · {} / {}", human_bytes(p.done), human_bytes(p.total))
                    } else {
                        format!(" · {}", human_bytes(p.done))
                    };
                    if self.speed > 1.0 {
                        s += &format!(" · {}/s", human_bytes(self.speed as u64));
                    }
                    if let Some(eta) = self.eta() {
                        s += &format!(" · {} {}", crate::i18n::plain("download.eta", &[]), human_secs(eta));
                    }
                } else if !p.detail.is_empty() {
                    s += &format!(" · {}", p.detail);
                }
                crate::i18n::shape(&s)
            }
        }
    }

    fn expired(&self, now: Instant) -> bool {
        self.ended.as_ref().is_some_and(|(t, r)| now.duration_since(*t) >= linger(r))
    }
}

static TABLE: Mutex<Vec<JobView>> = Mutex::new(Vec::new());

fn apply(table: &mut Vec<JobView>, ev: Event, now: Instant) {
    match ev {
        Event::Started { id, label } => {
            table.push(JobView { id, label, progress: Progress::default(), speed: 0.0, ended: None, sample: (now, 0) });
        }
        Event::Update { id, progress } => {
            if let Some(v) = table.iter_mut().find(|v| v.id == id) {
                let dt = now.duration_since(v.sample.0).as_secs_f64();
                if progress.stage != Stage::Download || progress.done < v.sample.1 {
                    v.speed = 0.0;
                    v.sample = (now, progress.done);
                } else if dt >= 0.5 {
                    let inst = (progress.done - v.sample.1) as f64 / dt;
                    v.speed = if v.speed == 0.0 { inst } else { 0.6 * v.speed + 0.4 * inst };
                    v.sample = (now, progress.done);
                }
                v.progress = progress;
            }
        }
        Event::Finished { id, result } => {
            if let Some(v) = table.iter_mut().find(|v| v.id == id) {
                v.ended = Some((now, result));
            }
        }
    }
}

/// Drains the channel, drops expired cards, and returns the cards to draw plus
/// how long until the next one expires (so an idle window still closes it).
pub fn poll() -> (Vec<JobView>, Option<Duration>) {
    let now = Instant::now();
    let mut table = lock(&TABLE);
    for ev in lock(&hub().rx).try_iter() {
        apply(&mut table, ev, now);
    }
    table.retain(|v| !v.expired(now));
    let wake = table
        .iter()
        .filter_map(|v| v.ended.as_ref().map(|(t, r)| (*t + linger(r)).saturating_duration_since(now)))
        .min();
    (table.clone(), wake)
}

/// Closes a finished card now.
pub fn dismiss(id: u64) {
    lock(&TABLE).retain(|v| v.id != id || v.ended.is_none());
}

/// Fills the table with one card per state for preview screenshots.
pub fn seed_preview() {
    let now = Instant::now();
    let mut t = lock(&TABLE);
    let card = |id, label: &str, stage, done, total, speed, ended: Option<Result<String, String>>| JobView {
        id: u64::MAX - id,
        label: label.into(),
        progress: Progress { stage, detail: if stage == Stage::Extract { "12 files".into() } else { String::new() }, done, total },
        speed,
        ended: ended.map(|r| (now + Duration::from_secs(600), r)),
        sample: (now, done),
    };
    t.push(card(1, "dlssg_sm86 0.4.3-bugfix2", Stage::Download, 61 << 20, 139 << 20, 4.2 * 1_048_576.0, None));
    t.push(card(2, "Intel XeSS 3.0.2", Stage::Extract, 0, 0, 0.0, None));
    t.push(card(3, "ScriptHook VI 0.8.1", Stage::Verify, 0, 0, 0.0, Some(Err("SHA-256 mismatch (got 3F2A..., expected C251...); the file was deleted and nothing was installed.".into()))));
}

pub fn human_bytes(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.2} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} KB", b.div_ceil(1024)),
    }
}

pub fn human_secs(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        s if s >= 3600 => format!("{} h {:02} m", s / 3600, (s % 3600) / 60),
        s if s >= 60 => format!("{} m {:02} s", s / 60, s % 60),
        s => format!("{s} s"),
    }
}

// --- Job Cards (drawn by ui.rs every frame) ---
/// One card per running or recently finished job under the top bar, with Cancel / Dismiss.
pub fn draw_cards(ctx: &egui::Context, pal: &crate::theme::Palette, rtl: bool) {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        set_context(ctx);
        if std::env::var("MIVC_PREVIEW_STATE").as_deref() == Ok("downloads") {
            seed_preview();
        }
    });
    let (cards, wake) = poll();
    if cards.iter().any(|v| v.ended.is_none()) {
        ctx.request_repaint_after(POLL);
    } else if let Some(w) = wake {
        ctx.request_repaint_after(w);
    }
    if cards.is_empty() {
        return;
    }
    let (anchor, off) = if rtl {
        (egui::Align2::LEFT_TOP, egui::vec2(18.0, 66.0))
    } else {
        (egui::Align2::RIGHT_TOP, egui::vec2(-18.0, 66.0))
    };
    let (mut stop, mut close) = (None, None);
    egui::Area::new(egui::Id::new("download_cards")).order(egui::Order::Foreground).anchor(anchor, off).show(ctx, |ui| {
        for v in &cards {
            let accent = match &v.ended {
                Some((_, Err(_))) => pal.coral,
                Some(_) => pal.cyan,
                None => pal.pink,
            };
            egui::Frame::new()
                .fill(pal.card.gamma_multiply(0.96))
                .stroke(egui::Stroke::new(1.1_f32, accent.gamma_multiply(0.8)))
                .corner_radius(egui::CornerRadius::same(8))
                .inner_margin(egui::Margin::symmetric(12, 9))
                .show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.horizontal(|ui| {
                        ui.allocate_ui(egui::vec2(272.0, 18.0), |ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&v.label).size(12.0).strong().color(pal.text)).truncate());
                        });
                        let tip = if v.ended.is_none() {
                            crate::i18n::t("download.cancel")
                        } else {
                            crate::i18n::t("download.dismiss")
                        };
                        if ui.small_button("X").on_hover_text(tip).clicked() {
                            if v.ended.is_none() { stop = Some(v.id) } else { close = Some(v.id) }
                        }
                    });
                    ui.add(egui::Label::new(egui::RichText::new(v.line()).size(11.0).color(pal.text_muted)).wrap());
                    if v.ended.is_none() {
                        let (bar, _) = ui.allocate_exact_size(egui::vec2(300.0, 6.0), egui::Sense::hover());
                        ui.painter().rect_filled(bar, egui::CornerRadius::same(3), pal.bg_base.gamma_multiply(0.9));
                        let fill = egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * v.progress.fraction(), bar.height()));
                        ui.painter().rect_filled(fill, egui::CornerRadius::same(3), accent);
                    }
                });
            ui.add_space(6.0);
        }
    });
    if let Some(id) = stop {
        cancel(id);
    }
    if let Some(id) = close {
        dismiss(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(id: u64) -> Option<JobView> {
        poll().0.into_iter().find(|v| v.id == id)
    }

    #[test]
    fn the_table_tracks_stage_speed_eta_and_closes_finished_cards() {
        let t0 = Instant::now();
        let mut t = Vec::new();
        apply(&mut t, Event::Started { id: 1, label: "x".into() }, t0);
        let dl = |done| Progress { stage: Stage::Download, detail: String::new(), done, total: 10 << 20 };
        apply(&mut t, Event::Update { id: 1, progress: dl(0) }, t0);
        apply(&mut t, Event::Update { id: 1, progress: dl(2 << 20) }, t0 + Duration::from_secs(1));
        assert!((t[0].speed - 2_097_152.0).abs() < 1.0, "{}", t[0].speed);
        assert_eq!(t[0].eta(), Some(Duration::from_secs(4)));
        assert!(t[0].line().contains("2.0 MB / 10.0 MB") && t[0].line().contains("ETA 4 s"), "{}", t[0].line());
        let v = Progress { stage: Stage::Verify, detail: "SHA-256".into(), done: 0, total: 0 };
        apply(&mut t, Event::Update { id: 1, progress: v }, t0 + Duration::from_secs(2));
        assert_eq!(t[0].eta(), None);
        assert_eq!(t[0].line(), "Verifying · SHA-256");
        assert!((t[0].progress.fraction() - 0.86).abs() < 1e-6);
        let end = t0 + Duration::from_secs(3);
        apply(&mut t, Event::Finished { id: 1, result: Err("bad".into()) }, end);
        assert_eq!(t[0].line(), "bad");
        assert!(!t[0].expired(end + LINGER_ERR - Duration::from_millis(1)));
        assert!(t[0].expired(end + LINGER_ERR));
    }

    #[test]
    fn a_job_dropped_unfinished_still_closes_its_card() {
        let id = {
            let job = Job::start("orphan test");
            job.id()
        };
        let v = view(id).expect("card");
        assert_eq!(v.ended.map(|(_, r)| r), Some(Err(STOPPED.to_owned())));
        dismiss(id);
        assert!(view(id).is_none());
    }

    #[test]
    fn a_cancel_kills_the_download_and_deletes_the_partial_file() {
        let dest = std::env::temp_dir().join(format!("mivc-dl-cancel-{}", std::process::id()));
        std::fs::write(&dest, b"partial").unwrap();
        let mut job = Job::start("cancel test");
        let id = job.id();
        cancel(id);
        let t = Instant::now();
        assert_eq!(job.fetch("https://github.com/x/y.zip", &dest, 1 << 20), Err(CANCELLED.to_owned()));
        assert!(t.elapsed() < Duration::from_secs(3));
        assert!(!dest.exists());
        let r = job.finish(Err(CANCELLED.into()));
        assert!(r.is_err());
        assert!(view(id).is_some_and(|v| v.ended.is_some()));
    }

    #[test]
    fn a_worker_stop_cancels_a_download_mid_flight() {
        let dest = std::env::temp_dir().join(format!("mivc-dl-stop-{}", std::process::id()));
        let flag = Arc::new(AtomicBool::new(false));
        let f2 = Arc::clone(&flag);
        let mut job = Job::start("stop test").with_stop(move || f2.load(Ordering::Acquire));
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            flag.store(true, Ordering::Release);
        });
        // A non-routable address keeps curl connecting until the stop lands (or it fails offline).
        let r = job.fetch("https://10.255.255.1/never.zip", &dest, 1 << 20);
        assert!(r.is_err());
        assert!(!dest.exists());
    }

    #[test]
    fn a_network_failure_is_an_error_and_leaves_no_file() {
        let dest = std::env::temp_dir().join(format!("mivc-dl-net-{}", std::process::id()));
        let mut job = Job::start("network test");
        let r = job.fetch("https://127.0.0.1:9/none.zip", &dest, 1 << 20);
        assert!(r.as_ref().is_err_and(|e| e.contains("connect") || e.contains("curl exit")), "{r:?}");
        assert!(!dest.exists());
        let _ = job.finish(r.map(|_| String::new()));
    }

    #[test]
    fn a_bad_hash_deletes_the_file() {
        let f = std::env::temp_dir().join(format!("mivc-dl-hash-{}", std::process::id()));
        std::fs::write(&f, b"abc").unwrap();
        let mut job = Job::start("hash test");
        assert!(job.verify(&f, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD").is_ok());
        let bad = job.verify(&f, &"00".repeat(32));
        assert!(bad.is_err_and(|e| e.contains("mismatch")));
        assert!(!f.exists());
        let _ = job.finish(Ok(String::new()));
    }

    #[test]
    fn an_abort_deletes_a_partial_file_the_writer_still_holds_open() {
        let dest = std::env::temp_dir().join(format!("mivc-dl-abort-{}", std::process::id()));
        let _ = std::fs::remove_file(&dest);
        let ps = format!(
            "$f = [IO.File]::Open('{}', 'Create', 'Write', 'None'); $f.Write([byte[]](1..64), 0, 64); $f.Flush(); Start-Sleep 30",
            dest.display()
        );
        let mut child = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let t = Instant::now();
        while std::fs::metadata(&dest).map_or(true, |m| m.len() == 0) && t.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(dest.exists(), "the writer never created the file");
        assert!(std::fs::remove_file(&dest).is_err(), "the writer should still hold the file open");
        abort(&mut child, &dest);
        assert!(!dest.exists());
    }

    #[test]
    fn a_short_or_failed_body_is_deleted_and_a_complete_one_kept() {
        let f = std::env::temp_dir().join(format!("mivc-dl-settle-{}", std::process::id()));
        std::fs::write(&f, b"partial").unwrap();
        assert!(settle(&f, true, Some(0), 1 << 20).is_err_and(|e| e.contains("wrong size")));
        assert!(!f.exists());
        std::fs::write(&f, b"partial").unwrap();
        assert!(settle(&f, false, Some(56), 0).is_err_and(|e| e.contains("dropped")));
        assert!(!f.exists());
        std::fs::write(&f, b"partial").unwrap();
        assert_eq!(settle(&f, true, Some(0), 7), Ok(7));
        assert_eq!(settle(&f, true, Some(0), 0), Ok(7));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn play_pressed_during_an_install_launches_once_it_is_released() {
        let w = Arc::new(Mutex::new(WorkerState::default()));
        assert!(claim_worker(&w, "x"));
        assert!(!claim_worker(&w, "y"));
        lock(&w).launch_after_compile = true;
        release_worker(&w, "sdk", "done");
        let st = lock(&w);
        assert!(!st.busy && st.launch_ready && !st.launch_after_compile);
    }

    #[test]
    fn sizes_come_from_the_last_redirect_and_format_plainly() {
        let h = "HTTP/1.1 302 Found\r\ncontent-length: 0\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 145644848\r\n";
        assert_eq!(content_length(h), 145_644_848);
        assert_eq!(content_length("HTTP/1.1 200 OK\r\n"), 0);
        assert_eq!(human_bytes(145_644_848), "138.9 MB");
        assert_eq!(human_secs(Duration::from_secs(125)), "2 m 05 s");
        assert_eq!(human_secs(Duration::from_secs(3720)), "1 h 02 m");
    }
}
