//! Full Mouse & Keyboard support for `larp` (`LARP_CONTROLS=auto|mnk|pad`).
//!
//! - Raw Input (`WM_INPUT`) mouse look mapped smoothly to the right analog stick
//! - Mouse buttons: LMB = Right Trigger (Shoot/Gas), RMB = Left Trigger (Aim/Brake),
//!   MMB = Right Stick Click, XButton1 = LB, XButton2 = RB
//! - Scroll wheel (`WM_MOUSEWHEEL`) for weapon/radio cycling (`LARP_WHEEL_SENS`, `LARP_WHEEL_SCROLL_INVERT`)
//! - Natural PC GTA keybinds + customizable `controls.ini` beside `larp`
//! - Auto cursor capture on window click (when in `mnk` mode or no controller used),
//!   auto release on focus loss, `F10` menu open, or `Alt+Tab`
//! - On the world map the mouse is let go and drives the map (`crate::mapmouse`:
//!   click = waypoint, drag = pan, wheel = zoom); it is taken back when the map closes

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::time::Instant;

use super::{
    A, B, DOWN, LEFT, LEFT_SHOULDER, LEFT_STICK, MENU, PadState, RIGHT, RIGHT_SHOULDER, RIGHT_STICK,
    UP, VIEW, X, Y, KeyState,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControlsMode {
    Auto,
    Mnk,
    Pad,
}

pub fn controls_mode() -> ControlsMode {
    static MODE: OnceLock<ControlsMode> = OnceLock::new();
    *MODE.get_or_init(|| {
        let v = std::env::var("LARP_CONTROLS")
            .or_else(|_| std::env::var("DARNER_CONTROLS"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match v.as_str() {
            "mnk" | "kbm" | "kb" | "mouse" | "keyboard" => ControlsMode::Mnk,
            "pad" | "controller" | "gamepad" => ControlsMode::Pad,
            _ => ControlsMode::Auto,
        }
    })
}

pub fn mnk_enabled() -> bool {
    controls_mode() != ControlsMode::Pad
}

static RAW_DX: AtomicI32 = AtomicI32::new(0);
static RAW_DY: AtomicI32 = AtomicI32::new(0);
static WHEEL_ACCUM: AtomicI32 = AtomicI32::new(0);
static MOUSE_BUTTONS: AtomicU32 = AtomicU32::new(0);
static CAPTURED: AtomicBool = AtomicBool::new(false);
static REGISTERED: AtomicBool = AtomicBool::new(false);
static SENS_BITS: AtomicU32 = AtomicU32::new(0);
static INVERT_Y: AtomicBool = AtomicBool::new(false);
static WHEEL_INVERT: AtomicBool = AtomicBool::new(false);
static VEHICLE_AUTO_CENTER: AtomicBool = AtomicBool::new(true);
/// `keyboard_driving` / `LARP_KEYBOARD_DRIVING` (off by default; `crate::vehicle`).
static KEYBOARD_DRIVING: AtomicBool = AtomicBool::new(false);
/// The capture was let go because the world map opened; taken back when it closes.
static MAP_RELEASED: AtomicBool = AtomicBool::new(false);

const MB_LEFT: u32 = 1 << 0;
const MB_RIGHT: u32 = 1 << 1;
const MB_MIDDLE: u32 = 1 << 2;
const MB_X1: u32 = 1 << 3;
const MB_X2: u32 = 1 << 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TriggerMode {
    Press,
    Hold,
    Tap,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct KeyBind {
    vk: u8,
    mode: TriggerMode,
}

struct ContextBindings {
    buttons: Vec<(KeyBind, u32)>,
    left_trigger: Vec<KeyBind>,
    right_trigger: Vec<KeyBind>,
    move_up: Vec<KeyBind>,
    move_down: Vec<KeyBind>,
    move_left: Vec<KeyBind>,
    move_right: Vec<KeyBind>,
}

struct Bindings {
    // Primary/legacy flat buttons (kept for `bound_keys_of` compatibility & global binds)
    buttons: Vec<(u8, u32)>,
    left_trigger_vk: u8,
    right_trigger_vk: u8,
    move_up: u8,
    move_down: u8,
    move_left: u8,
    move_right: u8,
    // Context-aware + Tap/Hold bindings
    global: ContextBindings,
    on_foot: Option<ContextBindings>,
    in_vehicle: Option<ContextBindings>,
    aiming: Option<ContextBindings>,
    camera_menu: Option<ContextBindings>,
    hold_vks: std::collections::HashSet<u8>,
}

fn parse_vk(name: &str) -> Option<u8> {
    let s = name.trim().to_ascii_uppercase();
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(b);
        }
    }
    if let Some(hex) = s.strip_prefix("0X") {
        if let Ok(v) = u8::from_str_radix(hex, 16) {
            return Some(v);
        }
    }
    match s.as_str() {
        "SPACE" | "SPACEBAR" => Some(0x20),
        "SHIFT" => Some(0x10),
        "LSHIFT" | "LEFT_SHIFT" | "LEFTSHIFT" => Some(0xA0),
        "RSHIFT" | "RIGHT_SHIFT" | "RIGHTSHIFT" => Some(0xA1),
        "CTRL" | "CONTROL" => Some(0x11),
        "LCTRL" | "LCONTROL" | "LEFT_CTRL" | "LEFTCTRL" => Some(0xA2),
        "RCTRL" | "RCONTROL" | "RIGHT_CTRL" | "RIGHTCTRL" => Some(0xA3),
        "ALT" | "MENU" => Some(0x12),
        "LALT" | "LMENU" | "LEFT_ALT" | "LEFTALT" => Some(0xA4),
        "RALT" | "RMENU" | "RIGHT_ALT" | "RIGHTALT" => Some(0xA5),
        "TAB" => Some(0x09),
        "ENTER" | "RETURN" => Some(0x0D),
        "ESC" | "ESCAPE" => Some(0x1B),
        "BACKSPACE" | "BACK" => Some(0x08),
        "UP" | "ARROW_UP" => Some(0x26),
        "DOWN" | "ARROW_DOWN" => Some(0x28),
        "LEFT" | "ARROW_LEFT" => Some(0x25),
        "RIGHT" | "ARROW_RIGHT" => Some(0x27),
        "CAPSLOCK" | "CAPS" => Some(0x14),
        "INSERT" | "INS" => Some(0x2D),
        "DELETE" | "DEL" => Some(0x2E),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        "NUM0" | "NUMPAD0" => Some(0x60),
        "NUM1" | "NUMPAD1" => Some(0x61),
        "NUM2" | "NUMPAD2" => Some(0x62),
        "NUM3" | "NUMPAD3" => Some(0x63),
        "NUM4" | "NUMPAD4" => Some(0x64),
        "NUM5" | "NUMPAD5" => Some(0x65),
        "NUM6" | "NUMPAD6" => Some(0x66),
        "NUM7" | "NUMPAD7" => Some(0x67),
        "NUM8" | "NUMPAD8" => Some(0x68),
        "NUM9" | "NUMPAD9" => Some(0x69),
        "MINUS" | "-" => Some(0xBD),
        "EQUALS" | "PLUS" | "=" => Some(0xBB),
        "COMMA" | "," => Some(0xBC),
        "PERIOD" | "DOT" | "." => Some(0xBE),
        "SLASH" | "/" => Some(0xBF),
        "SEMICOLON" | ";" => Some(0xBA),
        "LBRACKET" | "[" => Some(0xDB),
        "RBRACKET" | "]" => Some(0xDD),
        "BACKSLASH" | "\\" => Some(0xDC),
        "GRAVE" | "TILDE" | "`" => Some(0xC0),
        "QUOTE" | "'" => Some(0xDE),
        _ => None,
    }
}

fn parse_ini_text(text: &str) -> HashMap<String, String> {
    let mut custom = HashMap::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.split([';', '#']).next().unwrap_or("").trim();
        if t.is_empty() || t.starts_with('[') {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                custom.insert(key, val);
            }
        }
    }
    custom
}

