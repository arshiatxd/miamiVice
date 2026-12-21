//! Process-wide card VRAM budget, usage tracking, and pressure reaction.
//! Queries DXGI local/non-local usage once per frame to gate caches and copies.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use crate::hostmem::Pool;

// --- Pool Classification ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Class {
    Cache = 0,
    Placeable,
    TitleDemand,
    Required,
}

pub(crate) const CLASSES: [(Class, &str); 4] = [
    (Class::Cache, "cache"),
    (Class::Placeable, "placeable"),
    (Class::TitleDemand, "the title's streaming"),
    (Class::Required, "required"),
];

pub(crate) fn class(pool: Pool) -> Class {
    match pool {
        Pool::Streamed | Pool::Geometry => Class::TitleDemand,
        Pool::Copies | Pool::Bind => Class::Placeable,
        Pool::Textures
        | Pool::FedHeap
        | Pool::RayTracing
        | Pool::FrameGen
        | Pool::Sharpen
        | Pool::RayReconstruction
        | Pool::Upload
        | Pool::ReadBack
        | Pool::Diagnostics
        | Pool::AliasPool => Class::Required,
    }
}

// --- Card Figures & Pressure ---

static ASKED: AtomicU64 = AtomicU64::new(0);

/// Sets an explicit lower card budget override in bytes (`--card-budget`).
pub fn ask(budget: Option<u64>) {
    ASKED.store(budget.unwrap_or(0), Relaxed);
    if let Some(b) = budget {
        tracing::info!("card memory: budget {} MB (--card-budget); the lower of it and the system's holds", b >> 20);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Pressure {
    Normal = 0,
    Tight = 1,
    Spilling = 2,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Figures {
    pub(crate) budget: u64,
    pub(crate) system: u64,
    pub(crate) used: u64,
    pub(crate) shared: u64,
}

impl Figures {
    pub(crate) fn target(&self) -> u64 {
        let margin = if self.budget >= (16 << 30) {
            (self.budget / 16).max(MARGIN_LARGE)
        } else if self.budget >= (9 << 30) {
            (self.budget / 14).max(MARGIN_MID)
        } else {
            (self.budget / 16).max(MARGIN_LEAST)
        };
        self.budget.saturating_sub(margin)
    }

    pub(crate) fn reserve(&self) -> u64 {
        (self.budget / 16).clamp(RESERVE_LEAST, RESERVE_MOST)
    }

    /// True on <= 8 GiB cards where local VRAM budget is tight.
    pub(crate) fn small_budget(&self) -> bool {
        self.budget > 0 && self.budget < (7_500 << 20)
    }

    /// Shared (NON_LOCAL) usage above this threshold during local pressure indicates WDDM spill.
    pub(crate) fn shared_spill_limit(&self) -> u64 {
        if self.budget < (9 << 30) { 1_536 << 20 } else { 2_560 << 20 }
    }

    pub(crate) fn pressure(&self) -> Pressure {
        let spill = self.shared_spill_limit();
        if self.used > self.budget
            || (self.used >= self.target() && self.shared >= spill)
            || self.shared >= spill.saturating_mul(2)
        {
            Pressure::Spilling
        } else if self.used >= self.target() {
            Pressure::Tight
        } else {
            Pressure::Normal
        }
    }
}

const MARGIN_LEAST: u64 = 512 << 20;
const MARGIN_MID: u64 = 640 << 20;
const MARGIN_LARGE: u64 = 768 << 20;
const RESERVE_LEAST: u64 = 256 << 20;
const RESERVE_MOST: u64 = 1 << 30;
const HELD: Duration = Duration::from_millis(50);

static PRESSURE: AtomicU8 = AtomicU8::new(Pressure::Normal as u8);
static SMALL_BUDGET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn pressure() -> Pressure {
    match PRESSURE.load(Relaxed) {
        1 => Pressure::Tight,
        2 => Pressure::Spilling,
        _ => Pressure::Normal,
    }
}

pub(crate) fn is_small_vram() -> bool {
    SMALL_BUDGET.load(Relaxed)
}

struct Look {
    frame: u64,
    at: Option<Instant>,
    figures: Option<Figures>,
    heaps: u64,
}

static LOOK: Mutex<Look> = Mutex::new(Look { frame: 0, at: None, figures: None, heaps: 0 });
static ROOM: AtomicU64 = AtomicU64::new(NO_FIGURES);
const NO_FIGURES: u64 = u64::MAX;
static ROOM_LOOKS: AtomicU64 = AtomicU64::new(0);

/// Last cached card headroom under target without taking DXGI locks.
pub(crate) fn room() -> (u64, Option<u64>) {
    let looks = ROOM_LOOKS.load(std::sync::atomic::Ordering::Acquire);
    let room = ROOM.load(Relaxed);
    (looks, (room != NO_FIGURES).then_some(room))
}

#[cfg(test)]
pub(crate) fn set_room(room: Option<u64>) {
    ROOM.store(room.unwrap_or(NO_FIGURES), Relaxed);
    ROOM_LOOKS.fetch_add(1, std::sync::atomic::Ordering::Release);
}

fn look() -> (Option<Figures>, u64) {
    let frame = crate::frame::current();
    let mut l = LOOK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if l.at.is_some_and(|at| l.frame == frame && at.elapsed() < HELD) {
        return (l.figures, l.heaps);
    }
    let asked = ASKED.load(Relaxed);
    l.figures = crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, _, shared]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
        shared,
    });
    l.heaps = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps);
    ROOM.store(l.figures.map_or(NO_FIGURES, |f| f.target().saturating_sub(f.used)), Relaxed);
    if let Some(f) = l.figures {
        PRESSURE.store(f.pressure() as u8, Relaxed);
        SMALL_BUDGET.store(f.small_budget(), Relaxed);
    }
    ROOM_LOOKS.fetch_add(1, std::sync::atomic::Ordering::Release);
    PLACED_SINCE.store(0, Relaxed);
    (l.frame, l.at) = (frame, Some(Instant::now()));
    add(LOOKS, 1);
    if l.figures.is_some_and(|f| f.used > f.target()) {
        add(LOOKS_OVER, 1);
    }
    (l.figures, l.heaps)
}

