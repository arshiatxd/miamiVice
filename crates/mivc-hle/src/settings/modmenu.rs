//! In-game `F2` Mod Menu overlay for MiamiVice (`MIAMIVICE_MOD_MENU=1` or `LARP_TRAINER=1`).
//!
//! Provides quick live toggles for built-in QoL/gameplay mods and shows
//! Z-ROX trainer bridge & external `mods\` DLL/ASI status.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mivc_gpu::overlay::{self, Band, Panel, Row, Span, Tone};

use super::menu::{BACK, CONFIRM, DOWN, LEFT, MOD_TOGGLE, RIGHT, TOGGLE, UP};

static LOADED_MODS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static OPEN: AtomicBool = AtomicBool::new(false);

pub fn record_loaded_mod(name: &str) {
    let mut guard = LOADED_MODS.lock().unwrap_or_else(|e| e.into_inner());
    if !guard.iter().any(|m| m == name) {
        guard.push(name.to_owned());
    }
}

pub fn loaded_mods() -> Vec<String> {
    LOADED_MODS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn trainer_enabled() -> bool {
    std::env::var("MIAMIVICE_MOD_MENU")
        .or_else(|_| mivc_core::env("MIVC_TRAINER"))
        .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "on"))
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

pub fn close_if_open() {
    if OPEN.swap(false, Ordering::Relaxed) {
        let mut st = MOD_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.held = 0;
        st.repeat = None;
        st.swallow = true;
        overlay::hide();
    }
}

#[derive(Default)]
struct ModState {
    cursor: usize,
    held: u32,
    repeat: Option<(u32, Instant)>,
    swallow: bool,
}

static MOD_STATE: Mutex<ModState> = Mutex::new(ModState {
    cursor: 0,
    held: 0,
    repeat: None,
    swallow: false,
});

const ITEMS: &[(&str, &str)] = &[
    ("_w_type", "World: Weather"),
    ("_w_cycle", "World: Weather Cycle"),
    ("_w_hour", "World: Time of Day"),
    ("_w_freeze", "World: Freeze Time"),
    ("_w_speed", "World: Time Speed"),
    ("_w_release", "World: Script Weather Lock"),
    ("first_person", "First-Person View (F7)"),
    ("frame_generation", "Frame Generation Multiplier"),
    ("frame_generator", "Frame Gen Engine"),
    ("exposure", "Live Exposure (EV)"),
    ("upscaler_sharpening", "Upscaler Sharpening"),
    ("reflex", "NVIDIA Reflex Low Latency"),
    ("texture_detail", "Texture Detail Bias"),
    ("_direct_cam", "Direct 1:1 Mouse Camera"),
    ("_map_mouse", "World Map Mouse Pan/Zoom"),
    ("_zrox", "Z-ROX Bridge & mods\\"),
];

pub fn input(held: u32, anything: bool) -> bool {
    if !trainer_enabled() {
        return false;
    }
    let mut st = MOD_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let pressed = held & !st.held;
    st.held = held;

    if pressed & MOD_TOGGLE != 0 {
        if OPEN.load(Ordering::Relaxed) {
            OPEN.store(false, Ordering::Relaxed);
            st.repeat = None;
            st.swallow = true;
            overlay::hide();
        } else {
            super::menu::close_if_open();
            OPEN.store(true, Ordering::Relaxed);
            st.swallow = false;
            drop(st);
            render_panel();
        }
        return true;
    }

    if pressed & TOGGLE != 0 && OPEN.load(Ordering::Relaxed) {
        OPEN.store(false, Ordering::Relaxed);
        st.repeat = None;
        st.swallow = false;
        overlay::hide();
        return false;
    }

    if !OPEN.load(Ordering::Relaxed) {
        if st.swallow && anything {
            return true;
        }
        st.swallow = false;
        return false;
    }

    let now = Instant::now();
    let dirs = UP | DOWN | LEFT | RIGHT;
    let mut act = pressed;
    match st.repeat {
        _ if pressed & dirs != 0 => {
            let d = pressed & dirs;
            st.repeat = Some((d & d.wrapping_neg(), now + Duration::from_millis(320)));
        }
        Some((d, _)) if held & d == 0 => st.repeat = None,
        Some((d, at)) if now >= at => {
            act |= d;
            st.repeat = Some((d, now + Duration::from_millis(90)));
        }
        _ => {}
    }

    if act & BACK != 0 {
        OPEN.store(false, Ordering::Relaxed);
        st.repeat = None;
        st.swallow = true;
        overlay::hide();
        return true;
    }

    if act & UP != 0 {
        st.cursor = (st.cursor + ITEMS.len() - 1) % ITEMS.len();
    } else if act & DOWN != 0 {
        st.cursor = (st.cursor + 1) % ITEMS.len();
    } else if act & (LEFT | RIGHT | CONFIRM) != 0 {
        let key = ITEMS[st.cursor].0;
        let forward = act & LEFT == 0;
        if key.starts_with("_w_") {
            crate::weather::menu_step(key, forward);
        } else if !key.starts_with('_') {
            super::step_by_key(key, forward);
        }
    }
    let cur = st.cursor;
    drop(st);
    if act != 0 {
        render_with_cursor(cur);
    }
    true
}