#[derive(Default)]
struct IniSections {
    global: HashMap<String, String>,
    on_foot: HashMap<String, String>,
    in_vehicle: HashMap<String, String>,
    aiming: HashMap<String, String>,
    camera_menu: HashMap<String, String>,
}

fn parse_ini_sections(text: &str) -> IniSections {
    let mut out = IniSections::default();
    let mut section = String::new();
    for line in text.trim_start_matches('\u{FEFF}').lines() {
        let t = line.split([';', '#']).next().unwrap_or("").trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with('[') && t.ends_with(']') {
            section = t[1..t.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
            let val = v.trim().to_owned();
            if key.is_empty() || val.is_empty() {
                continue;
            }
            let target = match section.as_str() {
                "onfoot" | "on_foot" => &mut out.on_foot,
                "invehicle" | "in_vehicle" | "vehicle" => &mut out.in_vehicle,
                "aiming" | "combat" => &mut out.aiming,
                "cameramenu" | "camera_menu" | "menu" => &mut out.camera_menu,
                _ => &mut out.global,
            };
            target.insert(key, val);
        }
    }
    out
}

fn parse_bind_token(tok: &str) -> Option<KeyBind> {
    let t = tok.trim();
    if let Some(rest) = t.strip_prefix("hold:").or_else(|| t.strip_prefix("HOLD:")) {
        parse_vk(rest).map(|vk| KeyBind { vk, mode: TriggerMode::Hold })
    } else if let Some(rest) = t.strip_prefix("tap:").or_else(|| t.strip_prefix("TAP:")) {
        parse_vk(rest).map(|vk| KeyBind { vk, mode: TriggerMode::Tap })
    } else if let Some(rest) = t.strip_prefix("press:").or_else(|| t.strip_prefix("PRESS:")) {
        parse_vk(rest).map(|vk| KeyBind { vk, mode: TriggerMode::Press })
    } else {
        parse_vk(t).map(|vk| KeyBind { vk, mode: TriggerMode::Press })
    }
}

#[derive(Default)]
struct KeyTrack {
    down_at: Option<Instant>,
    hold_fired: bool,
    tap_until: Option<Instant>,
}

static KEY_TRACK: Mutex<Option<HashMap<u8, KeyTrack>>> = Mutex::new(None);

fn bind_active(bind: KeyBind, keys: &[KeyState], hold_vks: &std::collections::HashSet<u8>, now: Instant) -> bool {
    let is_down = key_held(keys, bind.vk);
    match bind.mode {
        TriggerMode::Press => is_down,
        TriggerMode::Hold => {
            if !is_down {
                return false;
            }
            let guard = KEY_TRACK.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .as_ref()
                .and_then(|m| m.get(&bind.vk))
                .is_some_and(|t| t.hold_fired)
        }
        TriggerMode::Tap => {
            if hold_vks.contains(&bind.vk) {
                let guard = KEY_TRACK.lock().unwrap_or_else(|e| e.into_inner());
                guard
                    .as_ref()
                    .and_then(|m| m.get(&bind.vk))
                    .and_then(|t| t.tap_until)
                    .is_some_and(|until| now <= until)
            } else {
                is_down
            }
        }
    }
}

fn update_key_tracker(keys: &[KeyState], hold_vks: &std::collections::HashSet<u8>, now: Instant) {
    let mut guard = KEY_TRACK.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    let mut tracked_vks: std::collections::HashSet<u8> = hold_vks.iter().copied().collect();
    for k in keys {
        tracked_vks.insert(k.virtual_key);
    }
    for vk in tracked_vks {
        let down = key_held(keys, vk);
        let entry = map.entry(vk).or_default();
        if down {
            if entry.down_at.is_none() {
                entry.down_at = Some(now);
                entry.hold_fired = false;
            } else if let Some(t) = entry.down_at
                && now.duration_since(t) >= std::time::Duration::from_millis(260)
            {
                entry.hold_fired = true;
            }
        } else if entry.down_at.is_some() {
            if !entry.hold_fired && hold_vks.contains(&vk) {
                entry.tap_until = Some(now + std::time::Duration::from_millis(110));
            }
            entry.down_at = None;
            entry.hold_fired = false;
        }
    }
}

fn key_held(keys: &[KeyState], vk: u8) -> bool {
    // `gameinput::host::keys()` intentionally omits generic VK_SHIFT/CONTROL/MENU
    // (0x10..=0x12) and reports left/right virtual keys (0xA0..=0xA5) instead.
    match vk {
        0x10 => keys.iter().any(|k| matches!(k.virtual_key, 0x10 | 0xA0 | 0xA1)),
        0x11 => keys.iter().any(|k| matches!(k.virtual_key, 0x11 | 0xA2 | 0xA3)),
        0x12 => keys.iter().any(|k| matches!(k.virtual_key, 0x12 | 0xA4 | 0xA5)),
        _ => keys.iter().any(|k| k.virtual_key == vk),
    }
}

fn load_config() -> &'static Bindings {
    static CONFIG: OnceLock<Bindings> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let mut sens = std::env::var("LARP_MOUSE_SENS")
            .or_else(|_| std::env::var("DARNER_MOUSE_SENS"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.05)
            .unwrap_or(1.0);
        let mut invert_y = std::env::var("LARP_MOUSE_INVERT_Y")
            .or_else(|_| std::env::var("DARNER_MOUSE_INVERT_Y"))
            .is_ok_and(|v| v.trim() == "1");
        let mut wheel_inv = std::env::var("LARP_WHEEL_SCROLL_INVERT")
            .or_else(|_| std::env::var("DARNER_WHEEL_SCROLL_INVERT"))
            .is_ok_and(|v| v.trim() == "1");
        let mut auto_center = std::env::var("LARP_VEHICLE_AUTO_CENTER")
            .or_else(|_| std::env::var("DARNER_VEHICLE_AUTO_CENTER"))
            .map_or(true, |v| v.trim() != "0");
        let mut keyboard_driving = std::env::var("LARP_KEYBOARD_DRIVING").is_ok_and(|v| v.trim() == "1");

        let mut sections = IniSections::default();
        let mut custom: HashMap<String, String> = HashMap::new();
        let mut candidates: Vec<std::path::PathBuf> = Vec::new();
        if let Ok(explicit) = std::env::var("LARP_CONTROLS_INI") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(std::path::PathBuf::from(trimmed));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(root) = exe.parent().and_then(|p| p.parent()) {
                candidates.push(root.join("controls.ini"));
                candidates.push(root.join("data").join("7952987A").join("controls.ini"));
            }
            if let Some(bin) = exe.parent() {
                candidates.push(bin.join("controls.ini"));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("controls.ini"));
        }
        for path in candidates {
            if let Ok(text) = std::fs::read_to_string(&path) {
                custom = parse_ini_text(&text);
                sections = parse_ini_sections(&text);
                tracing::info!(
                    path = %path.display(),
                    entries = custom.len(),
                    "loaded custom controls.ini"
                );
                break;
            }
        }

        if let Some(v) = custom
            .get("sensitivity")
            .or_else(|| custom.get("mouse_sensitivity"))
            .and_then(|s| s.parse::<f32>().ok())
        {
            if v.is_finite() && v >= 0.01 {
                sens = v;
            }
        }
        if let Some(v) = custom.get("invert_y") {
            invert_y = v == "1" || v.eq_ignore_ascii_case("true");
        }
        if let Some(v) = custom.get("wheel_invert") {
            wheel_inv = v == "1" || v.eq_ignore_ascii_case("true");
        }
        if let Some(v) = custom.get("vehicle_auto_center") {
            auto_center = !(v == "0" || v.eq_ignore_ascii_case("false"));
        }
        if let Some(v) = custom.get("keyboard_driving") {
            keyboard_driving = v == "1" || v.eq_ignore_ascii_case("true");
        }

        SENS_BITS.store(sens.to_bits(), Ordering::Relaxed);
        INVERT_Y.store(invert_y, Ordering::Relaxed);
        WHEEL_INVERT.store(wheel_inv, Ordering::Relaxed);
        VEHICLE_AUTO_CENTER.store(auto_center, Ordering::Relaxed);
        KEYBOARD_DRIVING.store(keyboard_driving, Ordering::Relaxed);

        let mut hold_vks = std::collections::HashSet::new();
        let build_ctx = |map: &HashMap<String, String>, defaults: bool, hold_set: &mut std::collections::HashSet<u8>| -> ContextBindings {
            let mut lookup = |names: &[&str], def_vk: Option<u8>| -> Vec<KeyBind> {
                for &name in names {
                    if let Some(raw) = map.get(name) {
                        let parsed: Vec<KeyBind> = raw.split(',').filter_map(parse_bind_token).collect();
                        if !parsed.is_empty() {
                            for b in &parsed {
                                if b.mode == TriggerMode::Hold {
                                    hold_set.insert(b.vk);
                                }
                            }
                            return parsed;
                        }
                    }
                }
                if defaults {
                    def_vk.map(|vk| vec![KeyBind { vk, mode: TriggerMode::Press }]).unwrap_or_default()
                } else {
                    Vec::new()
                }
            };
            let mut btns: Vec<(KeyBind, u32)> = Vec::new();
            let mut add = |names: &[&str], def: Option<u8>, bit: u32| {
                for b in lookup(names, def) {
                    btns.push((b, bit));
                }
            };
            add(&["menu", "start"], defaults.then_some(0x1B), MENU);
            add(&["pause"], defaults.then_some(b'P'), MENU);
            add(&["view", "back", "select"], defaults.then_some(b'V'), VIEW);
            add(&["map"], defaults.then_some(b'M'), MENU);
            add(&["a", "sprint", "sprint_confirm"], defaults.then_some(0x10), A);
            add(&["confirm"], defaults.then_some(0x0D), A);
            add(&["x", "jump", "jump_handbrake"], defaults.then_some(0x20), X);
            add(&["b", "reload", "reload_cancel"], defaults.then_some(b'R'), B);
            add(&["cancel"], defaults.then_some(0x08), B);
            add(&["y", "enter_vehicle"], defaults.then_some(b'F'), Y);
            add(&["interact"], defaults.then_some(b'E'), RIGHT);
            add(&["lb", "weapon_wheel"], defaults.then_some(0x09), LEFT_SHOULDER);
            add(&["rb", "cover"], defaults.then_some(b'Q'), RIGHT_SHOULDER);
            add(&["ls", "crouch", "crouch_stealth"], defaults.then_some(0x11), LEFT_STICK);
            add(&["rs", "look_behind"], defaults.then_some(b'C'), RIGHT_STICK);
            add(&["dpadup", "dpad_up"], defaults.then_some(0x26), UP);
            add(&["dpaddown", "dpad_down"], defaults.then_some(0x28), DOWN);
            add(&["dpadleft", "dpad_left"], defaults.then_some(0x25), LEFT);
            add(&["dpadright", "dpad_right"], defaults.then_some(0x27), RIGHT);
            if defaults {
                btns.push((KeyBind { vk: b'1', mode: TriggerMode::Press }, UP));
                btns.push((KeyBind { vk: b'2', mode: TriggerMode::Press }, DOWN));
                btns.push((KeyBind { vk: b'3', mode: TriggerMode::Press }, LEFT));
                btns.push((KeyBind { vk: b'4', mode: TriggerMode::Press }, RIGHT));
            }
            ContextBindings {
                buttons: btns,
                left_trigger: lookup(&["lt", "aim_key", "aim_brake"], defaults.then_some(b'Z')),
                right_trigger: lookup(&["rt", "shoot_key", "shoot_accel"], defaults.then_some(b'X')),
                move_up: lookup(&["moveup", "move_up", "move_forward"], defaults.then_some(b'W')),
                move_down: lookup(&["movedown", "move_down", "move_back"], defaults.then_some(b'S')),
                move_left: lookup(&["moveleft", "move_left"], defaults.then_some(b'A')),
                move_right: lookup(&["moveright", "move_right"], defaults.then_some(b'D')),
            }
        };

        let global_ctx = build_ctx(if sections.global.is_empty() { &custom } else { &sections.global }, true, &mut hold_vks);
        let on_foot = (!sections.on_foot.is_empty()).then(|| build_ctx(&sections.on_foot, false, &mut hold_vks));
        let in_vehicle = (!sections.in_vehicle.is_empty()).then(|| build_ctx(&sections.in_vehicle, false, &mut hold_vks));
        let aiming = (!sections.aiming.is_empty()).then(|| build_ctx(&sections.aiming, false, &mut hold_vks));
        let camera_menu = (!sections.camera_menu.is_empty()).then(|| build_ctx(&sections.camera_menu, false, &mut hold_vks));

        let legacy_buttons: Vec<(u8, u32)> = global_ctx.buttons.iter().map(|(b, bit)| (b.vk, *bit)).collect();
        let single_key = |v: &[KeyBind], default: u8| -> u8 { v.first().map_or(default, |b| b.vk) };
        let lt_vk = single_key(&global_ctx.left_trigger, b'Z');
        let rt_vk = single_key(&global_ctx.right_trigger, b'X');
        let up_vk = single_key(&global_ctx.move_up, b'W');
        let dn_vk = single_key(&global_ctx.move_down, b'S');
        let lf_vk = single_key(&global_ctx.move_left, b'A');
        let rg_vk = single_key(&global_ctx.move_right, b'D');

        tracing::info!(
            sensitivity = sens,
            invert_y,
            wheel_invert = wheel_inv,
            binds = legacy_buttons.len(),
            hold_keys = hold_vks.len(),
            "mouse & keyboard config ready"
        );

        Bindings {
            buttons: legacy_buttons,
            left_trigger_vk: lt_vk,
            right_trigger_vk: rt_vk,
            move_up: up_vk,
            move_down: dn_vk,
            move_left: lf_vk,
            move_right: rg_vk,
            global: global_ctx,
            on_foot,
            in_vehicle,
            aiming,
            camera_menu,
            hold_vks,
        }
    })
}