pub(crate) fn fresh_figures() -> Option<Figures> {
    let asked = ASKED.load(Relaxed);
    crate::host::host().and_then(|h| h.video_memory()).map(|[system, used, _, shared]| Figures {
        budget: if asked == 0 { system } else { system.min(asked) },
        system,
        used,
        shared,
    })
}

pub(crate) fn figures() -> Option<Figures> {
    look().0
}

// --- Texture Detail & Placement Gates ---

static TEXTURE_DROP: AtomicU64 = AtomicU64::new(0);
static TEXTURE_DROP_PLACED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The player's texture detail: `levels` below the title's choice.
pub fn ask_texture_drop(levels: u32) {
    let levels = levels.min(MOST_TEXTURE_DROP);
    if TEXTURE_DROP.swap(u64::from(levels), Relaxed) != u64::from(levels) {
        tracing::info!("card memory: streamed textures {levels} levels below the title's choice");
    }
}

/// The most levels [`ask_texture_drop`] takes: the bands are four, and the
/// coarsest stays.
const MOST_TEXTURE_DROP: u32 = 2;

/// The levels below the title's choice; read at every band the title
/// chooses.
pub fn texture_drop() -> u32 {
    TEXTURE_DROP.load(Relaxed) as u32
}

/// The title's band choice is the layer's: [`ask_texture_drop`] reaches it.
pub fn texture_drop_placed() {
    TEXTURE_DROP_PLACED.store(true, Relaxed);
}

/// The texture detail's line for the menu: empty when it takes effect.
pub fn texture_drop_status() -> String {
    if TEXTURE_DROP_PLACED.load(Relaxed) {
        String::new()
    } else {
        mivc_core::i18n::text("status.texture_drop_inactive").to_owned()
    }
}

pub(crate) fn may_grow(bytes: u64) -> bool {
    let (Some(f), at_look) = look() else { return true };
    if f.pressure() == Pressure::Spilling {
        return false;
    }
    let grown = crate::texheap::bytes().map_or(0, |[heaps, _]| heaps.saturating_sub(at_look));
    f.used + grown + bytes <= f.target()
}

pub(crate) fn may_place(bytes: u64) -> bool {
    let Some(f) = figures() else { return true };
    if f.pressure() == Pressure::Spilling {
        return false;
    }
    let cap = (f.budget / 10 * 8).min(f.target());
    reserve_placement(&PLACED_SINCE, f.used, cap, bytes)
}