fn render_panel() {
    let cur = MOD_STATE.lock().unwrap_or_else(|e| e.into_inner()).cursor;
    render_with_cursor(cur);
}

fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
    Span {
        column,
        text: text.into(),
        tone,
    }
}

fn render_with_cursor(cursor: usize) {
    const COLS: u16 = 66;
    let mut rows = Vec::new();
    rows.push(Row {
        band: Band::Title,
        spans: vec![
            span(1, "MIAMIVICE MOD MENU", Tone::Heading),
            span(44, "F2 CLOSE", Tone::Dim),
        ],
    });
    rows.push(Row {
        band: Band::Plain,
        spans: vec![span(1, "World (this session only), Runtime & QoL Controls", Tone::Dim)],
    });
    rows.push(Row {
        band: Band::Rule,
        spans: Vec::new(),
    });

    let loaded_mods = LOADED_MODS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for (idx, &(key, label)) in ITEMS.iter().enumerate() {
        let selected = idx == cursor;
        let band = if selected { Band::Selected } else { Band::Plain };
        let label_tone = if selected { Tone::Heading } else { Tone::Text };
        let (val, val_tone) = match key {
            "_direct_cam" => {
                let on = mivc_core::env("MIVC_MOUSE_CAMERA").is_ok_and(|v| v.trim().eq_ignore_ascii_case("direct"));
                (
                    if on { "Active (1:1 Raw)".to_owned() } else { "Stick Emulated".to_owned() },
                    if on { Tone::Now } else { Tone::Dim },
                )
            }
            "_map_mouse" => {
                let off = mivc_core::env("MIVC_MAP_MOUSE").is_ok_and(|v| v.trim() == "0");
                (
                    if off { "Disabled".to_owned() } else { "Enabled".to_owned() },
                    if off { Tone::Dim } else { Tone::Now },
                )
            }
            "_zrox" => {
                let bridge = mivc_core::env("MIVC_TRAINER").is_ok_and(|v| v.trim() == "1");
                let text = if loaded_mods.is_empty() {
                    if bridge { "Bridge Ready (0 DLLs)".to_owned() } else { "No mods\\ DLLs".to_owned() }
                } else {
                    format!("{} loaded ({})", loaded_mods.len(), loaded_mods.join(", "))
                };
                (text, if loaded_mods.is_empty() { Tone::Dim } else { Tone::Value })
            }
            k if k.starts_with("_w_") => (
                crate::weather::menu_value(k),
                if crate::weather::installed() { Tone::Value } else { Tone::Dim },
            ),
            _ => (super::value_label_by_key(key), Tone::Value),
        };
        let mut shown_val = val;
        if shown_val.chars().count() > 26 {
            shown_val = shown_val.chars().take(25).collect::<String>() + "…";
        }
        rows.push(Row {
            band,
            spans: vec![span(2, label, label_tone), span(36, shown_val, val_tone)],
        });
    }

    rows.push(Row {
        band: Band::Rule,
        spans: Vec::new(),
    });
    rows.push(Row {
        band: Band::Plain,
        spans: vec![span(
            1,
            "Up/Down Select   Left/Right/Enter Toggle   F1 Settings   F2 Close",
            Tone::Dim,
        )],
    });

    overlay::show(Panel {
        columns: COLS,
        rows,
    });
}