/// The keys mouse & keyboard binds to each gamepad control (`controls.ini`,
/// or the defaults), first choice first: what the key-cap prompts show
/// (`larp_game::prompts::use_bound_keys`). The right stick's directions are
/// the mouse and are left out, so their prompts keep the stick's picture.
pub fn bound_keys() -> Vec<(larp_core::pad::PadControl, Vec<u8>)> {
    bound_keys_of(load_config())
}

fn bound_keys_of(cfg: &Bindings) -> Vec<(larp_core::pad::PadControl, Vec<u8>)> {
    use larp_core::pad::PadControl as C;
    // Virtual keys of the mouse buttons, as `prompts::key_label` names them.
    const VK_LBUTTON: u8 = 0x01;
    const VK_RBUTTON: u8 = 0x02;
    const VK_MBUTTON: u8 = 0x04;
    const VK_XBUTTON1: u8 = 0x05;
    const VK_XBUTTON2: u8 = 0x06;

    // In the order `load_config` binds them, which puts a control's named
    // action (sprint, enter_vehicle, interact, ...) before its extra keys.
    let keys = |bit: u32| -> Vec<u8> {
        let mut found: Vec<u8> = Vec::new();
        for &(vk, bound) in &cfg.buttons {
            if bound == bit && !found.contains(&vk) {
                found.push(vk);
            }
        }
        found
    };
    let then = |mut first: Vec<u8>, more: &[u8]| -> Vec<u8> {
        for &vk in more {
            if !first.contains(&vk) {
                first.push(vk);
            }
        }
        first
    };
    vec![
        (C::Menu, keys(MENU)),
        (C::View, keys(VIEW)),
        (C::A, keys(A)),
        (C::B, keys(B)),
        (C::X, keys(X)),
        (C::Y, keys(Y)),
        (C::Up, keys(UP)),
        (C::Down, keys(DOWN)),
        (C::Left, keys(LEFT)),
        (C::Right, keys(RIGHT)),
        (C::LeftShoulder, then(keys(LEFT_SHOULDER), &[VK_XBUTTON1])),
        (C::RightShoulder, then(keys(RIGHT_SHOULDER), &[VK_XBUTTON2])),
        (C::LeftStick, keys(LEFT_STICK)),
        (C::RightStick, then(keys(RIGHT_STICK), &[VK_MBUTTON])),
        // The mouse buttons are the triggers first (`mnk_pad`): aim and shoot.
        (C::LeftTrigger, then(vec![VK_RBUTTON], &[cfg.left_trigger_vk])),
        (C::RightTrigger, then(vec![VK_LBUTTON], &[cfg.right_trigger_vk])),
        (C::LeftStickUp, vec![cfg.move_up]),
        (C::LeftStickDown, vec![cfg.move_down]),
        (C::LeftStickLeft, vec![cfg.move_left]),
        (C::LeftStickRight, vec![cfg.move_right]),
    ]
}