/// Stricter placement gate for optional GPU-upload scratch chunks so 6-8 GB GPUs keep local VRAM for targets/FG.
pub(crate) fn may_place_scratch(bytes: u64) -> bool {
    let Some(f) = figures() else { return true };
    if scratch_blocked(f, bytes) {
        return false;
    }
    let cap = (f.budget / 10 * 8).min(f.target());
    reserve_placement(&PLACED_SINCE, f.used, cap, bytes)
}

fn scratch_blocked(f: Figures, bytes: u64) -> bool {
    if f.pressure() != Pressure::Normal {
        return true;
    }
    if f.small_budget() && f.used.saturating_add(bytes) > f.budget / 4 * 3 {
        return true;
    }
    false
}

fn reserve_placement(placed: &AtomicU64, used: u64, limit: u64, bytes: u64) -> bool {
    placed.try_update(Relaxed, Relaxed, |current| {
        let next = current.checked_add(bytes)?;
        (next <= limit.checked_sub(used)?).then_some(next)
    }).is_ok()
}

pub(crate) fn share_pool() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match mivc_core::env("MIVC_ALIAS_SHARE").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    static BY_BUDGET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_BUDGET.get() {
        Some(&share) => share,
        None => figures().is_some_and(|f| *BY_BUDGET.get_or_init(|| f.budget < SHARE_UNDER)),
    })
}

const SHARE_UNDER: u64 = 10 << 30;

pub(crate) fn pack_copies() -> bool {
    static ASKED: std::sync::LazyLock<Option<bool>> =
        std::sync::LazyLock::new(|| match mivc_core::env("MIVC_PACK_COPIES").as_deref() {
            Ok("1") => Some(true),
            Ok("0") => Some(false),
            _ => None,
        });
    static BY_CARD: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ASKED.unwrap_or_else(|| match BY_CARD.get() {
        Some(&pack) => pack,
        None => figures().is_some_and(|f| {
            *BY_CARD.get_or_init(|| packs_on(crate::host::host().is_some_and(|h| h.is_amd()), f.budget))
        }),
    })
}

fn packs_on(amd: bool, budget: u64) -> bool {
    amd && budget < PACK_UNDER
}

const PACK_UNDER: u64 = 17 << 30;

#[cfg(test)]
mod pack_tests {
    #[test]
    fn copies_pack_on_amd_cards_up_to_16_gb_only() {
        assert!(super::packs_on(true, 8 << 30));
        assert!(super::packs_on(true, 16 << 30));
        assert!(!super::packs_on(true, 24 << 30));
        assert!(!super::packs_on(false, 8 << 30));
    }
}

/// The bytes [`may_place`] allowed since the last look at the system.
static PLACED_SINCE: AtomicU64 = AtomicU64::new(0);

// What was given up and what went past the target, since the last line.
const LOOKS: usize = 0;
const LOOKS_OVER: usize = 1;
/// Kept textures dropped for the target, and their bytes.
pub(crate) const KEPT_DROPPED: usize = 2;
pub(crate) const KEPT_DROPPED_BYTES: usize = 3;
/// Textures placed in a heap made past the target (no room in the heaps
/// there were), and textures larger than a heap, given one of their own.
pub(crate) const PAST_TARGET: usize = 4;
pub(crate) const OWN_HEAP: usize = 5;
/// Streamed textures placed; those of them placed on 4 KiB, and the bytes that took less than the default
/// alignment would have (`crate::texheap`).
pub(crate) const PLACED: usize = 6;
pub(crate) const PLACED_SMALL: usize = 7;
pub(crate) const PLACED_SMALL_SAVED: usize = 8;
const COUNTS: usize = 9;

static COUNT: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];

/// Counts `n` of `what` (one of the constants above).
pub(crate) fn add(what: usize, n: u64) {
    COUNT[what].fetch_add(n, Relaxed);
}

/// The budget's part of the account's line (`crate::hostmem` `line`), with `kept` bytes of kept textures
/// and the account `a`; the counts are since the last call.
pub(crate) fn line(a: &crate::hostmem::Account, kept: u64) -> String {
    let c: [u64; COUNTS] = std::array::from_fn(|i| COUNT[i].swap(0, Relaxed));
    let mb = |b: u64| b >> 20;
    let Some(f) = figures() else {
        return "; the card's budget: the system reports no figures, so nothing is bounded".to_owned();
    };
    let mut by = [0u64; CLASSES.len()];
    for (pool, bytes) in a.largest(crate::hostmem::Place::Card) {
        by[class(pool) as usize] += bytes;
    }
    // The kept textures are the streamed pool's cache; the heaps' free
    // space is nobody's.
    let kept = kept.min(by[Class::TitleDemand as usize]);
    by[Class::TitleDemand as usize] -= kept;
    by[Class::Cache as usize] += kept + a.free[crate::hostmem::Place::Card as usize];
    let named: u64 = by.iter().sum();
    by[Class::Required as usize] += f.used.saturating_sub(named);
    let classes = CLASSES.iter().map(|&(class, name)| format!("{name} {}", mb(by[class as usize]))).collect::<Vec<_>>().join(", ");
    let heaps = crate::texheap::blocks().map_or(String::new(), |[blocks, pooled, all]| {
        format!(
            "; the streamed textures' heaps: {blocks} of {} MB, {} MB in heaps of one texture",
            mb(crate::texheap::BLOCK),
            mb(all.saturating_sub(pooled))
        )
    });
    format!(
        "; the card's budget: target {} of a budget of {}{}, the use {} it by {}; by class: {classes} (what no pool names \
         is with the required){heaps}; since the last line: {} of {} looks over the target, {} kept textures dropped for \
         it ({} MB), {} textures placed in a heap made past it, {} given a heap of their own; of {} streamed textures \
         placed {} on 4 KiB, {} MB less than at 64 KiB",
        mb(f.target()),
        mb(f.budget),
        if f.budget < f.system { " (--card-budget)" } else { "" },
        if f.used > f.target() { "over" } else { "under" },
        mb(f.used.abs_diff(f.target())),
        c[LOOKS_OVER],
        c[LOOKS],
        c[KEPT_DROPPED],
        mb(c[KEPT_DROPPED_BYTES]),
        c[PAST_TARGET],
        c[OWN_HEAP],
        c[PLACED],
        c[PLACED_SMALL],
        mb(c[PLACED_SMALL_SAVED]),
    )
}

#[cfg(test)]
mod placement_budget_tests {
    use super::*;

    #[test]
    fn only_one_racing_request_can_take_the_last_bytes() {
        let placed = AtomicU64::new(0);
        let barrier = std::sync::Barrier::new(8);
        let winners = std::thread::scope(|s| {
            let workers: Vec<_> = (0..8).map(|_| s.spawn(|| {
                barrier.wait();
                reserve_placement(&placed, 16, 24, 8)
            })).collect();
            workers.into_iter().map(|w| usize::from(w.join().unwrap())).sum::<usize>()
        });
        assert_eq!(winners, 1);
        assert_eq!(placed.load(Relaxed), 8);
        assert!(!reserve_placement(&placed, 25, 24, 0));
        assert!(!reserve_placement(&placed, 0, u64::MAX, u64::MAX));
        assert_eq!(placed.load(Relaxed), 8);
    }

    #[test]
    fn shared_spill_and_tight_scratch_pressure_gates() {
        let normal_8g = Figures {
            budget: 8_400 << 20,
            system: 8_400 << 20,
            used: 6_650 << 20,
            shared: 1_100 << 20,
        };
        assert_eq!(normal_8g.pressure(), Pressure::Normal);
        assert!(!scratch_blocked(normal_8g, 4 << 20));

        let laptop_6g = Figures {
            budget: 5_100 << 20,
            system: 5_100 << 20,
            used: 4_000 << 20,
            shared: 900 << 20,
        };
        assert_eq!(laptop_6g.pressure(), Pressure::Normal);
        assert!(scratch_blocked(laptop_6g, 4 << 20));

        let tight_6g = Figures { used: 4_850 << 20, ..laptop_6g };
        assert_eq!(tight_6g.pressure(), Pressure::Tight);
        assert!(scratch_blocked(tight_6g, 4 << 20));

        let spilling_6g = Figures { shared: 1_600 << 20, ..tight_6g };
        assert_eq!(spilling_6g.pressure(), Pressure::Spilling);
        assert!(scratch_blocked(spilling_6g, 4 << 20));

        let extreme_shared = Figures { shared: 3_200 << 20, ..laptop_6g };
        assert_eq!(extreme_shared.pressure(), Pressure::Spilling);
    }
}