pub fn mouse_captured() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

pub(super) fn discard_motion() {
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    WHEEL_ACCUM.store(0, Ordering::Relaxed);
    crate::mousehook::clear_motion();
    let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
    f.vx = 0.0;
    f.vy = 0.0;
    f.last = None;
    f.last_motion = None;
}

/// The look sensitivity (`controls.ini` `sensitivity`, `LARP_MOUSE_SENS`; 1.0 by default),
/// also the direct camera's multiplier (`mousehook`).
pub fn look_sensitivity() -> f32 {
    let _ = load_config();
    f32::from_bits(SENS_BITS.load(Ordering::Relaxed)).max(0.01)
}

/// Whether the title's vehicle camera auto-center stays (`vehicle_auto_center`,
/// `LARP_VEHICLE_AUTO_CENTER`; on by default). Off, `crate::vehicle` holds
/// the camera where the player left it.
pub fn vehicle_auto_center() -> bool {
    let _ = load_config();
    VEHICLE_AUTO_CENTER.load(Ordering::Relaxed)
}

/// Whether keyboard driving is asked for (`keyboard_driving`,
/// `LARP_KEYBOARD_DRIVING`; off by default). `crate::vehicle::keyboard_driving`
/// says whether it is on.
pub fn keyboard_driving_wanted() -> bool {
    let _ = load_config();
    KEYBOARD_DRIVING.load(Ordering::Relaxed)
}

/// Whether the mouse's vertical look is inverted (`invert_y`).
pub fn look_invert_y() -> bool {
    let _ = load_config();
    INVERT_Y.load(Ordering::Relaxed)
}

#[cfg(windows)]
pub fn register_raw_mouse(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::Input::{RAWINPUTDEVICE, RegisterRawInputDevices};
    if !mnk_enabled() || REGISTERED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = load_config();
    let rid = RAWINPUTDEVICE {
        usUsagePage: 0x01, // HID_USAGE_PAGE_GENERIC
        usUsage: 0x02,     // HID_USAGE_GENERIC_MOUSE
        dwFlags: 0,
        hwndTarget: hwnd,
    };
    let ok = unsafe { RegisterRawInputDevices(&rid, 1, size_of::<RAWINPUTDEVICE>() as u32) };
    if ok == 0 {
        tracing::warn!("mouse: RegisterRawInputDevices failed");
    } else {
        tracing::info!("mouse: Raw Input registered for KB+M camera control");
    }
}

#[cfg(windows)]
pub fn set_capture(hwnd: windows_sys::Win32::Foundation::HWND, capture: bool) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClientRect, ShowCursor};
    let prev = CAPTURED.swap(capture, Ordering::Relaxed);
    if prev == capture {
        return;
    }
    unsafe {
        if capture {
            let mut rc = RECT::default();
            if GetClientRect(hwnd, &mut rc) != 0 {
                let mut tl = windows_sys::Win32::Foundation::POINT { x: rc.left, y: rc.top };
                let mut br = windows_sys::Win32::Foundation::POINT { x: rc.right, y: rc.bottom };
                ClientToScreen(hwnd, &mut tl);
                ClientToScreen(hwnd, &mut br);
                let clip = RECT { left: tl.x, top: tl.y, right: br.x, bottom: br.y };
                ClipCursor(&clip);
            }
            while ShowCursor(0) >= 0 {}
            tracing::debug!("mouse: captured for camera look");
        } else {
            ClipCursor(std::ptr::null());
            while ShowCursor(1) < 0 {}
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            discard_motion();
            tracing::debug!("mouse: released");
        }
    }
}

#[cfg(windows)]
pub fn handle_window_message(
    hwnd: windows_sys::Win32::Foundation::HWND,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> bool {
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTHEADER, RID_INPUT, RIM_TYPEMOUSE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging as wm;

    if !mnk_enabled() {
        return false;
    }
    if !REGISTERED.load(Ordering::Relaxed) {
        register_raw_mouse(hwnd);
    }

    // The world map (`crate::mapmouse`, build 1.0.2.1): while it is open the
    // mouse is let go and its messages drive the map; the capture comes back
    // with the first mouse move after the map closes.
    let on_map = crate::mapmouse::is_map_active();
    if on_map {
        if CAPTURED.load(Ordering::Relaxed) {
            set_capture(hwnd, false);
            MAP_RELEASED.store(true, Ordering::Relaxed);
        }
        if matches!(
            message,
            wm::WM_MOUSEMOVE
                | wm::WM_LBUTTONDOWN
                | wm::WM_LBUTTONUP
                | wm::WM_RBUTTONDOWN
                | wm::WM_RBUTTONUP
                | wm::WM_MBUTTONDOWN
                | wm::WM_MBUTTONUP
                | wm::WM_XBUTTONDOWN
                | wm::WM_MOUSEWHEEL
        ) {
            crate::mapmouse::on_message(hwnd, message, wparam, lparam);
            return false;
        }
    } else if MAP_RELEASED.load(Ordering::Relaxed)
        && matches!(message, wm::WM_MOUSEMOVE | wm::WM_INPUT)
        && !crate::settings::is_open()
        && !crate::settings::is_modmenu_open()
    {
        MAP_RELEASED.store(false, Ordering::Relaxed);
        set_capture(hwnd, true);
    }

    match message {
        wm::WM_KILLFOCUS => {
            MAP_RELEASED.store(false, Ordering::Relaxed);
            crate::mapmouse::on_focus_lost();
            set_capture(hwnd, false);
            false
        }
        wm::WM_ACTIVATE => {
            if (wparam & 0xFFFF) == 0 {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_LBUTTONDOWN => {
            if !CAPTURED.load(Ordering::Relaxed) && super::maps_keys() {
                set_capture(hwnd, true);
                return true;
            }
            MOUSE_BUTTONS.fetch_or(MB_LEFT, Ordering::Relaxed);
            false
        }
        wm::WM_LBUTTONUP => {
            MOUSE_BUTTONS.fetch_and(!MB_LEFT, Ordering::Relaxed);
            false
        }
        wm::WM_RBUTTONDOWN => {
            MOUSE_BUTTONS.fetch_or(MB_RIGHT, Ordering::Relaxed);
            false
        }
        wm::WM_RBUTTONUP => {
            MOUSE_BUTTONS.fetch_and(!MB_RIGHT, Ordering::Relaxed);
            false
        }
        wm::WM_MBUTTONDOWN => {
            MOUSE_BUTTONS.fetch_or(MB_MIDDLE, Ordering::Relaxed);
            false
        }
        wm::WM_MBUTTONUP => {
            MOUSE_BUTTONS.fetch_and(!MB_MIDDLE, Ordering::Relaxed);
            false
        }
        wm::WM_XBUTTONDOWN => {
            let hi = (wparam >> 16) as u16;
            if hi == 1 {
                MOUSE_BUTTONS.fetch_or(MB_X1, Ordering::Relaxed);
            } else if hi == 2 {
                MOUSE_BUTTONS.fetch_or(MB_X2, Ordering::Relaxed);
            }
            false
        }
        wm::WM_XBUTTONUP => {
            let hi = (wparam >> 16) as u16;
            if hi == 1 {
                MOUSE_BUTTONS.fetch_and(!MB_X1, Ordering::Relaxed);
            } else if hi == 2 {
                MOUSE_BUTTONS.fetch_and(!MB_X2, Ordering::Relaxed);
            }
            false
        }
        wm::WM_MOUSEWHEEL => {
            if CAPTURED.load(Ordering::Relaxed) {
                let delta = ((wparam >> 16) as u16) as i16;
                let signed = if WHEEL_INVERT.load(Ordering::Relaxed) {
                    -i32::from(delta)
                } else {
                    i32::from(delta)
                };
                WHEEL_ACCUM.fetch_add(signed, Ordering::Relaxed);
            }
            false
        }
        wm::WM_KEYDOWN => {
            // F1 (Settings), F2 (Mod Menu), or Alt+M releases mouse capture cleanly
            if wparam == 0x70 || wparam == 0x71 {
                set_capture(hwnd, false);
            }
            false
        }
        wm::WM_INPUT => {
            if !CAPTURED.load(Ordering::Relaxed) {
                return false;
            }
            let mut raw = std::mem::MaybeUninit::<RAWINPUT>::zeroed();
            let mut size = size_of::<RAWINPUT>() as u32;
            let got = unsafe {
                GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    raw.as_mut_ptr().cast(),
                    &mut size,
                    size_of::<RAWINPUTHEADER>() as u32,
                )
            };
            if got != u32::MAX {
                let raw = unsafe { raw.assume_init() };
                if raw.header.dwType == RIM_TYPEMOUSE as u32 {
                    let m = unsafe { raw.data.mouse };
                    if (m.usFlags & 1) == 0 {
                        // Relative motion
                        RAW_DX.fetch_add(m.lLastX, Ordering::Relaxed);
                        RAW_DY.fetch_add(m.lLastY, Ordering::Relaxed);
                        // The direct camera's share (LARP_MOUSE_CAMERA=direct; nothing otherwise).
                        crate::mousehook::add_motion(m.lLastX, m.lLastY);
                    }
                }
            }
            false
        }
        _ => false,
    }
}

struct LookFilter {
    vx: f32,
    vy: f32,
    last: Option<Instant>,
    last_motion: Option<Instant>,
}

static LOOK_FILTER: Mutex<LookFilter> = Mutex::new(LookFilter {
    vx: 0.0,
    vy: 0.0,
    last: None,
    last_motion: None,
});

/// Converts raw mouse counts into a responsive right-stick vector using Darner's
/// velocity-filtered radial deadzone-clear curve (`0.24 + 0.76 * len.min(1.0)`).
/// Clearing the game's ~0.24 right-stick deadzone radially preserves exact aim
/// direction while keeping slow and fast mouse sweeps responsive (Issues #11, #30).
fn smooth_mouse_stick(dx: f32, dy: f32, sens: f32, invert_y: bool) -> (f32, f32) {
    let now = Instant::now();
    let (vx, vy) = {
        let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
        let dt = f
            .last
            .replace(now)
            .map(|t| now.duration_since(t).as_secs_f32())
            .unwrap_or(0.004)
            .clamp(0.001, 0.05);
        if dx != 0.0 || dy != 0.0 {
            f.last_motion = Some(now);
        }
        if f.last_motion
            .is_none_or(|t| now.duration_since(t).as_millis() >= 40)
        {
            f.vx = 0.0;
            f.vy = 0.0;
            return (0.0, 0.0);
        }
        // Exponential smoothing (~20 ms tau, matching Darner's mnk.rs)
        let weight = 1.0 - (-dt / 0.020).exp();
        // Scale so `sensitivity = 1.0` maps ~800 counts/sec to full stick deflection
        // (responsive PC-like feel; scales linearly with `sensitivity` in controls.ini).
        let scale = sens * 0.00125 / dt;
        let y_sign = if invert_y { 1.0 } else { -1.0 };
        let target_x = dx * scale;
        let target_y = dy * y_sign * scale;
        f.vx += weight * (target_x - f.vx);
        f.vy += weight * (target_y - f.vy);
        (f.vx, f.vy)
    };

    let length = vx.hypot(vy);
    if length <= 0.001 {
        return (0.0, 0.0);
    }
    // Darner radial deadzone clear (0.24 floor, linear to 1.0) preserving exact angle.
    let gain = (0.24 + 0.76 * length.min(1.0)) / length;
    ((vx * gain).clamp(-1.0, 1.0), (vy * gain).clamp(-1.0, 1.0))
}

/// Builds a `PadState` from PC Mouse & Keyboard when `LARP_CONTROLS=mnk` or mouse is captured.
pub(super) fn mnk_pad(keys: &[KeyState]) -> PadState {
    let cfg = load_config();
    let now = Instant::now();
    update_key_tracker(keys, &cfg.hold_vks, now);

    let on = |vk: u8| -> f32 {
        if key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };
    let active_binds = |list: &[KeyBind]| -> f32 {
        if list.iter().any(|&b| bind_active(b, keys, &cfg.hold_vks, now)) { 1.0 } else { 0.0 }
    };

    let mb = if CAPTURED.load(Ordering::Relaxed) {
        MOUSE_BUTTONS.load(Ordering::Relaxed)
    } else {
        0
    };

    let is_aiming = (mb & MB_RIGHT) != 0 || active_binds(&cfg.global.left_trigger) > 0.0;
    let in_veh = crate::vehicle::seat() != crate::vehicle::Seat::None;
    let driving = crate::vehicle::keyboard_driving() && crate::vehicle::seat() == crate::vehicle::Seat::Driver;
    let lean_key = |vk: u8| matches!(vk, 0x10 | 0x11 | 0xA0..=0xA3);

    let active_ctx = if is_aiming {
        cfg.aiming.as_ref().or(cfg.on_foot.as_ref())
    } else if in_veh {
        cfg.in_vehicle.as_ref()
    } else {
        cfg.on_foot.as_ref()
    };

    let mut buttons = 0u32;
    for ctx in std::iter::once(&cfg.global).chain(cfg.camera_menu.as_ref()).chain(active_ctx) {
        for &(bind, bit) in &ctx.buttons {
            if !(driving && lean_key(bind.vk)) && bind_active(bind, keys, &cfg.hold_vks, now) {
                buttons |= bit;
            }
        }
    }
    if mb & MB_MIDDLE != 0 {
        buttons |= RIGHT_STICK;
    }
    if mb & MB_X1 != 0 {
        buttons |= LEFT_SHOULDER;
    }
    if mb & MB_X2 != 0 {
        buttons |= RIGHT_SHOULDER;
    }

    let wheel = WHEEL_ACCUM.swap(0, Ordering::Relaxed);
    if wheel > 0 {
        buttons |= LEFT;
    } else if wheel < 0 {
        buttons |= RIGHT;
    }

    let lt_binds = active_ctx.filter(|c| !c.left_trigger.is_empty()).map_or(&cfg.global.left_trigger, |c| &c.left_trigger);
    let rt_binds = active_ctx.filter(|c| !c.right_trigger.is_empty()).map_or(&cfg.global.right_trigger, |c| &c.right_trigger);
    let up_binds = active_ctx.filter(|c| !c.move_up.is_empty()).map_or(&cfg.global.move_up, |c| &c.move_up);
    let dn_binds = active_ctx.filter(|c| !c.move_down.is_empty()).map_or(&cfg.global.move_down, |c| &c.move_down);
    let lf_binds = active_ctx.filter(|c| !c.move_left.is_empty()).map_or(&cfg.global.move_left, |c| &c.move_left);
    let rg_binds = active_ctx.filter(|c| !c.move_right.is_empty()).map_or(&cfg.global.move_right, |c| &c.move_right);

    let mut left_trigger = if mb & MB_RIGHT != 0 { 1.0 } else { active_binds(lt_binds) };
    let mut right_trigger = if mb & MB_LEFT != 0 { 1.0 } else { active_binds(rt_binds) };
    let mut left_y = active_binds(up_binds) - active_binds(dn_binds);
    let left_x = active_binds(rg_binds) - active_binds(lf_binds);
    if driving {
        // Move up / down are gas / brake, Shift / Ctrl lean; the mouse's
        // right / left buttons are the left / right shoulders (none while
        // the weapon wheel is open).
        left_trigger = active_binds(lt_binds).max(active_binds(dn_binds));
        right_trigger = active_binds(rt_binds).max(active_binds(up_binds));
        left_y = on(0x10) - on(0x11);
        if !crate::mousehook::is_radial_wheel_active() {
            if mb & MB_RIGHT != 0 {
                buttons |= LEFT_SHOULDER;
            }
            if mb & MB_LEFT != 0 {
                buttons |= RIGHT_SHOULDER;
            }
        }
    }

    // The world map's clicks (`crate::mapmouse`): short presses of A, B, X,
    // LB, RB and the triggers.
    let map = crate::mapmouse::pad();
    for (pressed, bit) in [
        (map.a, A),
        (map.b, B),
        (map.x, X),
        (map.left_shoulder, LEFT_SHOULDER),
        (map.right_shoulder, RIGHT_SHOULDER),
    ] {
        if pressed {
            buttons |= bit;
        }
    }
    if map.left_trigger {
        left_trigger = 1.0;
    }
    if map.right_trigger {
        right_trigger = 1.0;
    }

    let dx = RAW_DX.swap(0, Ordering::Relaxed) as f32;
    let dy = RAW_DY.swap(0, Ordering::Relaxed) as f32;
    let sens = f32::from_bits(SENS_BITS.load(Ordering::Relaxed)).max(0.01);
    // With the direct camera (LARP_MOUSE_CAMERA=direct) live, the mouse turns the camera
    // itself (`mousehook`), not the stick; in menus, the map and the weapon wheel it stays here.
    let (mut rx, mut ry) = if crate::mousehook::camera_live() {
        (0.0, 0.0)
    } else {
        smooth_mouse_stick(dx, dy, sens, INVERT_Y.load(Ordering::Relaxed))
    };

    // Keyboard arrow-style fallback for right stick (I/J/K/L) if mouse isn't moving
    if rx == 0.0 {
        rx = on(b'L') - on(b'J');
    }
    if ry == 0.0 {
        ry = on(b'I') - on(b'K');
    }

    PadState {
        buttons,
        left_trigger,
        right_trigger,
        left_x,
        left_y,
        right_x: rx,
        right_y: ry,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ks(vk: u8) -> KeyState {
        KeyState {
            virtual_key: vk,
            ..Default::default()
        }
    }

    #[test]
    fn ini_parses_with_utf8_bom_comments_and_sections() {
        let raw = "\u{FEFF}sensitivity = 2.5 ; fast\r\n[Controls]\r\njump = E # remap jump\r\nsprint = LSHIFT\r\n";
        let map = parse_ini_text(raw);
        assert_eq!(map.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(map.get("jump").map(String::as_str), Some("E"));
        assert_eq!(map.get("sprint").map(String::as_str), Some("LSHIFT"));
    }

    #[test]
    fn modifier_vks_match_left_and_right_host_keys() {
        // Host reports VK_LSHIFT (0xA0), VK_RCONTROL (0xA3), VK_LMENU (0xA4)
        let keys = [ks(0xA0), ks(0xA3), ks(0xA4)];
        assert!(key_held(&keys, 0x10), "generic SHIFT must match VK_LSHIFT");
        assert!(key_held(&keys, 0xA0), "explicit LSHIFT must match VK_LSHIFT");
        assert!(!key_held(&keys, 0xA1), "explicit RSHIFT must not match VK_LSHIFT");
        assert!(key_held(&keys, 0x11), "generic CTRL must match VK_RCONTROL");
        assert!(key_held(&keys, 0x12), "generic ALT must match VK_LMENU");
    }

    fn default_bindings() -> Bindings {
        let empty = ContextBindings {
            buttons: Vec::new(),
            left_trigger: Vec::new(),
            right_trigger: Vec::new(),
            move_up: Vec::new(),
            move_down: Vec::new(),
            move_left: Vec::new(),
            move_right: Vec::new(),
        };
        Bindings {
            buttons: vec![
                (0x1B, MENU),
                (b'V', VIEW),
                (0x10, A),
                (0x0D, A),
                (0x20, X),
                (b'R', B),
                (0x08, B),
                (b'F', Y),
                (b'E', RIGHT),
                (0x27, RIGHT),
                (0x09, LEFT_SHOULDER),
                (b'Q', RIGHT_SHOULDER),
                (0x11, LEFT_STICK),
                (b'C', RIGHT_STICK),
            ],
            left_trigger_vk: b'Z',
            right_trigger_vk: b'X',
            move_up: b'W',
            move_down: b'S',
            move_left: b'A',
            move_right: b'D',
            global: empty,
            on_foot: None,
            in_vehicle: None,
            aiming: None,
            camera_menu: None,
            hold_vks: std::collections::HashSet::new(),
        }
    }

    #[test]
    fn context_sections_and_tap_hold_parse() {
        let raw = "[OnFoot]\njump = Space, tap:F\nenter_vehicle = hold:F\n[InVehicle]\nreload = R\n";
        let sec = parse_ini_sections(raw);
        assert_eq!(sec.on_foot.get("enter_vehicle").map(String::as_str), Some("hold:F"));
        assert_eq!(sec.in_vehicle.get("reload").map(String::as_str), Some("R"));
        assert_eq!(parse_bind_token("hold:F"), Some(KeyBind { vk: b'F', mode: TriggerMode::Hold }));
        assert_eq!(parse_bind_token("tap:Space"), Some(KeyBind { vk: 0x20, mode: TriggerMode::Tap }));
    }

    fn keys_of(
        bound: &[(larp_core::pad::PadControl, Vec<u8>)],
        control: larp_core::pad::PadControl,
    ) -> Vec<u8> {
        bound
            .iter()
            .find(|(c, _)| *c == control)
            .map(|(_, keys)| keys.clone())
            .unwrap_or_default()
    }

    #[test]
    fn prompts_get_the_keys_that_drive_each_control() {
        use larp_core::pad::PadControl as C;
        let bound = bound_keys_of(&default_bindings());
        // Issue #62: the prompts named the stand-in pad's keys (Y, X, C, F, ...)
        // while mouse & keyboard reads these.
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::X), vec![0x20]);
        assert_eq!(keys_of(&bound, C::A), vec![0x10, 0x0D]);
        assert_eq!(keys_of(&bound, C::Right), vec![b'E', 0x27]);
        assert_eq!(keys_of(&bound, C::LeftStick), vec![0x11]);
        assert_eq!(keys_of(&bound, C::RightStick), vec![b'C', 0x04]);
        assert_eq!(keys_of(&bound, C::LeftShoulder), vec![0x09, 0x05]);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01, b'X']);
        assert_eq!(keys_of(&bound, C::LeftTrigger), vec![0x02, b'Z']);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W']);
        // The mouse is the right stick: no keys, so its prompts stay a stick.
        assert!(keys_of(&bound, C::RightStickUp).is_empty());
    }

    #[test]
    fn a_key_bound_twice_to_one_control_is_listed_once() {
        use larp_core::pad::PadControl as C;
        let mut cfg = default_bindings();
        cfg.buttons.push((b'F', Y));
        cfg.right_trigger_vk = 0x01;
        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::Y), vec![b'F']);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01]);
    }

    #[test]
    fn parse_vk_supports_extended_keys() {
        assert_eq!(parse_vk("SHIFT"), Some(0x10));
        assert_eq!(parse_vk("LSHIFT"), Some(0xA0));
        assert_eq!(parse_vk("RCTRL"), Some(0xA3));
        assert_eq!(parse_vk("F5"), Some(0x74));
        assert_eq!(parse_vk("NUM0"), Some(0x60));
        assert_eq!(parse_vk("0x45"), Some(0x45));
    }
}
