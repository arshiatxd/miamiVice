//! Full Mouse & Keyboard support for `MiamiVice` (`MIVC_CONTROLS=auto|mnk|pad`).
//!
//! - Raw Input (`WM_INPUT`) mouse look mapped smoothly to the right analog stick
//! - Mouse buttons: LMB = Right Trigger (Shoot/Gas), RMB = Left Trigger (Aim/Brake),
//!   MMB = Right Stick Click, XButton1 = LB, XButton2 = RB
//! - Scroll wheel (`WM_MOUSEWHEEL`) for weapon/radio cycling (`MIVC_WHEEL_SENS`, `MIVC_WHEEL_SCROLL_INVERT`)
//! - Natural PC action-game keybinds + customizable `controls.ini` beside `MiamiVice`
//! - Auto cursor capture on window click (when in `mnk` mode or no controller used),
//!   auto release on focus loss, `F10` menu open, or `Alt+Tab`
//! - While captured, the OS cursor is centre-locked (`ClipCursor` 1×1) so relative
//!   Raw Input look does not stall at the window edges (#1063)
//! - On the world map the mouse is let go and drives the map (`crate::mapmouse`:
//!   click = waypoint, drag = pan, wheel = zoom); it is taken back when the map closes

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, AtomicU64, Ordering};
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
        let v = mivc_core::env("MIVC_CONTROLS")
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
    if controls_mode() == ControlsMode::Pad {
        return false;
    }
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    MNK_LIVE_ENABLED.load(Ordering::Relaxed)
}

static RAW_DX: AtomicI32 = AtomicI32::new(0);
static RAW_DY: AtomicI32 = AtomicI32::new(0);
static WHEEL_ACCUM: AtomicI32 = AtomicI32::new(0);
static MOUSE_BUTTONS: AtomicU32 = AtomicU32::new(0);
static CAPTURED: AtomicBool = AtomicBool::new(false);
static REGISTERED: AtomicBool = AtomicBool::new(false);
static STORE_INIT: AtomicBool = AtomicBool::new(false);
static MNK_LIVE_ENABLED: AtomicBool = AtomicBool::new(true);
static REBIND_CAPTURING: AtomicBool = AtomicBool::new(false);
static REBIND_MOUSE_VK: AtomicU8 = AtomicU8::new(0);
static CONFIG_REV: AtomicU64 = AtomicU64::new(0);
static SENS_BITS: AtomicU32 = AtomicU32::new(0);
static INVERT_Y: AtomicBool = AtomicBool::new(false);
static WHEEL_INVERT: AtomicBool = AtomicBool::new(false);
/// `lmb_melee` / `MIVC_LMB_MELEE` (on by default): on foot and unarmed, the
/// left mouse button also presses B (unarmed melee punch). Needs the weapon read
/// (`crate::vehicle::is_unarmed`, build 1.0.2.1).
static LMB_MELEE: AtomicBool = AtomicBool::new(true);
/// `scroll_weapons` (on by default): the mouse wheel presses D-pad Left / Right.
static SCROLL_WEAPONS: AtomicBool = AtomicBool::new(true);
/// `ads_sensitivity` / `MIVC_ADS_SENS` (1.0 by default: no change): the look
/// sensitivity multiplier while aiming a weapon on foot (stick and direct camera).
static ADS_SENS_BITS: AtomicU32 = AtomicU32::new(0);
/// Aiming a weapon on foot now (set by `mnk_pad`).
static ARMED_AIMING: AtomicBool = AtomicBool::new(false);
/// `walk_scale` / `MIVC_WALK_SCALE`: the left stick's length while the walk key is held.
static WALK_SCALE_BITS: AtomicU32 = AtomicU32::new(0);
const DEFAULT_WALK_SCALE: f32 = 0.4;
/// Vehicle camera auto-center mode (`vehicle_auto_center` / `MIVC_VEHICLE_AUTO_CENTER`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum AutoCenterMode {
    /// Stock title behavior: auto-center vehicle camera normally.
    #[default]
    On = 0,
    /// Hold camera free for 1.5 s after mouse motion, then auto-center smoothly.
    Auto = 1,
    /// Never auto-center vehicle camera while in a vehicle.
    Off = 2,
}

impl AutoCenterMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Auto => "auto",
            Self::Off => "off",
        }
    }

    pub fn ini_value(self) -> &'static str {
        match self {
            Self::On => "1",
            Self::Auto => "auto",
            Self::Off => "0",
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Auto,
            2 => Self::Off,
            _ => Self::On,
        }
    }

    pub fn parse(v: &str) -> Option<Self> {
        match v.trim().to_ascii_lowercase().as_str() {
            "auto" | "delay" | "pc" => Some(Self::Auto),
            "0" | "off" | "false" | "no" => Some(Self::Off),
            "1" | "on" | "true" | "yes" => Some(Self::On),
            _ => None,
        }
    }
}

static VEHICLE_AUTO_CENTER_MODE: AtomicU8 = AtomicU8::new(AutoCenterMode::On as u8);
/// `keyboard_driving` / `MIVC_KEYBOARD_DRIVING` (off by default; `crate::vehicle`).
static KEYBOARD_DRIVING: AtomicBool = AtomicBool::new(false);
/// The capture was let go because the world map opened; taken back when it closes.
static MAP_RELEASED: AtomicBool = AtomicBool::new(false);
/// Capture handoff across the F1/F10/F2 overlay open/close lifecycle (matching
/// `MAP_RELEASED`): 0 = idle, 1 = hotkey released capture before the 8 ms poll
/// thread opened the overlay, 2 = overlay observed open (re-capture once closed).
const MENU_CAP_IDLE: u8 = 0;
const MENU_CAP_F10_PENDING: u8 = 1;
const MENU_CAP_OPEN: u8 = 2;
static MENU_CAPTURE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(MENU_CAP_IDLE);
/// True while the player holds `right_stick_mouse` (default RAlt) or has toggled
/// `minigame_mode` (default G) under `MIVC_MOUSE_CAMERA=direct` to steer the
/// 360-degree Right Stick with the mouse.
static RIGHT_STICK_MOUSE_ACTIVE: AtomicBool = AtomicBool::new(false);
/// `minigame_mode` toggle (default G): suspends vehicle driving overrides and
/// routes mouse motion to the persistent 360-degree Virtual Right Stick for
/// hotwiring, wire matching/stripping, lockpicking, and hacking.
static MINIGAME_MODE: AtomicBool = AtomicBool::new(false);
static MINIGAME_KEY_WAS_DOWN: AtomicBool = AtomicBool::new(false);
static LAST_DRIVER_SEAT: AtomicBool = AtomicBool::new(false);
static RADIO_HOLDING_WHEEL: AtomicBool = AtomicBool::new(false);
/// Cached map-open flag updated every 8 ms poll so high-rate `WM_INPUT` packets
/// avoid calling `mapmouse::is_map_active()` during live captured gameplay (with
/// a 50 ms staleness guard for hybrid `HOST_PAD_USED` sessions).
static MAP_OPEN_HINT: AtomicBool = AtomicBool::new(false);
static LAST_MAP_POLL_US: AtomicU64 = AtomicU64::new(0);
const MAP_HINT_MAX_AGE_US: u64 = 50_000;

pub fn right_stick_mouse_active() -> bool {
    RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed)
}

/// Whether Minigame / Precision Mode (`minigame_mode`, default G) is currently active.
pub fn minigame_mode_active() -> bool {
    MINIGAME_MODE.load(Ordering::Relaxed)
}

const MIN_SENS: f32 = 0.05;
const MAX_SENS: f32 = 10.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct ControlMeta {
    pub(crate) key: &'static str,
    pub(crate) aliases: &'static [&'static str],
    pub(crate) label: &'static str,
    pub(crate) about: &'static str,
    pub(crate) default_text: &'static str,
}

/// Ordered list of controls editable live in `F10 -> Controls`.
pub(crate) const CONTROLS: &[ControlMeta] = &[
    ControlMeta {
        key: "move_up",
        aliases: &["moveup"],
        label: "Move forward / Gas",
        about: "Move forward on foot, or accelerate in a vehicle.",
        default_text: "W",
    },
    ControlMeta {
        key: "move_down",
        aliases: &["movedown"],
        label: "Move backward / Brake",
        about: "Move backward on foot, or brake/reverse in a vehicle.",
        default_text: "S",
    },
    ControlMeta {
        key: "move_left",
        aliases: &["moveleft"],
        label: "Move left / Steer left",
        about: "Strafe left on foot, or steer left in a vehicle.",
        default_text: "A",
    },
    ControlMeta {
        key: "move_right",
        aliases: &["moveright"],
        label: "Move right / Steer right",
        about: "Strafe right on foot, or steer right in a vehicle.",
        default_text: "D",
    },
    ControlMeta {
        key: "sprint",
        aliases: &["a"],
        label: "Sprint / Handbrake (A)",
        about: "Xbox A: sprint on foot, handbrake in vehicles, confirm in menus.",
        default_text: "LShift",
    },
    ControlMeta {
        key: "jump",
        aliases: &["x"],
        label: "Jump / Climb (X)",
        about: "Xbox X: jump/climb on foot, switch weapon in vehicles.",
        default_text: "Space",
    },
    ControlMeta {
        key: "reload",
        aliases: &["b"],
        label: "Reload / Unarmed Melee (B)",
        about: "Xbox B: reload weapon or unarmed melee punch on foot, back in menus. In the weapon wheel R switches the wheel tab.",
        default_text: "R",
    },
    ControlMeta {
        key: "enter_vehicle",
        aliases: &["y"],
        label: "Enter / Mount / Hijack (Y)",
        about: "Xbox Y: enter, mount, hijack, or exit vehicles.",
        default_text: "F, E",
    },
    ControlMeta {
        key: "interact",
        aliases: &[],
        label: "Interact (D-pad Right)",
        about: "Context interact action (also drives D-pad Right).",
        default_text: "none",
    },
    ControlMeta {
        key: "weapon_wheel",
        aliases: &["lb"],
        label: "Weapon wheel (LB)",
        about: "Left bumper: hold to open the weapon/item wheel.",
        default_text: "Tab",
    },
    ControlMeta {
        key: "cover",
        aliases: &["rb"],
        label: "Cover / Car fire (RB)",
        about: "Right bumper: take cover on foot, fire weapon from vehicle.",
        default_text: "Q",
    },
    ControlMeta {
        key: "crouch",
        aliases: &["ls"],
        label: "Crouch / Horn (LS)",
        about: "Left stick click: crouch/stealth on foot, horn in vehicles.",
        default_text: "LCtrl",
    },
    ControlMeta {
        key: "look_behind",
        aliases: &["rs"],
        label: "Look behind (RS)",
        about: "Right stick click: look behind you (C / MMB).",
        default_text: "C, Mouse3",
    },
    ControlMeta {
        key: "focus",
        aliases: &[],
        label: "Focus / Special (LS+RS)",
        about: "Presses LS + RS together in one button (CapsLock, Mouse3, Mouse4, Mouse5, or any key).",
        default_text: "CapsLock",
    },
    ControlMeta {
        key: "menu",
        aliases: &["start"],
        label: "Pause / Menu (Start)",
        about: "Open the pause menu.",
        default_text: "Esc",
    },
    ControlMeta {
        key: "view",
        aliases: &["back", "select"],
        label: "Camera / View (Back)",
        about: "Cycle camera distance or view mode.",
        default_text: "V",
    },
    ControlMeta {
        key: "dpad_up",
        aliases: &["dpadup"],
        label: "D-pad Up (Phone)",
        about: "D-pad Up: phone / menu up.",
        default_text: "Up",
    },
    ControlMeta {
        key: "dpad_down",
        aliases: &["dpaddown"],
        label: "D-pad Down",
        about: "D-pad Down: character switch / menu down.",
        default_text: "Down",
    },
    ControlMeta {
        key: "dpad_left",
        aliases: &["dpadleft"],
        label: "D-pad Left",
        about: "D-pad Left: context action / menu left.",
        default_text: "Left",
    },
    ControlMeta {
        key: "dpad_right",
        aliases: &["dpadright"],
        label: "D-pad Right",
        about: "D-pad Right: interact / menu right.",
        default_text: "Right",
    },
    ControlMeta {
        key: "shoot_key",
        aliases: &["rt"],
        label: "Fire / Attack (RT)",
        about: "Right Trigger: fire weapon, melee attack, or vehicle throttle trigger.",
        default_text: "LMB",
    },
    ControlMeta {
        key: "aim_key",
        aliases: &["lt"],
        label: "Aim / Focus (LT)",
        about: "Left Trigger: aim weapon, focus prompt, or vehicle brake trigger.",
        default_text: "RMB",
    },
    ControlMeta {
        key: "handbrake",
        aliases: &[],
        label: "Driving handbrake (A)",
        about: "Vehicle handbrake when keyboard_driving=1 (yields to X in Cinematic Camera for Auto Drive).",
        default_text: "Space",
    },
    ControlMeta {
        key: "right_stick_mouse",
        aliases: &["rightstickmouse"],
        label: "Mouse -> Right stick (hold)",
        about: "Hold under MIVC_MOUSE_CAMERA=direct to steer the 360-degree Right Stick with mouse (position hold for minigames).",
        default_text: "RAlt",
    },
    ControlMeta {
        key: "minigame_mode",
        aliases: &["hotwire", "minigame"],
        label: "Minigame / Hotwire mode (toggle)",
        about: "Toggle precision minigame mode (hotwiring, wire stripping, lockpicking, hacking): mouse steers 360-degree Right Stick with hold, W/A/S/D stay on Left Stick, and LMB/RMB/Space/Q/E act as RT/LT/X/RB/Y even in vehicles.",
        default_text: "G",
    },
    ControlMeta {
        key: "right_stick_up",
        aliases: &["rs_up"],
        label: "Right stick up (minigames)",
        about: "Keyboard Right Stick Up (also shown on Right Stick prompts alongside mouse steering).",
        default_text: "I",
    },
    ControlMeta {
        key: "right_stick_down",
        aliases: &["rs_down"],
        label: "Right stick down (minigames)",
        about: "Keyboard Right Stick Down (also shown on Right Stick prompts alongside mouse steering).",
        default_text: "K",
    },
    ControlMeta {
        key: "right_stick_left",
        aliases: &["rs_left"],
        label: "Right stick left (minigames)",
        about: "Keyboard Right Stick Left (also shown on Right Stick prompts alongside mouse steering).",
        default_text: "J",
    },
    ControlMeta {
        key: "right_stick_right",
        aliases: &["rs_right"],
        label: "Right stick right (minigames)",
        about: "Keyboard Right Stick Right (also shown on Right Stick prompts alongside mouse steering).",
        default_text: "L",
    },
    ControlMeta {
        key: "walk",
        aliases: &[],
        label: "Walk (hold)",
        about: "Hold to walk slowly: the left stick is shortened to walk_scale (MIVC_WALK_SCALE, 0.4). Set to none to unbind.",
        default_text: "LAlt",
    },
    ControlMeta {
        key: "horn",
        aliases: &[],
        label: "Horn (in vehicle)",
        about: "Hold to sound the horn while driving (presses LS; needs keyboard_driving). Replaces that key's on-foot action in a vehicle. Set to none to unbind.",
        default_text: "E",
    },
    ControlMeta {
        key: "radio_wheel",
        aliases: &[],
        label: "Radio / vehicle menu (in vehicle)",
        about: "While driving (keyboard_driving): D-pad Left, which is radio on foot and the indicator / vehicle menu at the wheel. Replaces that key's on-foot action in a vehicle. Set to none to unbind.",
        default_text: "Q",
    },
    ControlMeta {
        key: "headlights",
        aliases: &[],
        label: "Headlights (in vehicle)",
        about: "While driving (keyboard_driving): toggles headlights (presses B; also duck if held). Replaces that key's on-foot action in a vehicle. Set to none to unbind.",
        default_text: "H",
    },
];

const MB_LEFT: u32 = 1 << 0;
const MB_RIGHT: u32 = 1 << 1;
const MB_MIDDLE: u32 = 1 << 2;
const MB_X1: u32 = 1 << 3;
const MB_X2: u32 = 1 << 4;

#[derive(Debug, PartialEq)]
struct Bindings {
    // Map of virtual key code -> button bit
    buttons: Vec<(u8, u32)>,
    /// Keys or side mouse buttons that press LS + RS simultaneously (Focus / Special).
    focus_vks: Vec<u8>,
    left_trigger_vk: u8,
    right_trigger_vk: u8,
    move_up: u8,
    move_down: u8,
    move_left: u8,
    move_right: u8,
    /// Vehicle handbrake key when `keyboard_driving = 1` (default Space -> Xbox A,
    /// yielding back to Xbox X in Cinematic Camera so holding Space enables Auto Drive).
    handbrake_vk: u8,
    /// Modifier held under `MIVC_MOUSE_CAMERA=direct` to steer the analog Right Stick
    /// with the mouse (carjacking, lockpicking, fishing; default RAlt).
    right_stick_mouse_vk: u8,
    /// Toggle for Minigame / Hotwire Precision Mode (default G when unclaimed).
    minigame_vks: Vec<u8>,
    /// Keyboard Right Stick directions (default I/K/J/L), shown on Right Stick prompts.
    right_stick_up: u8,
    right_stick_down: u8,
    right_stick_left: u8,
    right_stick_right: u8,
    /// Held: walk (the left stick shortened to `walk_scale`). None unless
    /// `walk` in controls.ini or `MIVC_WALK_KEY` names keys.
    walk_vks: Vec<u8>,
    /// Held while driving (`keyboard_driving`): sounds the horn (presses LS). None by default.
    horn_vks: Vec<u8>,
    /// Held while driving: radio / vehicle menu (presses D-pad Left). None by default.
    radio_vks: Vec<u8>,
    /// Held while driving: headlights (presses B). None by default.
    headlights_vks: Vec<u8>,
    /// While the weapon wheel is open: switch its tab (RB with the held LB). R and Mouse3 by default.
    wheel_tab_vks: Vec<u8>,
    /// In a shop or garage menu: previous tab (LB), next tab (RB), exit (B). Q, E and Esc by default.
    shop_prev_vks: Vec<u8>,
    shop_next_vks: Vec<u8>,
    shop_exit_vks: Vec<u8>,
}

fn parse_vk(name: &str) -> Option<u8> {
    let raw_upper = name.trim().to_ascii_uppercase();
    let s = raw_upper
        .strip_prefix("TAP:")
        .or_else(|| raw_upper.strip_prefix("HOLD:"))
        .unwrap_or(&raw_upper)
        .trim()
        .to_owned();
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
        "MOUSE1" | "LMB" | "LEFTMOUSE" | "MOUSELEFT" => Some(0x01),
        "MOUSE2" | "RMB" | "RIGHTMOUSE" | "MOUSERIGHT" => Some(0x02),
        "MOUSE3" | "MMB" | "MOUSEMIDDLE" => Some(0x04),
        "MOUSE4" | "XBUTTON1" | "MOUSEX1" => Some(0x05),
        "MOUSE5" | "XBUTTON2" | "MOUSEX2" => Some(0x06),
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

fn vk_name(vk: u8) -> String {
    if vk.is_ascii_uppercase() || vk.is_ascii_digit() {
        return (vk as char).to_string();
    }
    match vk {
        0x01 => "Mouse1".to_owned(),
        0x02 => "Mouse2".to_owned(),
        0x04 => "Mouse3".to_owned(),
        0x05 => "Mouse4".to_owned(),
        0x06 => "Mouse5".to_owned(),
        0x20 => "Space".to_owned(),
        0x10 => "Shift".to_owned(),
        0xA0 => "LShift".to_owned(),
        0xA1 => "RShift".to_owned(),
        0x11 => "Ctrl".to_owned(),
        0xA2 => "LCtrl".to_owned(),
        0xA3 => "RCtrl".to_owned(),
        0x12 => "Alt".to_owned(),
        0xA4 => "LAlt".to_owned(),
        0xA5 => "RAlt".to_owned(),
        0x09 => "Tab".to_owned(),
        0x0D => "Enter".to_owned(),
        0x1B => "Esc".to_owned(),
        0x08 => "Backspace".to_owned(),
        0x26 => "Up".to_owned(),
        0x28 => "Down".to_owned(),
        0x25 => "Left".to_owned(),
        0x27 => "Right".to_owned(),
        0x14 => "CapsLock".to_owned(),
        0x2D => "Insert".to_owned(),
        0x2E => "Delete".to_owned(),
        0x24 => "Home".to_owned(),
        0x23 => "End".to_owned(),
        0x21 => "PageUp".to_owned(),
        0x22 => "PageDown".to_owned(),
        0x70..=0x7B => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Num{}", vk - 0x60),
        0xBD => "Minus".to_owned(),
        0xBB => "Equals".to_owned(),
        0xBC => "Comma".to_owned(),
        0xBE => "Period".to_owned(),
        0xBF => "Slash".to_owned(),
        0xBA => "Semicolon".to_owned(),
        0xDB => "LBracket".to_owned(),
        0xDD => "RBracket".to_owned(),
        0xDC => "Backslash".to_owned(),
        0xC0 => "Grave".to_owned(),
        0xDE => "Quote".to_owned(),
        other => format!("0x{other:02X}"),
    }
}

fn normalize_rebind_vk(vk: u8) -> u8 {
    match vk {
        0xA0 | 0xA1 => 0x10, // LShift / RShift -> Shift
        0xA2 | 0xA3 => 0x11, // LCtrl / RCtrl -> Ctrl
        0xA4 | 0xA5 => 0x12, // LAlt / RAlt -> Alt
        other => other,
    }
}

// --- INI Section Parser ---
/// Parses `controls.ini`, letting canonical `[Controls]` or sectionless entries
/// override descriptive subsections (`[OnFoot]`, `[InVehicle]`, etc.) while skipping
/// `[ControllerRemap]`.
fn parse_ini_text(text: &str) -> HashMap<String, String> {
    let mut custom = HashMap::new();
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
        if section == "controllerremap" {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key = k.trim().trim_start_matches('\u{FEFF}').to_ascii_lowercase();
            let val = v.trim().to_owned();
            if !key.is_empty() && !val.is_empty() {
                if section.is_empty() || section == "controls" {
                    custom.insert(key, val);
                } else {
                    custom.entry(key).or_insert(val);
                }
            }
        }
    }
    custom
}

/// The text of the `controls.ini` at `path`, or none when it cannot be read:
/// UTF-16 by its byte order mark (LE or BE), else UTF-8 with any byte that
/// is not (a code page's accented letter in a comment) replaced. The keys
/// and values are ASCII, so no binding is lost to the encoding.
fn read_controls(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|bytes| decode_controls(&bytes))
}

/// A `controls.ini`'s bytes as text, as [`read_controls`] decodes them.
pub(crate) fn decode_controls(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], word: fn([u8; 2]) -> u16| {
        let words = rest.chunks_exact(2).map(|c| word([c[0], c[1]]));
        char::decode_utf16(words)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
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

struct LiveStore {
    path: PathBuf,
    raw_text: String,
    entries: HashMap<String, String>,
    bindings: Arc<Bindings>,
    sens: f32,
    invert_y: bool,
    wheel_invert: bool,
    vehicle_auto_center: AutoCenterMode,
    keyboard_driving: bool,
    enabled: bool,
    profile: Profile,
}

fn default_controls_save_path() -> PathBuf {
    if let Ok(explicit) = mivc_core::env("MIVC_CONTROLS_INI") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            if bin
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("bin"))
                && let Some(root) = bin.parent()
            {
                return root.join("controls.ini");
            }
            return bin.join("controls.ini");
        }
    }
    PathBuf::from("controls.ini")
}

/// The walk keys: `walk` in controls.ini, else `MIVC_WALK_KEY`, else LAlt (`0xA4`).
fn walk_keys(custom: &HashMap<String, String>) -> Vec<u8> {
    let raw = custom
        .get("walk")
        .cloned()
        .or_else(|| mivc_core::env("MIVC_WALK_KEY").ok());
    let Some(raw) = raw else {
        return vec![0xA4];
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("unbound")
    {
        return Vec::new();
    }
    let mut out = Vec::new();
    for part in trimmed.split(',') {
        if let Some(vk) = parse_vk(part.trim())
            && !out.contains(&vk)
        {
            out.push(vk);
        }
    }
    out
}

fn build_bindings(custom: &HashMap<String, String>) -> Bindings {
    let keys_for = |names: &[&str], defaults: &[u8]| -> Vec<u8> {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return Vec::new();
                }
                let parsed: Vec<u8> = trimmed
                    .split(',')
                    .filter_map(|part| parse_vk(part.trim()))
                    .collect();
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
        defaults.to_vec()
    };

    // Supports both MiamiVice controls.ini names (sprint, jump, enter_vehicle, ...)
    // and Darner bindings.ini names (A, X, Y, B, LB, RB, LS, RS, Menu, View, DpadUp, MoveUp, ...),
    // including comma-separated multi-key binds (e.g. `A = Shift, Enter`).
    let mut buttons: Vec<(u8, u32)> = Vec::new();
    let mut push_bind = |names: &[&str], defaults: &[u8], bit: u32| {
        for vk in keys_for(names, defaults) {
            buttons.push((vk, bit));
        }
    };
    push_bind(&["menu", "start"], &[0x1B, b'P'], MENU);
    if custom.contains_key("pause") || (!custom.contains_key("menu") && !custom.contains_key("start")) {
        push_bind(&["pause"], &[b'P'], MENU);
    }
    push_bind(&["view", "back", "select"], &[b'V'], VIEW);
    // The map is the pad's View button.
    push_bind(&["map"], &[b'M'], VIEW);
    push_bind(&["a", "sprint"], &[0xA0], A);
    push_bind(&["confirm"], &[0x0D], A);
    push_bind(&["x", "jump"], &[0x20], X);
    push_bind(&["b", "reload", "melee"], &[b'R'], B);
    push_bind(&["cancel"], &[0x08], B);
    push_bind(&["y", "enter_vehicle"], &[b'F', b'E'], Y);
    // E / F already press Y, which interacts and enters vehicles in this game.
    push_bind(&["interact"], &[], RIGHT);
    push_bind(&["lb", "weapon_wheel"], &[0x09], LEFT_SHOULDER);
    push_bind(&["rb", "cover"], &[b'Q'], RIGHT_SHOULDER);
    push_bind(&["ls", "crouch"], &[0xA2], LEFT_STICK);
    push_bind(&["rs", "look_behind"], &[b'C', 0x04], RIGHT_STICK);
    push_bind(&["dpadup", "dpad_up"], &[0x26], UP);
    push_bind(&["dpaddown", "dpad_down"], &[0x28], DOWN);
    push_bind(&["dpadleft", "dpad_left"], &[0x25], LEFT);
    push_bind(&["dpadright", "dpad_right"], &[0x27], RIGHT);

    let single_key = |names: &[&str], default: u8| -> u8 {
        for &name in names {
            if let Some(raw) = custom.get(name) {
                let trimmed = raw.trim();
                if trimmed.eq_ignore_ascii_case("none")
                    || trimmed.eq_ignore_ascii_case("unbound")
                {
                    return 0;
                }
                if let Some(vk) = trimmed.split(',').find_map(|part| parse_vk(part.trim())) {
                    return vk;
                }
            }
        }
        default
    };

    let optional_keys = |names: &[&str], defaults: &[u8]| -> Vec<u8> {
        keys_for(names, defaults).into_iter().filter(|&vk| vk != 0).collect()
    };

    let focus_vks = keys_for(&["focus"], &[0x14]);
    let left_trigger_vk = single_key(&["lt", "aim_key"], 0x02);
    let right_trigger_vk = single_key(&["rt", "shoot_key"], 0x01);
    let move_up = single_key(&["moveup", "move_up"], b'W');
    let move_down = single_key(&["movedown", "move_down"], b'S');
    let move_left = single_key(&["moveleft", "move_left"], b'A');
    let move_right = single_key(&["moveright", "move_right"], b'D');
    let handbrake_vk = single_key(&["handbrake"], 0x20);
    let right_stick_mouse_vk = single_key(&["rightstickmouse", "right_stick_mouse"], 0xA5);
    let walk_vks = walk_keys(custom);
    let horn_vks = optional_keys(&["horn"], &[b'E']);
    let radio_vks = optional_keys(&["radio_wheel"], &[b'Q']);
    let headlights_vks = optional_keys(&["headlights"], &[b'H']);
    let wheel_tab_vks = optional_keys(&["wheel_tab"], &[b'R', 0x04]);
    let shop_prev_vks = optional_keys(&["shop_prev"], &[b'Q']);
    let shop_next_vks = optional_keys(&["shop_next"], &[b'E']);
    let shop_exit_vks = optional_keys(&["shop_exit"], &[0x1B]);

    let is_non_rs_claimed = |vk: u8| -> bool {
        buttons.iter().any(|&(k, _)| k == vk)
            || focus_vks.contains(&vk)
            || walk_vks.contains(&vk)
            || vk == left_trigger_vk
            || vk == right_trigger_vk
            || vk == handbrake_vk
            || vk == right_stick_mouse_vk
            || vk == move_up
            || vk == move_down
            || vk == move_left
            || vk == move_right
            || horn_vks.contains(&vk)
            || radio_vks.contains(&vk)
            || headlights_vks.contains(&vk)
            || wheel_tab_vks.contains(&vk)
            || shop_prev_vks.contains(&vk)
            || shop_next_vks.contains(&vk)
            || shop_exit_vks.contains(&vk)
    };

    let rs_dir = |names: &[&str], default: u8| -> u8 {
        if names.iter().any(|k| custom.contains_key(*k)) {
            single_key(names, default)
        } else if !is_non_rs_claimed(default) {
            default
        } else {
            0
        }
    };
    let right_stick_up = rs_dir(&["right_stick_up", "rs_up"], b'I');
    let right_stick_down = rs_dir(&["right_stick_down", "rs_down"], b'K');
    let right_stick_left = rs_dir(&["right_stick_left", "rs_left"], b'J');
    let right_stick_right = rs_dir(&["right_stick_right", "rs_right"], b'L');

    let is_primary_claimed = |vk: u8| -> bool {
        is_non_rs_claimed(vk)
            || vk == right_stick_up
            || vk == right_stick_down
            || vk == right_stick_left
            || vk == right_stick_right
    };

    let minigame_explicit = ["minigame_mode", "hotwire", "minigame"]
        .iter()
        .any(|k| custom.contains_key(*k));
    let minigame_vks = if minigame_explicit {
        optional_keys(&["minigame_mode", "hotwire", "minigame"], &[])
    } else if !is_primary_claimed(b'G') {
        vec![b'G']
    } else {
        Vec::new()
    };

    let extra_dpad: Vec<(u8, u32)> = [(b'1', UP), (b'2', DOWN), (b'3', LEFT), (b'4', RIGHT)]
        .into_iter()
        .filter(|&(vk, _)| !is_primary_claimed(vk) && !minigame_vks.contains(&vk))
        .collect();
    buttons.extend(extra_dpad);

    Bindings {
        buttons,
        focus_vks,
        left_trigger_vk,
        right_trigger_vk,
        move_up,
        move_down,
        move_left,
        move_right,
        handbrake_vk,
        right_stick_mouse_vk,
        minigame_vks,
        right_stick_up,
        right_stick_down,
        right_stick_left,
        right_stick_right,
        walk_vks,
        horn_vks,
        radio_vks,
        headlights_vks,
        wheel_tab_vks,
        shop_prev_vks,
        shop_next_vks,
        shop_exit_vks,
    }
}

/// Updates `key = value` inside an INI text in place while preserving comments,
/// sections, and unrelated lines. Removes duplicate `aliases` so old alias keys
/// cannot shadow a newly edited value.
fn upsert_ini_key(text: &str, key: &str, aliases: &[&str], value: &str) -> String {
    let matches_target = |k: &str| -> bool {
        k.eq_ignore_ascii_case(key) || aliases.iter().any(|a| k.eq_ignore_ascii_case(a))
    };
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out_lines: Vec<String> = Vec::new();
    let mut replaced = false;
    for raw_line in text.trim_start_matches('\u{FEFF}').lines() {
        let trimmed = raw_line.trim();
        let code = trimmed.split([';', '#']).next().unwrap_or("").trim();
        if !code.is_empty()
            && !code.starts_with('[')
            && let Some((lhs, _)) = code.split_once('=')
            && matches_target(lhs.trim())
        {
            if !replaced {
                out_lines.push(format!("{key} = {value}"));
                replaced = true;
            }
            continue;
        }
        out_lines.push(raw_line.to_owned());
    }
    if !replaced {
        if out_lines.is_empty() {
            out_lines.push("# Mouse & Keyboard controls for MiamiVice (editable live via F10 -> Controls)".to_owned());
        }
        out_lines.push(format!("{key} = {value}"));
    }
    let mut joined = out_lines.join(eol);
    joined.push_str(eol);
    joined
}

fn save_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("ini.new");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

fn sync_atomics(s: &LiveStore) {
    SENS_BITS.store(s.sens.to_bits(), Ordering::Relaxed);
    INVERT_Y.store(s.invert_y, Ordering::Relaxed);
    WHEEL_INVERT.store(s.wheel_invert, Ordering::Relaxed);
    VEHICLE_AUTO_CENTER_MODE.store(s.vehicle_auto_center as u8, Ordering::Relaxed);
    crate::vehicle::set_auto_center_mode(s.vehicle_auto_center);
    KEYBOARD_DRIVING.store(s.keyboard_driving, Ordering::Relaxed);
    MNK_LIVE_ENABLED.store(s.enabled, Ordering::Relaxed);
    CONFIG_REV.fetch_add(1, Ordering::Release);
    STORE_INIT.store(true, Ordering::Release);
}

fn store() -> &'static Mutex<LiveStore> {
    static STORE: OnceLock<Mutex<LiveStore>> = OnceLock::new();
    STORE.get_or_init(|| {
        let mut sens = mivc_core::env("MIVC_MOUSE_SENS")
            .or_else(|_| std::env::var("DARNER_MOUSE_SENS"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite() && *v > 0.05)
            .unwrap_or(1.0);
        let mut invert_y = mivc_core::env("MIVC_MOUSE_INVERT_Y")
            .or_else(|_| std::env::var("DARNER_MOUSE_INVERT_Y"))
            .is_ok_and(|v| v.trim() == "1");
        let mut wheel_inv = mivc_core::env("MIVC_WHEEL_SCROLL_INVERT")
            .or_else(|_| std::env::var("DARNER_WHEEL_SCROLL_INVERT"))
            .is_ok_and(|v| v.trim() == "1");
        let mut auto_center = mivc_core::env("MIVC_VEHICLE_AUTO_CENTER")
            .or_else(|_| std::env::var("DARNER_VEHICLE_AUTO_CENTER"))
            .ok()
            .and_then(|v| AutoCenterMode::parse(&v))
            .unwrap_or(AutoCenterMode::On);
        let mut keyboard_driving =
            mivc_core::env("MIVC_KEYBOARD_DRIVING").is_ok_and(|v| v.trim() == "1");
        let mut enabled = controls_mode() != ControlsMode::Pad;

        let mut custom: HashMap<String, String> = HashMap::new();
        let mut raw_text = String::new();
        let mut loaded_path: Option<PathBuf> = None;
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Ok(explicit) = mivc_core::env("MIVC_CONTROLS_INI") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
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
        let mut tried: Vec<String> = Vec::new();
        for path in &candidates {
            tried.push(path.display().to_string());
            if let Some(text) = read_controls(path) {
                custom = parse_ini_text(&text);
                raw_text = text;
                loaded_path = Some(path.clone());
                tracing::info!(
                    path = %path.display(),
                    entries = custom.len(),
                    "loaded custom controls.ini"
                );
                break;
            }
        }
        if custom.is_empty() {
            tracing::warn!(
                searched = %tried.join("; "),
                "no controls.ini found (default keybinds in use). To customise keys, copy controls.example.ini to controls.ini in your MiamiVice folder (next to options.ini), or set MIVC_CONTROLS_INI to its full path"
            );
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
            invert_y = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("wheel_invert") {
            wheel_inv = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }
        if let Some(v) = custom.get("vehicle_auto_center")
            && let Some(mode) = AutoCenterMode::parse(v)
        {
            auto_center = mode;
        }
        if controls_mode() == ControlsMode::Auto
            && let Some(v) = custom.get("enabled")
        {
            enabled = !(v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"));
        }
        if let Some(v) = custom.get("keyboard_driving") {
            keyboard_driving = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        }

        let on_off = |v: &str| v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on");
        let env_f32 = |name: &str| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        };
        // On by default: on foot and unarmed, the left mouse button punches.
        let lmb_melee = custom
            .get("lmb_melee")
            .map(|v| on_off(v))
            .or_else(|| mivc_core::env("MIVC_LMB_MELEE").ok().map(|v| on_off(v.trim())))
            .unwrap_or(true);
        let scroll_weapons = custom.get("scroll_weapons").map(|v| on_off(v)).unwrap_or(true);
        let ads_sens = custom
            .get("ads_sensitivity")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("MIVC_ADS_SENS"))
            .unwrap_or(1.0)
            .clamp(0.1, 2.0);
        let walk_scale = custom
            .get("walk_scale")
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .or_else(|| env_f32("MIVC_WALK_SCALE"))
            .unwrap_or(DEFAULT_WALK_SCALE)
            .clamp(0.1, 0.95);
        LMB_MELEE.store(lmb_melee, Ordering::Relaxed);
        SCROLL_WEAPONS.store(scroll_weapons, Ordering::Relaxed);
        ADS_SENS_BITS.store(ads_sens.to_bits(), Ordering::Relaxed);
        WALK_SCALE_BITS.store(walk_scale.to_bits(), Ordering::Relaxed);

        let bindings = Arc::new(build_bindings(&custom));
        let profile = infer_profile(&custom);
        if lmb_melee || ads_sens != 1.0 || !bindings.walk_vks.is_empty() {
            tracing::info!(
                lmb_melee,
                ads_sensitivity = ads_sens,
                walk_keys = ?bindings.walk_vks.iter().map(|&vk| vk_name(vk)).collect::<Vec<_>>(),
                walk_scale,
                "mouse & keyboard extras on"
            );
        }
        tracing::info!(
            sensitivity = sens,
            invert_y,
            wheel_invert = wheel_inv,
            binds = bindings.buttons.len(),
            profile = profile.as_str(),
            "mouse & keyboard config ready"
        );

        let live = LiveStore {
            path: loaded_path.unwrap_or_else(default_controls_save_path),
            raw_text,
            entries: custom,
            bindings,
            sens,
            invert_y,
            wheel_invert: wheel_inv,
            vehicle_auto_center: auto_center,
            keyboard_driving,
            enabled,
            profile,
        };
        sync_atomics(&live);
        Mutex::new(live)
    })
}

/// Returns the active bindings snapshot (cached per thread via `CONFIG_REV` so
/// the 8 ms poll never contends on `store()` unless settings were edited).
fn load_config() -> Arc<Bindings> {
    if !STORE_INIT.load(Ordering::Acquire) {
        let _ = store();
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(u64, Arc<Bindings>)>> = const { std::cell::RefCell::new(None) };
    }
    let rev = CONFIG_REV.load(Ordering::Acquire);
    CACHE.with(|cell| {
        if let Some((cached_rev, ref b)) = *cell.borrow()
            && cached_rev == rev
        {
            return Arc::clone(b);
        }
        let guard = store().lock().unwrap_or_else(|e| e.into_inner());
        let b = Arc::clone(&guard.bindings);
        let cur_rev = CONFIG_REV.load(Ordering::Acquire);
        drop(guard);
        *cell.borrow_mut() = Some((cur_rev, Arc::clone(&b)));
        b
    })
}

fn mutate_and_save(f: impl FnOnce(&mut LiveStore)) -> Result<PathBuf, String> {
    let (path, text) = {
        let mut guard = store().lock().unwrap_or_else(|e| e.into_inner());
        f(&mut guard);
        guard.bindings = Arc::new(build_bindings(&guard.entries));
        sync_atomics(&guard);
        (guard.path.clone(), guard.raw_text.clone())
    };
    save_atomic(&path, &text)
        .map(|()| path)
        .map_err(|e| e.to_string())
}

pub(crate) fn controls_path() -> PathBuf {
    store().lock().unwrap_or_else(|e| e.into_inner()).path.clone()
}

pub(crate) fn set_capturing_rebind(capturing: bool) {
    REBIND_CAPTURING.store(capturing, Ordering::Relaxed);
    REBIND_MOUSE_VK.store(0, Ordering::Relaxed);
}

pub(crate) fn take_rebind_mouse_vk() -> Option<u8> {
    match REBIND_MOUSE_VK.swap(0, Ordering::Relaxed) {
        0 => None,
        vk => Some(vk),
    }
}

pub(crate) fn live_enabled() -> bool {
    mnk_enabled()
}

pub(crate) fn set_live_enabled(on: bool) -> Result<PathBuf, String> {
    if controls_mode() == ControlsMode::Pad {
        return Err("fixed by MIVC_CONTROLS=pad".to_owned());
    }
    mutate_and_save(|s| {
        s.enabled = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("enabled".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "enabled", &[], val);
    })
}

pub(crate) fn set_sensitivity(sens: f32) -> Result<PathBuf, String> {
    let clamped = sens.clamp(MIN_SENS, MAX_SENS);
    mutate_and_save(|s| {
        s.sens = clamped;
        let val = format!("{clamped:.2}");
        s.entries.insert("sensitivity".to_owned(), val.clone());
        s.entries.remove("mouse_sensitivity");
        s.raw_text = upsert_ini_key(&s.raw_text, "sensitivity", &["mouse_sensitivity"], &val);
    })
}

pub(crate) fn adjust_sensitivity(factor: f32) -> f32 {
    let cur = look_sensitivity();
    let next = (cur * factor).clamp(MIN_SENS, MAX_SENS);
    let _ = set_sensitivity(next);
    next
}

pub(crate) fn set_invert_y(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.invert_y = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("invert_y".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "invert_y", &[], val);
    })
}

pub(crate) fn wheel_invert() -> bool {
    let _ = load_config();
    WHEEL_INVERT.load(Ordering::Relaxed)
}

pub(crate) fn set_wheel_invert(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.wheel_invert = on;
        let val = if on { "1" } else { "0" };
        s.entries.insert("wheel_invert".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "wheel_invert", &[], val);
    })
}

pub(crate) fn set_vehicle_auto_center_mode(mode: AutoCenterMode) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.vehicle_auto_center = mode;
        let val = mode.ini_value();
        s.entries
            .insert("vehicle_auto_center".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "vehicle_auto_center", &[], val);
    })
}

/// Saves whether W/S should drive the vehicle throttle and brake. The hook
/// reads this preference at title startup, so the setting takes effect after a restart.
pub(crate) fn set_keyboard_driving(on: bool) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.keyboard_driving = on;
        let val = if on { "1" } else { "0" };
        s.entries
            .insert("keyboard_driving".to_owned(), val.to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, "keyboard_driving", &[], val);
    })
}

pub(crate) fn format_binding(control_key: &str) -> String {
    let guard = store().lock().unwrap_or_else(|e| e.into_inner());
    let Some(meta) = CONTROLS.iter().find(|m| m.key == control_key) else {
        return "(unknown)".to_owned();
    };
    let lookup = std::iter::once(meta.key)
        .chain(meta.aliases.iter().copied())
        .find_map(|k| guard.entries.get(k));
    match lookup {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("unbound") {
                "(unbound)".to_owned()
            } else {
                let names: Vec<String> = trimmed
                    .split(',')
                    .filter_map(|p| parse_vk(p.trim()).map(vk_name))
                    .collect();
                if names.is_empty() {
                    meta.default_text.to_owned()
                } else {
                    names.join(", ")
                }
            }
        }
        None if meta.key == "walk" => {
            let names: Vec<String> = guard.bindings.walk_vks.iter().map(|&vk| vk_name(vk)).collect();
            if names.is_empty() { "(unbound)".to_owned() } else { names.join(", ") }
        }
        None if meta.key == "minigame_mode" => {
            let names: Vec<String> = guard.bindings.minigame_vks.iter().map(|&vk| vk_name(vk)).collect();
            if names.is_empty() { "(unbound)".to_owned() } else { names.join(", ") }
        }
        None if meta.key == "right_stick_up" => {
            let vk = guard.bindings.right_stick_up;
            if vk == 0 { "(unbound)".to_owned() } else { vk_name(vk) }
        }
        None if meta.key == "right_stick_down" => {
            let vk = guard.bindings.right_stick_down;
            if vk == 0 { "(unbound)".to_owned() } else { vk_name(vk) }
        }
        None if meta.key == "right_stick_left" => {
            let vk = guard.bindings.right_stick_left;
            if vk == 0 { "(unbound)".to_owned() } else { vk_name(vk) }
        }
        None if meta.key == "right_stick_right" => {
            let vk = guard.bindings.right_stick_right;
            if vk == 0 { "(unbound)".to_owned() } else { vk_name(vk) }
        }
        None if meta.default_text == "none" => "(unbound)".to_owned(),
        None => meta.default_text.to_owned(),
    }
}

pub(crate) fn rebind_control(control_key: &str, raw_vk: u8) -> Result<(String, PathBuf), String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    let vk = normalize_rebind_vk(raw_vk);
    let name = vk_name(vk);
    let path = mutate_and_save(|s| {
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), name.clone());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, &name);
        mark_custom(s);
    })?;
    Ok((name, path))
}

pub(crate) fn clear_control(control_key: &str) -> Result<PathBuf, String> {
    let meta = CONTROLS
        .iter()
        .find(|m| m.key == control_key)
        .ok_or_else(|| format!("unknown control: {control_key}"))?;
    mutate_and_save(|s| {
        for &alias in meta.aliases {
            s.entries.remove(alias);
        }
        s.entries.insert(meta.key.to_owned(), "none".to_owned());
        s.raw_text = upsert_ini_key(&s.raw_text, meta.key, meta.aliases, "none");
        mark_custom(s);
    })
}

/// A set of key & mouse bindings the F10 Controls tab can switch between.
///
/// `Modern` is the built-in layout (a file without binding keys); `Classic` is the
/// classic PC action-game layout (`CLASSIC_PRESET`); `Custom` is whatever the file
/// says, and is what any single rebind, clear or hand-edit turns the profile into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    Modern,
    Classic,
    Custom,
}

impl Profile {
    pub(crate) const ALL: [Profile; 3] = [Profile::Modern, Profile::Classic, Profile::Custom];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Profile::Modern => "modern",
            Profile::Classic => "classic",
            Profile::Custom => "custom",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Profile::Modern => "Modern PC (default)",
            Profile::Classic => "Classic PC",
            Profile::Custom => "Custom",
        }
    }

    fn parse(text: &str) -> Option<Profile> {
        match text.trim().to_ascii_lowercase().as_str() {
            "modern" | "default" => Some(Profile::Modern),
            "classic" => Some(Profile::Classic),
            "custom" => Some(Profile::Custom),
            _ => None,
        }
    }

    /// The `controls.ini` entries the profile sets (every binding key it does
    /// not list is unbound from the file, i.e. at the built-in default).
    fn preset(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Profile::Classic => CLASSIC_PRESET,
            Profile::Modern | Profile::Custom => &[],
        }
    }
}

/// The Classic PC layout, mapped onto the title's Default pad scheme.
///
/// `controls.ini` names follow the pad buttons (`sprint` is Xbox A, ...).
/// Under the title's Default pad scheme those buttons perform different actions
/// (A jumps, L3 sprints, B crouches, X is melee, Y interacts). This table binds
/// traditional PC keys to the ini names that emit the matching pad button.
const CLASSIC_PRESET: &[(&str, &str)] = &[
    ("move_up", "W"),
    ("move_down", "S"),
    ("move_left", "A"),
    ("move_right", "D"),
    ("walk", "G"),
    // Space -> A (jump / climb; handbrake in a vehicle): the ini's `sprint`.
    ("sprint", "SPACE"),
    // The ini's `jump` is X, which is melee in this game: Mouse3 / B.
    ("jump", "MOUSE3, B"),
    // Shift -> L3 (run). Not `sprint` (that is A).
    ("crouch", "SHIFT"),
    // Ctrl -> B (crouch / rest; headlights in a vehicle, superseded by headlights=H).
    ("reload", "CTRL"),
    // F / E -> Y (interact on foot, enter / exit vehicle).
    ("enter_vehicle", "F, E"),
    ("interact", "none"),
    ("weapon_wheel", "TAB"),
    ("cover", "Q"),
    ("look_behind", "C"),
    ("focus", "CAPSLOCK"),
    ("confirm", "ENTER"),
    ("cancel", "BACKSPACE"),
    ("view", "V, M"),
    ("menu", "ESC"),
    ("pause", "P"),
    ("map", "none"),
    ("dpad_up", "UP, T"),
    ("dpad_down", "DOWN"),
    ("dpad_left", "LEFT"),
    ("dpad_right", "RIGHT"),
    ("aim_key", "Z"),
    ("shoot_key", "X"),
    ("handbrake", "SPACE"),
    ("right_stick_mouse", "ALT"),
    ("horn", "G"),
    // Q in a vehicle -> D-pad Left (radio on foot; indicator / vehicle menu at the wheel).
    ("radio_wheel", "Q"),
    ("headlights", "H"),
];

/// Every `controls.ini` key (and alias) that binds a key or mouse button.
fn binding_key_names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = Vec::new();
    for m in CONTROLS {
        names.push(m.key);
        names.extend(m.aliases.iter().copied());
    }
    names.extend([
        "melee",
        "confirm",
        "cancel",
        "pause",
        "map",
        "wheel_tab",
        "shop_prev",
        "shop_next",
        "shop_exit",
        "hotwire",
        "minigame",
        "rs_up",
        "rs_down",
        "rs_left",
        "rs_right",
    ]);
    names
}

/// `text` without the lines that set any of `names` (comments and the rest stay).
fn remove_ini_keys(text: &str, names: &[&str]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let kept: Vec<&str> = text
        .trim_start_matches('\u{FEFF}')
        .lines()
        .filter(|raw_line| {
            let code = raw_line.split([';', '#']).next().unwrap_or("").trim();
            if code.is_empty() || code.starts_with('[') {
                return true;
            }
            match code.split_once('=') {
                Some((lhs, _)) => !names.iter().any(|n| lhs.trim().eq_ignore_ascii_case(n)),
                None => true,
            }
        })
        .collect();
    let mut joined = kept.join(eol);
    if !joined.is_empty() {
        joined.push_str(eol);
    }
    joined
}

/// The profile a file's entries stand for. `profile = ...` is believed only
/// while the bindings still match it; a file without the key (every file
/// from before profiles) is the Modern PC default when it binds nothing,
/// Classic PC when it holds exactly that layout, and Custom otherwise.
fn infer_profile(entries: &HashMap<String, String>) -> Profile {
    let effective = build_bindings(entries);
    let matches = |p: Profile| {
        let preset: HashMap<String, String> = p
            .preset()
            .iter()
            .map(|&(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        build_bindings(&preset) == effective
    };
    match entries.get("profile").and_then(|v| Profile::parse(v)) {
        Some(Profile::Custom) => Profile::Custom,
        Some(p) => {
            if matches(p) {
                p
            } else {
                Profile::Custom
            }
        }
        None => [Profile::Modern, Profile::Classic]
            .into_iter()
            .find(|&p| matches(p))
            .unwrap_or(Profile::Custom),
    }
}

fn set_profile_entry(s: &mut LiveStore, p: Profile) {
    s.profile = p;
    s.entries.insert("profile".to_owned(), p.as_str().to_owned());
    s.raw_text = upsert_ini_key(&s.raw_text, "profile", &[], p.as_str());
}

/// Any edit of a single binding makes the profile Custom.
fn mark_custom(s: &mut LiveStore) {
    set_profile_entry(s, Profile::Custom);
}

/// Makes `p` the active profile in the file's text and entries: a preset
/// replaces every binding (options such as sensitivity stay), Custom only
/// names the bindings as they are.
fn apply_profile_to(raw_text: &mut String, entries: &mut HashMap<String, String>, p: Profile) {
    if p != Profile::Custom {
        let names = binding_key_names();
        *raw_text = remove_ini_keys(raw_text, &names);
        entries.retain(|k, _| !names.contains(&k.as_str()));
        for &(k, v) in p.preset() {
            entries.insert(k.to_owned(), v.to_owned());
            *raw_text = upsert_ini_key(raw_text, k, &[], v);
        }
    }
    entries.insert("profile".to_owned(), p.as_str().to_owned());
    *raw_text = upsert_ini_key(raw_text, "profile", &[], p.as_str());
}

/// The active profile.
pub(crate) fn profile() -> Profile {
    store().lock().unwrap_or_else(|e| e.into_inner()).profile
}

/// Switches to profile `p` and saves `controls.ini`.
pub(crate) fn set_profile(p: Profile) -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        apply_profile_to(&mut s.raw_text, &mut s.entries, p);
        s.profile = p;
    })
}

fn default_controls_ini_text(keyboard_driving: bool) -> String {
    let mut lines = vec![
        "# Mouse & Keyboard controls for MiamiVice (editable live via F10 -> Controls)".to_owned(),
        "enabled = 1".to_owned(),
        "sensitivity = 1.00".to_owned(),
        "invert_y = 0".to_owned(),
        "wheel_invert = 0".to_owned(),
        "vehicle_auto_center = 1".to_owned(),
        format!(
            "keyboard_driving = {}",
            if keyboard_driving { "1" } else { "0" }
        ),
    ];
    for m in CONTROLS.iter().filter(|m| m.default_text != "none") {
        lines.push(format!("{} = {}", m.key, m.default_text));
    }
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

pub(crate) fn reset_defaults() -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        s.raw_text = default_controls_ini_text(s.keyboard_driving);
        s.entries = parse_ini_text(&s.raw_text);
        s.sens = 1.0;
        s.invert_y = false;
        s.wheel_invert = false;
        s.vehicle_auto_center = AutoCenterMode::On;
        s.enabled = controls_mode() != ControlsMode::Pad;
        set_profile_entry(s, Profile::Modern);
    })
}

pub(crate) fn reset_standard_fps() -> Result<PathBuf, String> {
    mutate_and_save(|s| {
        let mut text = default_controls_ini_text(s.keyboard_driving);
        text = upsert_ini_key(&text, "crouch", &["ls"], "Shift");
        text = upsert_ini_key(&text, "sprint", &["a"], "Ctrl");
        s.raw_text = text;
        s.entries = parse_ini_text(&s.raw_text);
        s.sens = 1.0;
        s.invert_y = false;
        s.wheel_invert = false;
        s.vehicle_auto_center = AutoCenterMode::On;
        s.enabled = controls_mode() != ControlsMode::Pad;
        set_profile_entry(s, Profile::Custom);
    })
}

/// The keys mouse & keyboard binds to each gamepad control (`controls.ini`,
/// or the defaults), first choice first: what the key-cap prompts show
/// (`mivc_game::prompts::use_bound_keys`). Includes Right Stick keyboard keys
/// (`I/K/J/L` by default) so minigame stick prompts show matching KB+M key-caps.
pub fn bound_keys() -> Vec<(mivc_core::pad::PadControl, Vec<u8>)> {
    let cfg = load_config();
    bound_keys_of(&cfg)
}

fn bound_keys_of(cfg: &Bindings) -> Vec<(mivc_core::pad::PadControl, Vec<u8>)> {
    use mivc_core::pad::PadControl as C;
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
            if vk != 0 && !first.contains(&vk) {
                first.push(vk);
            }
        }
        first
    };
    let one = |vk: u8| if vk != 0 { vec![vk] } else { Vec::new() };
    let mouse_claimed = |vk: u8| {
        cfg.buttons.iter().any(|&(k, _)| k == vk)
            || cfg.focus_vks.contains(&vk)
            || cfg.walk_vks.contains(&vk)
            || cfg.minigame_vks.contains(&vk)
    };
    let then_mouse = |first: Vec<u8>, vk: u8| -> Vec<u8> {
        if mouse_claimed(vk) {
            first
        } else {
            then(first, &[vk])
        }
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
        (C::LeftShoulder, then_mouse(keys(LEFT_SHOULDER), VK_XBUTTON1)),
        (C::RightShoulder, then_mouse(keys(RIGHT_SHOULDER), VK_XBUTTON2)),
        (C::LeftStick, keys(LEFT_STICK)),
        (C::RightStick, then_mouse(keys(RIGHT_STICK), VK_MBUTTON)),
        // Active bound trigger keys take priority for on-screen key caps, keeping mouse defaults first when RMB/LMB.
        (C::LeftTrigger, if cfg.left_trigger_vk == 0 {
            vec![VK_RBUTTON]
        } else if !is_mouse_vk(cfg.left_trigger_vk) {
            then(one(cfg.left_trigger_vk), &[VK_RBUTTON])
        } else {
            one(cfg.left_trigger_vk)
        }),
        (C::RightTrigger, if cfg.right_trigger_vk == 0 {
            vec![VK_LBUTTON]
        } else if !is_mouse_vk(cfg.right_trigger_vk) {
            then(one(cfg.right_trigger_vk), &[VK_LBUTTON])
        } else {
            one(cfg.right_trigger_vk)
        }),
        (C::LeftStickUp, one(cfg.move_up)),
        (C::LeftStickDown, one(cfg.move_down)),
        (C::LeftStickLeft, one(cfg.move_left)),
        (C::LeftStickRight, one(cfg.move_right)),
        (C::RightStickUp, one(cfg.right_stick_up)),
        (C::RightStickDown, one(cfg.right_stick_down)),
        (C::RightStickLeft, one(cfg.right_stick_left)),
        (C::RightStickRight, one(cfg.right_stick_right)),
    ]
}

pub fn mouse_captured() -> bool {
    CAPTURED.load(Ordering::Relaxed)
}

pub(super) fn discard_motion() {
    RAW_DX.store(0, Ordering::Relaxed);
    RAW_DY.store(0, Ordering::Relaxed);
    WHEEL_ACCUM.store(0, Ordering::Relaxed);
    // F10 / other blocked input stops calling `mnk_pad`, which is what
    // otherwise clears this. Leave it set and the F10 Controls row (and
    // `[` / `]` adjustment) would read the ADS-scaled sensitivity.
    ARMED_AIMING.store(false, Ordering::Relaxed);
    crate::mousehook::clear_motion();
    let mut f = LOOK_FILTER.lock().unwrap_or_else(|e| e.into_inner());
    f.vx = 0.0;
    f.vy = 0.0;
    f.last = None;
    f.last_motion = None;
    let mut vs = VIRTUAL_RIGHT_STICK.lock().unwrap_or_else(|e| e.into_inner());
    vs.reset();
}

/// The saved look sensitivity (`controls.ini` `sensitivity`, `MIVC_MOUSE_SENS`;
/// 1.0 by default). Used by F10 Controls and the `[` / `]` adjustment; this is
/// never multiplied by `ads_sensitivity`.
pub fn look_sensitivity() -> f32 {
    let _ = load_config();
    f32::from_bits(SENS_BITS.load(Ordering::Relaxed)).max(0.01)
}

/// Runtime camera look: `look_sensitivity()` times `ads_sensitivity` while
/// aiming a weapon. Used by `mnk_pad` and the direct mouse camera.
pub fn camera_look_sensitivity() -> f32 {
    effective_look_sensitivity(
        look_sensitivity(),
        ads_multiplier(),
        ARMED_AIMING.load(Ordering::Relaxed),
    )
}

/// `base`, times `ads_mult` while aiming a weapon (`ads_sensitivity`).
fn effective_look_sensitivity(base: f32, ads_mult: f32, armed_aiming: bool) -> f32 {
    if armed_aiming { (base * ads_mult).max(0.01) } else { base.max(0.01) }
}

fn ads_multiplier() -> f32 {
    match ADS_SENS_BITS.load(Ordering::Relaxed) {
        0 => 1.0,
        bits => f32::from_bits(bits).clamp(0.1, 2.0),
    }
}

/// Whether the weapon-aware extras (`lmb_melee`, `ads_sensitivity`) want the
/// equipped weapon read (`crate::vehicle::install`).
pub fn weapon_read_wanted() -> bool {
    let _ = load_config();
    LMB_MELEE.load(Ordering::Relaxed) || ads_multiplier() != 1.0
}

/// On foot and unarmed, LMB presses B (unarmed melee punch) rather than X (jump)
/// when `lmb_melee` is on. Suppressed during radial wheels, shop menus, and
/// active minigame / precision mode so LMB stays pure RT. Unknown weapon state:
/// nothing, so hip fire never reloads.
fn apply_lmb_melee(
    on_foot: bool,
    suppress_menu_or_minigame: bool,
    mb: u32,
    enabled: bool,
    unarmed: Option<bool>,
    buttons: &mut u32,
) {
    if enabled && on_foot && !suppress_menu_or_minigame && mb & MB_LEFT != 0 && unarmed == Some(true) {
        *buttons |= B;
    }
}

/// The left stick shortened to `scale` (its direction kept) while walking.
/// The weapon wheel's tab keys, and the shop / garage keys.
///
/// While the weapon wheel is open, a `wheel_tab` key (R, Mouse3) presses RB
/// with the held LB, which switches the wheel's tab, in place of its own
/// action (reload, look behind). In a shop or garage menu, `shop_prev` (Q)
/// and `shop_next` (E) press LB / RB to page the tabs, and `shop_exit` (Esc)
/// presses B in place of the pause menu.
fn apply_menu_keys(cfg: &Bindings, keys: &[KeyState], mb: u32, wheel_open: bool, shop_open: bool, buttons: &mut u32) {
    let held = |vks: &[u8]| any_bound_vk_held(keys, mb, vks);
    let own = |vks: &[u8]| -> u32 {
        cfg.buttons
            .iter()
            .filter(|&&(vk, _)| vks.contains(&vk))
            .fold(0u32, |all, &(_, bit)| all | bit)
    };
    if wheel_open && held(&cfg.wheel_tab_vks) {
        *buttons &= !(own(&cfg.wheel_tab_vks) | RIGHT_STICK);
        *buttons |= RIGHT_SHOULDER;
    }
    if shop_open {
        if held(&cfg.shop_prev_vks) {
            *buttons &= !own(&cfg.shop_prev_vks);
            *buttons |= LEFT_SHOULDER;
        }
        if held(&cfg.shop_next_vks) {
            *buttons &= !own(&cfg.shop_next_vks);
            *buttons |= RIGHT_SHOULDER;
        }
        if held(&cfg.shop_exit_vks) {
            *buttons &= !own(&cfg.shop_exit_vks);
            *buttons |= B;
        }
    }
}

fn walk_stick(x: f32, y: f32, scale: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len <= 0.001 {
        return (x, y);
    }
    (x / len * scale, y / len * scale)
}

/// Vehicle camera auto-center mode (`vehicle_auto_center`, `MIVC_VEHICLE_AUTO_CENTER`).
pub fn vehicle_auto_center_mode() -> AutoCenterMode {
    let _ = load_config();
    AutoCenterMode::from_u8(VEHICLE_AUTO_CENTER_MODE.load(Ordering::Relaxed))
}

/// Whether the title's vehicle camera auto-center is enabled (`on` or `auto`).
pub fn vehicle_auto_center() -> bool {
    vehicle_auto_center_mode() != AutoCenterMode::Off
}

/// Whether keyboard driving is asked for (`keyboard_driving`,
/// `MIVC_KEYBOARD_DRIVING`; off by default). `crate::vehicle::keyboard_driving`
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

/// Pins the OS cursor to a 1×1 clip at the client centre while captured.
/// Full-client `ClipCursor` lets the pointer ride the edges and stalls relative
/// Raw Input deltas; centre-lock matches Darner/FPS relative-mouse behaviour (#1063).
#[cfg(windows)]
fn clip_cursor_to_client_center(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, GetClientRect, SetCursorPos};
    unsafe {
        let mut rc = RECT::default();
        if GetClientRect(hwnd, &mut rc) == 0 {
            return;
        }
        let mut center = POINT {
            x: (rc.left + rc.right) / 2,
            y: (rc.top + rc.bottom) / 2,
        };
        ClientToScreen(hwnd, &mut center);
        let _ = SetCursorPos(center.x, center.y);
        let clip = RECT {
            left: center.x,
            top: center.y,
            right: center.x + 1,
            bottom: center.y + 1,
        };
        ClipCursor(&clip);
    }
}

#[cfg(windows)]
pub fn set_capture(hwnd: windows_sys::Win32::Foundation::HWND, capture: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ClipCursor, ShowCursor};
    let prev = CAPTURED.swap(capture, Ordering::Relaxed);
    if prev == capture {
        return;
    }
    unsafe {
        if capture {
            clip_cursor_to_client_center(hwnd);
            while ShowCursor(0) >= 0 {}
            tracing::debug!("mouse: captured for camera look (centre-locked)");
        } else {
            ClipCursor(std::ptr::null());
            while ShowCursor(1) < 0 {}
            MOUSE_BUTTONS.store(0, Ordering::Relaxed);
            RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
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
        if CAPTURED.load(Ordering::Relaxed) {
            set_capture(hwnd, false);
        }
        return false;
    }
    if !REGISTERED.load(Ordering::Relaxed) {
        register_raw_mouse(hwnd);
    }

    // Fast path for high-rate captured `WM_INPUT` packets: skip `mapmouse::is_map_active()`
    // when the 8 ms poll recently confirmed the map is closed.
    let hint_fresh = {
        let last = LAST_MAP_POLL_US.load(Ordering::Acquire);
        last != 0 && super::now().saturating_sub(last) <= MAP_HINT_MAX_AGE_US
    };
    let on_map = if message == wm::WM_INPUT
        && CAPTURED.load(Ordering::Relaxed)
        && !MAP_RELEASED.load(Ordering::Relaxed)
        && hint_fresh
        && !MAP_OPEN_HINT.load(Ordering::Relaxed)
    {
        false
    } else {
        crate::mapmouse::is_map_active()
    };
    let menu_open = crate::settings::is_open();
    if menu_open {
        if CAPTURED.load(Ordering::Relaxed) {
            set_capture(hwnd, false);
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        } else if MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_F10_PENDING {
            MENU_CAPTURE.store(MENU_CAP_OPEN, Ordering::Relaxed);
        }
    }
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
    } else if (MAP_RELEASED.load(Ordering::Relaxed)
        || MENU_CAPTURE.load(Ordering::Relaxed) == MENU_CAP_OPEN)
        && matches!(message, wm::WM_MOUSEMOVE | wm::WM_INPUT)
        && !menu_open
    {
        MAP_RELEASED.store(false, Ordering::Relaxed);
        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
        set_capture(hwnd, true);
    }

    match message {
        wm::WM_SIZE | wm::WM_MOVE => {
            if CAPTURED.load(Ordering::Relaxed) {
                clip_cursor_to_client_center(hwnd);
            }
            false
        }
        wm::WM_KILLFOCUS => {
            MAP_RELEASED.store(false, Ordering::Relaxed);
            MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
            MINIGAME_MODE.store(false, Ordering::Relaxed);
            MINIGAME_KEY_WAS_DOWN.store(false, Ordering::Relaxed);
            crate::mapmouse::on_focus_lost();
            set_capture(hwnd, false);
            false
        }
        wm::WM_ACTIVATE => {
            if (wparam & 0xFFFF) == 0 {
                MAP_RELEASED.store(false, Ordering::Relaxed);
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                MINIGAME_MODE.store(false, Ordering::Relaxed);
                MINIGAME_KEY_WAS_DOWN.store(false, Ordering::Relaxed);
                crate::mapmouse::on_focus_lost();
                set_capture(hwnd, false);
            } else if CAPTURED.load(Ordering::Relaxed) {
                clip_cursor_to_client_center(hwnd);
            }
            false
        }
        wm::WM_LBUTTONDOWN => {
            if menu_open || REBIND_CAPTURING.load(Ordering::Relaxed) {
                return false;
            }
            if !CAPTURED.load(Ordering::Relaxed) && super::maps_keys() {
                MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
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
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                REBIND_MOUSE_VK.store(0x04, Ordering::Relaxed);
                return true;
            }
            MOUSE_BUTTONS.fetch_or(MB_MIDDLE, Ordering::Relaxed);
            false
        }
        wm::WM_MBUTTONUP => {
            MOUSE_BUTTONS.fetch_and(!MB_MIDDLE, Ordering::Relaxed);
            false
        }
        wm::WM_XBUTTONDOWN => {
            let hi = (wparam >> 16) as u16;
            if REBIND_CAPTURING.load(Ordering::Relaxed) {
                if hi == 1 {
                    REBIND_MOUSE_VK.store(0x05, Ordering::Relaxed);
                    return true;
                } else if hi == 2 {
                    REBIND_MOUSE_VK.store(0x06, Ordering::Relaxed);
                    return true;
                }
            }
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
        wm::WM_SYSKEYDOWN => {
            // On Windows, F10 delivers WM_SYSKEYDOWN rather than WM_KEYDOWN.
            // Release capture when opening the menu and mark it to re-capture on close.
            if wparam == 0x79 /* VK_F10 */ && CAPTURED.load(Ordering::Relaxed) && !menu_open {
                set_capture(hwnd, false);
                MENU_CAPTURE.store(MENU_CAP_F10_PENDING, Ordering::Relaxed);
            }
            false
        }
        wm::WM_KEYDOWN => {
            // F1/F10/F2 release mouse capture cleanly (and re-capture on close);
            // F5 toggles force on-foot mode, F6 toggles cursor capture, F8 cycles
            // vehicle camera auto-center when hooked, and '[' / ']' adjust sensitivity live.
            let is_repeat = (lparam & (1 << 30)) != 0;
            if matches!(wparam, 0x79 | 0x70 | 0x71) {
                if CAPTURED.load(Ordering::Relaxed) && !menu_open {
                    set_capture(hwnd, false);
                    MENU_CAPTURE.store(MENU_CAP_F10_PENDING, Ordering::Relaxed);
                }
            } else if !is_repeat
                && !menu_open
                && !REBIND_CAPTURING.load(Ordering::Relaxed)
            {
                if wparam == 0x74 /* VK_F5 */ {
                    let next = !FORCE_ON_FOOT_MODE.fetch_xor(true, Ordering::SeqCst);
                    tracing::info!(active = next, "mouse: force on-foot mode toggled (F5)");
                    return true;
                } else if wparam == 0x75 /* VK_F6 */ {
                    MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
                    let next = !CAPTURED.load(Ordering::Relaxed);
                    set_capture(hwnd, next);
                    return true;
                } else if wparam == 0x77 /* VK_F8 */
                    && crate::vehicle::auto_center_hook_active()
                {
                    let next = crate::vehicle::cycle_auto_center();
                    let _ = set_vehicle_auto_center_mode(next);
                    return true;
                } else if CAPTURED.load(Ordering::Relaxed) {
                    if wparam == 0xDB /* '[' */ {
                        let next = adjust_sensitivity(1.0 / 1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity decreased");
                        return true;
                    } else if wparam == 0xDD /* ']' */ {
                        let next = adjust_sensitivity(1.15);
                        tracing::info!(sensitivity = next, "mouse sensitivity increased");
                        return true;
                    }
                }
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
                        if m.lLastX != 0 || m.lLastY != 0 {
                            crate::vehicle::note_mouse_motion();
                        }
                        // The direct camera's share (MIVC_MOUSE_CAMERA=direct; nothing otherwise).
                        if !RIGHT_STICK_MOUSE_ACTIVE.load(Ordering::Relaxed) {
                            crate::mousehook::add_motion(m.lLastX, m.lLastY);
                        }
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

// --- Persistent Virtual Right Stick (Minigames & Radial Menus) ---
#[derive(Clone, Copy, Debug, Default)]
struct VirtualRightStick {
    active: bool,
    x: f32,
    y: f32,
}

impl VirtualRightStick {
    fn reset(&mut self) {
        self.active = false;
        self.x = 0.0;
        self.y = 0.0;
    }

    /// Integrates raw mouse deltas into a unit-circle Right Stick position
    /// without snapping to zero when mouse motion pauses (essential for
    /// lockpicking sweet spots, hotwire angle holds, and radial menu slices).
    fn step(&mut self, dx: f32, dy: f32, sens: f32, invert_y: bool, radial_menu: bool) -> (f32, f32) {
        if !self.active {
            self.x = 0.0;
            self.y = 0.0;
            self.active = true;
        }
        let scale = sens * if radial_menu { 0.006 } else { 0.0045 };
        let y_sign = if invert_y { 1.0 } else { -1.0 };
        self.x += dx * scale;
        self.y += dy * y_sign * scale;
        let len = self.x.hypot(self.y);
        if len > 1.0 {
            self.x /= len;
            self.y /= len;
        }
        (self.x, self.y)
    }
}

static VIRTUAL_RIGHT_STICK: Mutex<VirtualRightStick> = Mutex::new(VirtualRightStick {
    active: false,
    x: 0.0,
    y: 0.0,
});

// --- Minigame & Hotwire Precision Mode ---
fn update_minigame_toggle(
    mode: &AtomicBool,
    was_down: &AtomicBool,
    last_driver: &AtomicBool,
    is_driver: bool,
    toggle_held: bool,
) -> bool {
    // Auto-clear on both driver-seat entry and exit so on-foot lockpick mode
    // never hijacks driving controls and hotwire mode clears on exit.
    if last_driver.swap(is_driver, Ordering::Relaxed) != is_driver {
        mode.store(false, Ordering::Relaxed);
    }
    if was_down.swap(toggle_held, Ordering::Relaxed) != toggle_held && toggle_held {
        let next = !mode.fetch_xor(true, Ordering::Relaxed);
        tracing::info!(active = next, "mouse: minigame / hotwire mode toggled");
    }
    mode.load(Ordering::Relaxed)
}

fn bound_vk_held(keys: &[KeyState], mb: u32, vk: u8) -> bool {
    match vk {
        0x01 => mb & MB_LEFT != 0,
        0x02 => mb & MB_RIGHT != 0,
        0x04 => mb & MB_MIDDLE != 0,
        0x05 => mb & MB_X1 != 0,
        0x06 => mb & MB_X2 != 0,
        _ => key_held(keys, vk),
    }
}

fn any_bound_vk_held(keys: &[KeyState], mb: u32, vks: &[u8]) -> bool {
    vks.iter().any(|&vk| bound_vk_held(keys, mb, vk))
}

/// Whether `vk` names a mouse button (Mouse1..Mouse5), not a keyboard key.
fn is_mouse_vk(vk: u8) -> bool {
    matches!(vk, 0x01 | 0x02 | 0x04 | 0x05 | 0x06)
}

/// `F5` temporarily overrides `keyboard_driving` back to on-foot bindings
/// (useful in scripted vehicle seats where the game expects normal prompts).
static FORCE_ON_FOOT_MODE: AtomicBool = AtomicBool::new(false);

fn normalize_unit_circle(x: f32, y: f32) -> (f32, f32) {
    let len = x.hypot(y);
    if len > 1.0 { (x / len, y / len) } else { (x, y) }
}

impl Bindings {
    fn claims_vk(&self, vk: u8, in_vehicle: bool, handbrake_active: bool, direct_active: bool) -> bool {
        self.claims_vk_with_radio(vk, in_vehicle, in_vehicle, handbrake_active, direct_active)
    }

    fn claims_vk_with_radio(
        &self,
        vk: u8,
        in_vehicle: bool,
        radio_active: bool,
        handbrake_active: bool,
        direct_active: bool,
    ) -> bool {
        self.buttons.iter().any(|&(k, _)| k == vk)
            || self.focus_vks.contains(&vk)
            || (handbrake_active && self.handbrake_vk == vk)
            || (direct_active && self.right_stick_mouse_vk == vk)
            || self.minigame_vks.contains(&vk)
            || self.left_trigger_vk == vk
            || self.right_trigger_vk == vk
            || self.walk_vks.contains(&vk)
            || vk == self.move_up
            || vk == self.move_down
            || vk == self.move_left
            || vk == self.move_right
            || vk == self.right_stick_up
            || vk == self.right_stick_down
            || vk == self.right_stick_left
            || vk == self.right_stick_right
            || (in_vehicle
                && (self.horn_vks.contains(&vk)
                    || (radio_active && self.radio_vks.contains(&vk))
                    || self.headlights_vks.contains(&vk)))
    }
}

/// While driving with the radio/quick-select wheel closed (`!wheel_open`),
/// pressing the radio key (`Q`) sends D-pad Left and keeps doing so while held;
/// once released and the wheel stays open (`wheel_open`), pressing `Q` again
/// falls through to `RB` so car radio advances forward matching `[Q] >`.
fn update_radio_holding_wheel(
    holding: &AtomicBool,
    driving: bool,
    wheel_open: bool,
    radio_held: bool,
) -> bool {
    if !driving || !radio_held {
        holding.store(false, Ordering::Relaxed);
        return false;
    }
    if !wheel_open {
        holding.store(true, Ordering::Relaxed);
        return true;
    }
    holding.load(Ordering::Relaxed)
}

#[cfg(test)]
fn eval_buttons(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    driving: bool,
    cinematic: bool,
    direct_active: bool,
) -> u32 {
    eval_buttons_with_opts(cfg, keys, mb, driving, cinematic, direct_active, false)
}

#[cfg(test)]
fn eval_buttons_with_opts(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    driving: bool,
    cinematic: bool,
    direct_active: bool,
    rs_mouse_held: bool,
) -> u32 {
    eval_buttons_full(cfg, keys, mb, driving, driving, cinematic, direct_active, rs_mouse_held)
}

fn eval_buttons_full(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    driving: bool,
    radio_active: bool,
    cinematic: bool,
    direct_active: bool,
    rs_mouse_held: bool,
) -> u32 {
    // Horn / radio / headlights keys act only at the wheel; their on-foot action stays on foot.
    let in_vehicle = driving;
    let radio_to_left = driving && radio_active;
    // At the wheel Shift / Ctrl lean, and the configurable handbrake key (default
    // Space) acts as Xbox A handbrake instead of its on-foot binding — yielding
    // back to its on-foot binding (Xbox X) in Cinematic Camera so holding Space
    // enables/disables Auto Drive as prompted on screen.
    let lean_key = |vk: u8| matches!(vk, 0x10 | 0x11 | 0xA0..=0xA3);
    let handbrake_active = driving && !cinematic && cfg.handbrake_vk != 0;
    // European AltGr layouts synthesize VK_LCONTROL (0xA2) alongside VK_RMENU (0xA5).
    let altgr_synthetic_lctrl =
        rs_mouse_held && cfg.right_stick_mouse_vk == 0xA5 && key_held(keys, 0xA5) && key_held(keys, 0xA2);
    let mut buttons = cfg
        .buttons
        .iter()
        .filter(|&&(vk, bit)| {
            !(driving && lean_key(vk))
                // At the wheel L3 is the horn: only the horn keys press it
                // there, so the crouch key (LCtrl) does not honk.
                && !(driving && bit == LEFT_STICK)
                && !(altgr_synthetic_lctrl && vk == 0xA2)
                && !(handbrake_active && vk == cfg.handbrake_vk)
                // Horn / radio keys do that, not their on-foot action, at the wheel.
                && !(in_vehicle
                    && (cfg.horn_vks.contains(&vk)
                        || (radio_to_left && cfg.radio_vks.contains(&vk))
                        || cfg.headlights_vks.contains(&vk)))
                && bound_vk_held(keys, mb, vk)
        })
        .fold(0u32, |all, &(_, bit)| all | bit);
    if in_vehicle {
        if any_bound_vk_held(keys, mb, &cfg.horn_vks) {
            buttons |= LEFT_STICK;
        }
        // D-pad Left is radio on foot and the indicator / vehicle menu at the wheel,
        // yielding back to RB (`Q`) once the radio wheel is open and Q was released.
        if radio_to_left && any_bound_vk_held(keys, mb, &cfg.radio_vks) {
            buttons |= LEFT;
        }
        if any_bound_vk_held(keys, mb, &cfg.headlights_vks) {
            buttons |= B;
        }
        // Allow unclaimed 'X' to press Xbox X (switch weapon / prompt) while Space is handbrake.
        if !cinematic
            && !cfg.claims_vk_with_radio(b'X', true, radio_to_left, handbrake_active, direct_active)
            && key_held(keys, b'X')
        {
            buttons |= X;
        }
    }
    if handbrake_active && bound_vk_held(keys, mb, cfg.handbrake_vk) {
        buttons |= A;
    }

    if cfg.focus_vks.iter().copied().any(|vk| bound_vk_held(keys, mb, vk)) {
        buttons |= LEFT_STICK | RIGHT_STICK;
    }

    if mb & MB_MIDDLE != 0
        && !cfg.claims_vk_with_radio(0x04, in_vehicle, radio_to_left, handbrake_active, direct_active)
    {
        buttons |= RIGHT_STICK;
    }
    if mb & MB_X1 != 0
        && !cfg.claims_vk_with_radio(0x05, in_vehicle, radio_to_left, handbrake_active, direct_active)
    {
        buttons |= LEFT_SHOULDER;
    }
    if mb & MB_X2 != 0
        && !cfg.claims_vk_with_radio(0x06, in_vehicle, radio_to_left, handbrake_active, direct_active)
    {
        buttons |= RIGHT_SHOULDER;
    }
    buttons
}

fn apply_driving_overrides(
    cfg: &Bindings,
    keys: &[KeyState],
    mb: u32,
    radial_wheel_active: bool,
    cinematic: bool,
    buttons: &mut u32,
    left_trigger: &mut f32,
    right_trigger: &mut f32,
    left_y: &mut f32,
) {
    let on = |vk: u8| -> f32 {
        if key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };
    // Move up / down are gas / brake, Shift / Ctrl lean, and the handbrake key
    // sends A (in `eval_buttons`). In normal driving, LMB fires RB without RMB
    // strobing the LB wheel; in Cinematic Camera, RMB / LMB stay LT / RT so
    // `SPEED 1 / 2 / 3 [RMB] [LMB]` prompts work directly alongside W / S.
    if cinematic {
        *left_trigger = (*left_trigger).max(on(cfg.move_down));
        *right_trigger = (*right_trigger).max(on(cfg.move_up));
    } else {
        *left_trigger = on(cfg.left_trigger_vk).max(on(cfg.move_down));
        *right_trigger = on(cfg.right_trigger_vk).max(on(cfg.move_up));
        if !radial_wheel_active && (mb & MB_LEFT) != 0 {
            *buttons |= RIGHT_SHOULDER;
        }
    }
    *left_y = on(0x10) - on(0x11);
}

/// Builds a `PadState` from PC Mouse & Keyboard when `MIVC_CONTROLS=mnk` or mouse is captured.
pub(super) fn mnk_pad(keys: &[KeyState]) -> PadState {
    let wheel_open = crate::mousehook::refresh_radial_wheel_cache();
    crate::mousehook::trace_hud();
    let shop_open = !wheel_open && crate::mousehook::is_shop_menu_active();
    mnk_pad_with_vehicle(
        keys,
        crate::vehicle::seat(),
        crate::vehicle::keyboard_driving(),
        crate::vehicle::is_cinematic_camera_active(),
        crate::vehicle::is_carjacking_or_pre_ignition(),
        wheel_open,
        shop_open,
    )
}

fn mnk_pad_with_vehicle(
    keys: &[KeyState],
    seat: crate::vehicle::Seat,
    keyboard_driving: bool,
    cinematic_camera: bool,
    carjacking_or_pre_ignition: bool,
    wheel_open: bool,
    shop_open: bool,
) -> PadState {
    let cfg = load_config();
    let on = |vk: u8| -> f32 {
        if key_held(keys, vk) {
            1.0
        } else {
            0.0
        }
    };

    let direct_active = crate::mousehook::active();
    let captured = CAPTURED.load(Ordering::Relaxed);
    MAP_OPEN_HINT.store(crate::mapmouse::is_map_active(), Ordering::Relaxed);
    LAST_MAP_POLL_US.store(super::now(), Ordering::Release);

    let mb = if captured {
        MOUSE_BUTTONS.load(Ordering::Relaxed)
    } else {
        0
    };

    let is_driver = seat == crate::vehicle::Seat::Driver;
    let minigame_toggle_held = any_bound_vk_held(keys, mb, &cfg.minigame_vks);
    let minigame_mode = update_minigame_toggle(
        &MINIGAME_MODE,
        &MINIGAME_KEY_WAS_DOWN,
        &LAST_DRIVER_SEAT,
        is_driver,
        minigame_toggle_held,
    );

    // Right-Stick mouse hold (default RAlt) or Minigame Mode toggle (default G)
    // for carjacking / hotwiring / lockpicking / hacking under `MIVC_MOUSE_CAMERA=direct`:
    // temporarily pauses direct camera look and steers the 360-degree analog right stick.
    let rs_mouse_held = direct_active
        && captured
        && cfg.right_stick_mouse_vk != 0
        && bound_vk_held(keys, mb, cfg.right_stick_mouse_vk)
        && !key_held(keys, 0x0D) // don't collide with Alt+Enter
        && !key_held(keys, 0x09); // don't collide with Alt+Tab
    let rs_mouse_active = rs_mouse_held || (direct_active && captured && minigame_mode);
    let was_rs_mouse = RIGHT_STICK_MOUSE_ACTIVE.swap(rs_mouse_active, Ordering::Relaxed);
    if rs_mouse_active && !was_rs_mouse {
        crate::mousehook::clear_motion();
    }

    let minigame_active = minigame_mode
        || carjacking_or_pre_ignition
        || rs_mouse_held
        || FORCE_ON_FOOT_MODE.load(Ordering::Relaxed);
    let driving = !minigame_mode
        && !carjacking_or_pre_ignition
        && !FORCE_ON_FOOT_MODE.load(Ordering::Relaxed)
        && keyboard_driving
        && is_driver;
    let cinematic = driving && cinematic_camera;
    let radio_to_left = update_radio_holding_wheel(
        &RADIO_HOLDING_WHEEL,
        driving,
        wheel_open,
        any_bound_vk_held(keys, mb, &cfg.radio_vks),
    );
    let mut buttons = eval_buttons_full(
        &cfg,
        keys,
        mb,
        driving,
        radio_to_left,
        cinematic,
        direct_active,
        rs_mouse_held,
    );

    let wheel = WHEEL_ACCUM.swap(0, Ordering::Relaxed);
    let wheel = if SCROLL_WEAPONS.load(Ordering::Relaxed) { wheel } else { 0 };
    apply_menu_keys(&cfg, keys, mb, wheel_open, shop_open, &mut buttons);
    if wheel > 0 {
        buttons |= LEFT;
    } else if wheel < 0 {
        buttons |= RIGHT;
    }

    // Triggers: a mouse-button bind (e.g. `rt = Mouse4`) is read from the
    // mouse buttons; the hard LMB/RMB claims only stand while that trigger
    // is not itself bound to a mouse button, so rebinding a trigger frees
    // the mouse button it used to own.
    let bound_trigger = |vk: u8, hard_bit: u32| -> f32 {
        if bound_vk_held(keys, mb, vk) {
            1.0
        } else if !is_mouse_vk(vk) && mb & hard_bit != 0 {
            1.0
        } else {
            0.0
        }
    };
    let mut left_trigger = bound_trigger(cfg.left_trigger_vk, MB_RIGHT);
    let mut right_trigger = bound_trigger(cfg.right_trigger_vk, MB_LEFT);
    if minigame_active && !driving {
        // Ergonomic trackpad / keyboard trigger fallbacks during minigames (Z = LT, X = RT).
        if !cfg.claims_vk(b'Z', false, false, direct_active) && key_held(keys, b'Z') {
            left_trigger = 1.0;
        }
        if !cfg.claims_vk(b'X', false, false, direct_active) && key_held(keys, b'X') {
            right_trigger = 1.0;
        }
    }
    let mut left_y = on(cfg.move_up) - on(cfg.move_down);
    if driving {
        apply_driving_overrides(
            &cfg,
            keys,
            mb,
            wheel_open,
            cinematic,
            &mut buttons,
            &mut left_trigger,
            &mut right_trigger,
            &mut left_y,
        );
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

    // Weapon-aware extras (off unless asked): unarmed LMB melee, and the
    // aiming sensitivity. The weapon is read only when one of them is on.
    let weapon_extras = LMB_MELEE.load(Ordering::Relaxed) || ads_multiplier() != 1.0;
    let on_foot = weapon_extras && seat == crate::vehicle::Seat::None;
    let unarmed = if weapon_extras && on_foot { crate::vehicle::is_unarmed() } else { None };
    apply_lmb_melee(
        on_foot,
        wheel_open || shop_open || minigame_active,
        mb,
        LMB_MELEE.load(Ordering::Relaxed),
        unarmed,
        &mut buttons,
    );
    ARMED_AIMING.store(
        on_foot && !wheel_open && unarmed == Some(false) && left_trigger > 0.5,
        Ordering::Relaxed,
    );

    let dx = RAW_DX.swap(0, Ordering::Relaxed) as f32;
    let dy = RAW_DY.swap(0, Ordering::Relaxed) as f32;
    let sens = camera_look_sensitivity();
    // With the direct camera (MIVC_MOUSE_CAMERA=direct) live, the mouse turns the camera
    // itself (`mousehook`), not the stick; in radial wheels, while holding `right_stick_mouse`
    // (RAlt), or in `minigame_mode` (G) it steers the persistent VirtualRightStick.
    let use_virtual_stick = wheel_open || rs_mouse_held || (captured && minigame_mode);
    let (mut rx, mut ry) = if use_virtual_stick {
        let mut vs = VIRTUAL_RIGHT_STICK.lock().unwrap_or_else(|e| e.into_inner());
        vs.step(dx, dy, sens, INVERT_Y.load(Ordering::Relaxed), wheel_open)
    } else {
        VIRTUAL_RIGHT_STICK.lock().unwrap_or_else(|e| e.into_inner()).reset();
        if crate::mousehook::camera_live() {
            (0.0, 0.0)
        } else {
            smooth_mouse_stick(dx, dy, sens, INVERT_Y.load(Ordering::Relaxed))
        }
    };

    // Keyboard Right Stick (I/J/K/L by default) normalized to unit circle so
    // diagonal minigame sweeps stay circular instead of sqrt(2) corners.
    // Reset VirtualRightStick when keyboard takes over so releasing I/J/K/L
    // returns to center instead of snapping back to a stale mouse offset.
    let (kx, ky) = normalize_unit_circle(
        on(cfg.right_stick_right) - on(cfg.right_stick_left),
        on(cfg.right_stick_up) - on(cfg.right_stick_down),
    );
    if kx != 0.0 || ky != 0.0 {
        VIRTUAL_RIGHT_STICK.lock().unwrap_or_else(|e| e.into_inner()).reset();
        (rx, ry) = (kx, ky);
    }

    let mut left_x = on(cfg.move_right) - on(cfg.move_left);
    if !driving {
        (left_x, left_y) = normalize_unit_circle(left_x, left_y);
        if cfg.walk_vks.iter().any(|&vk| bound_vk_held(keys, mb, vk)) {
            let scale = match WALK_SCALE_BITS.load(Ordering::Relaxed) {
                0 => DEFAULT_WALK_SCALE,
                bits => f32::from_bits(bits),
            };
            (left_x, left_y) = walk_stick(left_x, left_y, scale);
        }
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

    /// A controls.ini in UTF-16 (PowerShell 5's `>` and `Out-File`, Notepad's
    /// "Unicode") or in a code page (an accented comment saved as ANSI) is
    /// read, not skipped as if there were none.
    #[test]
    fn a_controls_ini_that_is_not_utf8_is_read() {
        let dir = std::env::temp_dir().join(format!("mivc-controls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch folder");
        let text = "jump = E\r\nsensitivity = 2\r\n";
        let mut le = vec![0xFF, 0xFE];
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let mut be = vec![0xFE, 0xFF];
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let ansi = b"; touche \xE9\r\njump = E\r\nsensitivity = 2\r\n".to_vec();
        for (name, bytes) in [("le.ini", le), ("be.ini", be), ("ansi.ini", ansi)] {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("the file written");
            let map = parse_ini_text(&read_controls(&path).unwrap_or_default());
            let value = |key: &str| map.get(key).cloned();
            assert_eq!(value("jump").as_deref(), Some("E"), "{name}");
            assert_eq!(value("sensitivity").as_deref(), Some("2"), "{name}");
        }
        assert_eq!(read_controls(&dir.join("missing.ini")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_controls_text_preserves_keyboard_driving_on_and_off() {
        for (enabled, expected) in [(false, "0"), (true, "1")] {
            let parsed = parse_ini_text(&default_controls_ini_text(enabled));
            assert_eq!(
                parsed.get("keyboard_driving").map(String::as_str),
                Some(expected)
            );
        }
    }

    #[test]
    fn walk_key_defaults_to_lalt_and_is_read_from_controls_ini() {
        let def = build_bindings(&parse_ini_text("sprint = SHIFT\n"));
        if mivc_core::env("MIVC_WALK_KEY").is_err() {
            assert_eq!(def.walk_vks, vec![0xA4]);
        }
        let cfg = build_bindings(&parse_ini_text("walk = G, Mouse4\n"));
        assert_eq!(cfg.walk_vks, vec![b'G', 0x05]);
        let off = build_bindings(&parse_ini_text("walk = none\n"));
        assert!(off.walk_vks.is_empty());
    }

    fn preset_map(p: Profile) -> HashMap<String, String> {
        p.preset().iter().map(|&(k, v)| (k.to_owned(), v.to_owned())).collect()
    }

    #[test]
    fn profile_of_a_file_without_the_key_keeps_existing_files_working() {
        // No file / no binding keys: the built-in Modern PC default.
        assert_eq!(infer_profile(&parse_ini_text("sensitivity = 2.0\n")), Profile::Modern);
        // Bindings from before profiles: Custom, nothing is rewritten.
        assert_eq!(infer_profile(&parse_ini_text("sprint = Ctrl\n")), Profile::Custom);
        // A file that holds exactly the Classic PC layout is recognised as it.
        assert_eq!(infer_profile(&preset_map(Profile::Classic)), Profile::Classic);
    }

    #[test]
    fn profile_key_is_believed_only_while_bindings_match() {
        let mut classic = preset_map(Profile::Classic);
        classic.insert("profile".to_owned(), "classic".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Classic);
        classic.insert("jump".to_owned(), "J".to_owned());
        assert_eq!(infer_profile(&classic), Profile::Custom, "one edited binding");
        let mut modern = HashMap::new();
        modern.insert("profile".to_owned(), "modern".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Modern);
        modern.insert("sprint".to_owned(), "Ctrl".to_owned());
        assert_eq!(infer_profile(&modern), Profile::Custom);
        // Custom stays Custom even if the bindings equal a preset.
        let mut custom = preset_map(Profile::Classic);
        custom.insert("profile".to_owned(), "custom".to_owned());
        assert_eq!(infer_profile(&custom), Profile::Custom);
    }

    #[test]
    fn switching_profile_replaces_bindings_and_keeps_options() {
        let mut text = "# my file\nsensitivity = 2.5\nsprint = Ctrl\nA = Shift\nlb = Q\nprofile = custom\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Classic);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed, entries, "text and entries agree");
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("SPACE"));
        assert_eq!(parsed.get("crouch").map(String::as_str), Some("SHIFT"));
        assert!(!parsed.contains_key("a") && !parsed.contains_key("lb"));
        assert_eq!(parsed.get("profile").map(String::as_str), Some("classic"));
        assert!(text.contains("# my file"));
        assert_eq!(infer_profile(&parsed), Profile::Classic);

        apply_profile_to(&mut text, &mut entries, Profile::Modern);
        let parsed = parse_ini_text(&text);
        assert_eq!(parsed.get("profile").map(String::as_str), Some("modern"));
        assert!(!parsed.contains_key("jump") && !parsed.contains_key("horn"));
        assert_eq!(parsed.get("sensitivity").map(String::as_str), Some("2.5"));
        assert_eq!(infer_profile(&parsed), Profile::Modern);
        // Modern PC is exactly the default bindings.
        assert_eq!(build_bindings(&parsed), build_bindings(&HashMap::new()));

        // Custom keeps the bindings, only names them.
        let mut text = "jump = J\n".to_owned();
        let mut entries = parse_ini_text(&text);
        apply_profile_to(&mut text, &mut entries, Profile::Custom);
        assert_eq!(parse_ini_text(&text).get("jump").map(String::as_str), Some("J"));
        assert_eq!(infer_profile(&parse_ini_text(&text)), Profile::Custom);
    }

    #[test]
    fn classic_preset_only_uses_known_binding_keys_and_valid_keys() {
        let names = binding_key_names();
        for &(k, v) in CLASSIC_PRESET {
            assert!(names.contains(&k), "{k} is not a binding key");
            if !v.eq_ignore_ascii_case("none") {
                for part in v.split(',') {
                    assert!(parse_vk(part.trim()).is_some(), "{k} = {v}: bad key {part}");
                }
            }
        }
        assert_ne!(build_bindings(&preset_map(Profile::Classic)), build_bindings(&HashMap::new()));
    }

    #[test]
    fn horn_and_radio_keys_act_only_in_a_vehicle() {
        let mut b = default_bindings();
        b.buttons.retain(|&(vk, _)| vk != b'G');
        b.horn_vks = vec![b'G'];
        b.radio_vks = vec![b'Q'];
        // On foot: Q is cover (RB), G does nothing.
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, false, false, false), RIGHT_SHOULDER);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, false, false, false), 0);
        // Driving: G is the horn (LS), Q is D-pad Left (radio / vehicle menu), not cover (RB).
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false), LEFT);
        b.headlights_vks = vec![b'H'];
        // On foot H does nothing; driving, H is headlights (B).
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, false, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false), B);
    }

    #[test]
    fn classic_preset_keys_emit_the_games_default_pad_actions() {
        let b = build_bindings(&preset_map(Profile::Classic));
        let press = |vk: u8| eval_buttons(&b, &[ks(vk)], 0, false, false, false);
        // Shift runs (L3), it does not jump (A).
        assert_eq!(press(0x10), LEFT_STICK);
        // Space jumps (A), it does not melee (X).
        assert_eq!(press(0x20), A);
        // Ctrl crouches (B).
        assert_eq!(press(0x11), B);
        // F / E interact or enter (Y), not D-pad Right.
        assert_eq!(press(b'F'), Y);
        assert_eq!(press(b'E'), Y);
        // R is unbound (no reload button); Q is cover (RB); C looks behind (R3).
        assert_eq!(press(b'R'), 0);
        assert_eq!(press(b'Q'), RIGHT_SHOULDER);
        assert_eq!(press(b'C'), RIGHT_STICK);
        // Tab is the loadout / holster (LB); CapsLock is focus (LS+RS).
        assert_eq!(press(0x09), LEFT_SHOULDER);
        assert_eq!(press(0x14), LEFT_STICK | RIGHT_STICK);
        // Keyboard B and Mouse3 are melee (X).
        assert_eq!(press(b'B'), X);
        assert_eq!(eval_buttons(&b, &[], MB_MIDDLE, false, false, false), X);
        // In a vehicle: Space handbrake is A (same button), G horn, Q D-pad Left, H headlights.
        assert_eq!(eval_buttons(&b, &[ks(0x20)], 0, true, false, false), A);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, true, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'Q')], 0, true, false, false), LEFT);
        assert_eq!(eval_buttons(&b, &[ks(b'H')], 0, true, false, false), B);
        // On foot G walks (no pad button) and H is only headlights in a vehicle.
        assert_eq!(press(b'G'), 0);
        assert_eq!(press(b'H'), 0);
    }

    #[test]
    fn walk_stick_keeps_direction_and_shortens() {
        let (x, y) = walk_stick(1.0, 1.0, 0.4);
        assert!((x.hypot(y) - 0.4).abs() < 1e-5);
        assert!((x - y).abs() < 1e-6);
        let (x, y) = walk_stick(0.0, -1.0, 0.4);
        assert!(x.abs() < 1e-6 && (y + 0.4).abs() < 1e-6);
        assert_eq!(walk_stick(0.0, 0.0, 0.4), (0.0, 0.0));
    }

    #[test]
    fn ads_sensitivity_scales_only_while_aiming_armed() {
        assert!((effective_look_sensitivity(0.8, 0.5, false) - 0.8).abs() < 1e-6);
        assert!((effective_look_sensitivity(0.8, 0.5, true) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn discard_motion_clears_armed_aiming_so_look_sensitivity_stays_at_the_base() {
        ARMED_AIMING.store(true, Ordering::Relaxed);
        discard_motion();
        assert!(!ARMED_AIMING.load(Ordering::Relaxed));
    }


    #[test]
    fn lmb_melee_only_on_foot_unarmed_and_when_on() {
        let run = |on_foot, suppress, mb, enabled, unarmed| {
            let mut b = 0;
            apply_lmb_melee(on_foot, suppress, mb, enabled, unarmed, &mut b);
            b
        };
        // v1.1.5 non-regression: LMB while unarmed on foot presses B (punch), NEVER X (jump).
        let punch = run(true, false, MB_LEFT, true, Some(true));
        assert_eq!(punch, B);
        assert_eq!(punch & X, 0);
        assert_eq!(run(true, false, MB_LEFT, false, Some(true)), 0);
        assert_eq!(run(true, false, MB_LEFT, true, Some(false)), 0);
        assert_eq!(run(true, false, MB_LEFT, true, None), 0);
        assert_eq!(run(false, false, MB_LEFT, true, Some(true)), 0);
        // Suppressed during radial wheels, shop menus, or minigame mode so LMB stays pure RT.
        assert_eq!(run(true, true, MB_LEFT, true, Some(true)), 0);
        assert_eq!(run(true, false, MB_RIGHT, true, Some(true)), 0);
    }

    #[test]
    fn reset_text_includes_default_rdr2_walk_key() {
        assert_eq!(
            parse_ini_text(&default_controls_ini_text(false))
                .get("walk")
                .map(String::as_str),
            Some("LAlt")
        );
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
        Bindings {
            buttons: vec![
                (0x1B, MENU),
                (b'V', VIEW),
                (0x10, A),
                (0x0D, A),
                (0x20, X),
                (b'R', B),
                (b'F', B),
                (0x08, B),
                (b'E', Y),
                (b'G', RIGHT),
                (0x27, RIGHT),
                (0x09, LEFT_SHOULDER),
                (b'Q', RIGHT_SHOULDER),
                (0x11, LEFT_STICK),
                (b'C', RIGHT_STICK),
            ],
            focus_vks: vec![0x14, 0x04],
            left_trigger_vk: b'Z',
            right_trigger_vk: b'X',
            move_up: b'W',
            move_down: b'S',
            move_left: b'A',
            move_right: b'D',
            handbrake_vk: 0x20,
            right_stick_mouse_vk: 0xA5,
            minigame_vks: vec![b'G'],
            right_stick_up: b'I',
            right_stick_down: b'K',
            right_stick_left: b'J',
            right_stick_right: b'L',
            walk_vks: vec![0xA4],
            horn_vks: vec![b'H'],
            radio_vks: vec![b'Q'],
            headlights_vks: vec![b'L'],
            wheel_tab_vks: vec![b'R', 0x04],
            shop_prev_vks: vec![b'Q'],
            shop_next_vks: vec![b'E'],
            shop_exit_vks: vec![0x1B],
        }
    }

    fn keys_of(
        bound: &[(mivc_core::pad::PadControl, Vec<u8>)],
        control: mivc_core::pad::PadControl,
    ) -> Vec<u8> {
        bound
            .iter()
            .find(|(c, _)| *c == control)
            .map(|(_, keys)| keys.clone())
            .unwrap_or_default()
    }

    #[test]
    fn prompts_get_the_keys_that_drive_each_control() {
        use mivc_core::pad::PadControl as C;
        let bound = bound_keys_of(&default_bindings());
        // Issue #62: the prompts named the stand-in pad's keys (Y, X, C, F, ...)
        // while mouse & keyboard reads these.
        assert_eq!(keys_of(&bound, C::Y), vec![b'E']);
        assert_eq!(keys_of(&bound, C::X), vec![0x20]);
        assert_eq!(keys_of(&bound, C::A), vec![0x10, 0x0D]);
        assert_eq!(keys_of(&bound, C::Right), vec![b'G', 0x27]);
        assert_eq!(keys_of(&bound, C::LeftStick), vec![0x11]);
        assert_eq!(keys_of(&bound, C::RightStick), vec![b'C']);
        assert_eq!(keys_of(&bound, C::LeftShoulder), vec![0x09, 0x05]);
        // Custom non-mouse trigger binds lead the list so on-screen prompts show the rebound key before hard LMB/RMB.
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![b'X', 0x01]);
        assert_eq!(keys_of(&bound, C::LeftTrigger), vec![b'Z', 0x02]);
        assert_eq!(keys_of(&bound, C::LeftStickUp), vec![b'W']);
        // Right Stick keyboard directions map to I/K/J/L so minigame prompts render matching key-caps.
        assert_eq!(keys_of(&bound, C::RightStickUp), vec![b'I']);
        assert_eq!(keys_of(&bound, C::RightStickDown), vec![b'K']);
        assert_eq!(keys_of(&bound, C::RightStickLeft), vec![b'J']);
        assert_eq!(keys_of(&bound, C::RightStickRight), vec![b'L']);
    }

    #[test]
    fn a_key_bound_twice_to_one_control_is_listed_once() {
        use mivc_core::pad::PadControl as C;
        let mut cfg = default_bindings();
        cfg.buttons.push((b'E', Y));
        cfg.right_trigger_vk = 0x01;
        let bound = bound_keys_of(&cfg);
        assert_eq!(keys_of(&bound, C::Y), vec![b'E']);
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

    #[test]
    fn vk_name_round_trips_with_parse_vk() {
        for vk in [
            b'W', b'E', b'0', b'9', 0x20, 0x10, 0x11, 0x12, 0x09, 0x0D, 0x1B, 0x08, 0x25, 0x26,
            0x27, 0x28, 0x14, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x70, 0x7B, 0x60, 0x69, 0xBD,
            0xBB, 0xBC, 0xBE, 0xBF, 0xBA, 0xDB, 0xDD, 0xDC, 0xC0, 0xDE,
        ] {
            let name = vk_name(vk);
            assert_eq!(parse_vk(&name), Some(vk), "round-trip failed for {vk:#x} ({name})");
        }
    }

    #[test]
    fn upsert_ini_key_preserves_comments_and_deduplicates_aliases() {
        let raw = "# User comment\n[Controls]\na = Shift\nsensitivity = 1.5\njump = Space\n";
        let updated = upsert_ini_key(raw, "sprint", &["a"], "Ctrl");
        assert!(updated.contains("# User comment"));
        assert!(updated.contains("[Controls]"));
        assert!(updated.contains("sprint = Ctrl"));
        assert!(!updated.contains("a = Shift"));
        assert!(updated.contains("sensitivity = 1.5"));
        let parsed = parse_ini_text(&updated);
        assert_eq!(parsed.get("sprint").map(String::as_str), Some("Ctrl"));
        assert!(!parsed.contains_key("a"));
    }

    #[test]
    fn unbound_value_clears_control_binding() {
        let map = parse_ini_text("jump = none\nsprint = unbound\nshoot_key = none\n");
        let b = build_bindings(&map);
        assert!(!b.buttons.iter().any(|&(_, bit)| bit == X));
        assert!(!b.buttons.iter().any(|&(vk, bit)| bit == A && vk == 0x10));
        assert_eq!(b.right_trigger_vk, 0);
    }

    #[test]
    fn focus_presses_ls_and_rs_and_mouse4_override_suppresses_default_lb() {
        // Default: CapsLock presses LS + RS, while Mouse4 keeps default LB.
        let def = build_bindings(&HashMap::new());
        assert_eq!(eval_buttons(&def, &[ks(0x14)], 0, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&def, &[], MB_X1, false, false, false), LEFT_SHOULDER);

        // Rebound to Mouse4: Mouse4 presses LS + RS only (does not also trigger LB).
        let map = parse_ini_text("focus = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), LEFT_STICK | RIGHT_STICK);
        assert_eq!(eval_buttons(&b, &[], MB_X2, false, false, false), RIGHT_SHOULDER);
        assert_eq!(parse_vk("Mouse4"), Some(0x05));
        assert_eq!(parse_vk("Mouse5"), Some(0x06));
        assert_eq!(vk_name(0x05), "Mouse4");
        assert_eq!(vk_name(0x06), "Mouse5");
    }

    #[test]
    fn melee_alias_and_mouse_button_trigger_binds() {
        assert_eq!(parse_vk("Mouse1"), Some(0x01));
        assert_eq!(parse_vk("LMB"), Some(0x01));
        assert_eq!(parse_vk("Mouse2"), Some(0x02));
        assert_eq!(vk_name(0x01), "Mouse1");
        assert_eq!(vk_name(0x02), "Mouse2");
        // `melee = Mouse4`: Mouse4 presses B (unarmed melee), not the LB fallback.
        let map = parse_ini_text("melee = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), B);
        // `rt = Mouse4`: Mouse4 is claimed by the trigger, no LB fallback.
        let map = parse_ini_text("rt = Mouse4\n");
        let b = build_bindings(&map);
        assert_eq!(b.right_trigger_vk, 0x05);
        assert_eq!(eval_buttons(&b, &[], MB_X1, false, false, false), 0);
        assert_eq!(
            bound_keys_of(&b).into_iter().find(|(c, _)| *c == mivc_core::pad::PadControl::RightTrigger).unwrap().1,
            vec![0x05]
        );
    }

    #[test]
    fn rdr2_gtav_hybrid_kbm_keybinds_and_prompts_match() {
        let b = build_bindings(&HashMap::new());
        // Y: F/E, B: R, crouch LS: LCtrl, look behind RS: C/MMB, sprint A: LShift, jump X: Space, cover RB: Q, map: M
        assert_eq!(eval_buttons(&b, &[ks(b'E')], 0, false, false, false), Y);
        assert_eq!(eval_buttons(&b, &[ks(b'R')], 0, false, false, false), B);
        assert_eq!(eval_buttons(&b, &[ks(b'F')], 0, false, false, false), Y);
        assert_eq!(eval_buttons(&b, &[ks(0xA2)], 0, false, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'C')], 0, false, false, false), RIGHT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(0xA0)], 0, false, false, false), A);
        assert_eq!(eval_buttons(&b, &[ks(b'G')], 0, false, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'M')], 0, false, false, false), VIEW);
        assert_eq!(b.walk_vks, vec![0xA4]);
        assert_eq!(b.focus_vks, vec![0x14]);
        assert_eq!(b.right_stick_mouse_vk, 0xA5);
        assert_eq!(b.horn_vks, vec![b'E']);
        assert_eq!(b.radio_vks, vec![b'Q']);
        assert_eq!(b.headlights_vks, vec![b'H']);

        let bound = bound_keys_of(&b);
        use mivc_core::pad::PadControl as C;
        assert_eq!(keys_of(&bound, C::A), vec![0xA0, 0x0D]);
        assert_eq!(keys_of(&bound, C::B), vec![b'R', 0x08]);
        assert_eq!(keys_of(&bound, C::X), vec![0x20]);
        assert_eq!(keys_of(&bound, C::Y), vec![b'F', b'E']);
        assert_eq!(keys_of(&bound, C::LeftStick), vec![0xA2]);
        assert_eq!(keys_of(&bound, C::RightStick), vec![b'C', 0x04]);
        assert_eq!(keys_of(&bound, C::LeftTrigger), vec![0x02]);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![0x01]);
        assert_eq!(keys_of(&bound, C::RightStickUp), vec![b'I']);
        assert_eq!(keys_of(&bound, C::RightStickDown), vec![b'K']);
        assert_eq!(keys_of(&bound, C::RightStickLeft), vec![b'J']);
        assert_eq!(keys_of(&bound, C::RightStickRight), vec![b'L']);
        assert_eq!(b.minigame_vks, vec![b'G']);
    }

    #[test]
    fn controls_section_overrides_subsections_and_prompts_follow_rebinds() {
        let ini = "[Controls]\nls = X\ny = E,F\nrt = G\n[OnFoot]\nmelee = MouseLeft\n[Melee]\nstrike = K\n";
        let map = parse_ini_text(ini);
        assert_eq!(map.get("ls").map(String::as_str), Some("X"));
        assert_eq!(map.get("melee").map(String::as_str), Some("MouseLeft"));
        let b = build_bindings(&map);
        assert_eq!(eval_buttons(&b, &[ks(b'X')], 0, false, false, false), LEFT_STICK);
        let bound = bound_keys_of(&b);
        use mivc_core::pad::PadControl as C;
        assert_eq!(keys_of(&bound, C::LeftStick), vec![b'X']);
        assert_eq!(keys_of(&bound, C::Y), vec![b'E', b'F']);
        assert_eq!(keys_of(&bound, C::RightTrigger), vec![b'G', 0x01]);
    }

    #[test]
    fn wheel_tab_and_shop_keys_replace_their_own_action_only_there() {
        let b = build_bindings(&HashMap::new());
        let run = |keys: &[KeyState], mb: u32, wheel: bool, shop: bool| -> u32 {
            let mut buttons = eval_buttons(&b, keys, mb, false, false, false);
            apply_menu_keys(&b, keys, mb, wheel, shop, &mut buttons);
            buttons
        };
        // R reloads and the middle button looks behind, except in the weapon wheel.
        assert_eq!(run(&[ks(b'R')], 0, false, false), B);
        assert_eq!(run(&[], MB_MIDDLE, false, false), RIGHT_STICK);
        assert_eq!(run(&[ks(0x09), ks(b'R')], 0, true, false), LEFT_SHOULDER | RIGHT_SHOULDER);
        assert_eq!(run(&[ks(0x09)], MB_MIDDLE, true, false), LEFT_SHOULDER | RIGHT_SHOULDER);
        // In a shop or garage: Q / E page the tabs, Esc backs out instead of pausing.
        assert_eq!(run(&[ks(b'Q')], 0, false, true), LEFT_SHOULDER);
        assert_eq!(run(&[ks(b'E')], 0, false, true), RIGHT_SHOULDER);
        assert_eq!(run(&[ks(0x1B)], 0, false, true), B);
        assert_eq!(run(&[ks(0x08)], 0, false, true), B);
        // Elsewhere E and F interact / enter (Y), Q takes cover (RB), Esc pauses.
        assert_eq!(run(&[ks(b'E')], 0, false, false), Y);
        assert_eq!(run(&[ks(b'F')], 0, false, false), Y);
        assert_eq!(run(&[ks(b'Q')], 0, false, false), RIGHT_SHOULDER);
        assert_eq!(run(&[ks(0x1B)], 0, false, false), MENU);
        // LCtrl crouches (LS), C looks behind (RS), CapsLock is the ability (LS + RS).
        assert_eq!(run(&[ks(0xA2)], 0, false, false), LEFT_STICK);
        assert_eq!(run(&[ks(b'C')], 0, false, false), RIGHT_STICK);
        assert_eq!(run(&[ks(0x14)], 0, false, false), LEFT_STICK | RIGHT_STICK);
        // Driving: LCtrl does not honk, E is the horn (L3), F still exits (Y).
        assert_eq!(eval_buttons(&b, &[ks(0xA2)], 0, true, false, false), 0);
        assert_eq!(eval_buttons(&b, &[ks(b'E')], 0, true, false, false), LEFT_STICK);
        assert_eq!(eval_buttons(&b, &[ks(b'F')], 0, true, false, false), Y);
    }

    #[test]
    fn driving_space_maps_to_a_handbrake_without_on_foot_binding() {
        let cfg = default_bindings();
        let buttons = eval_buttons(&cfg, &[ks(0x20)], 0, true, false, false);
        assert_ne!(buttons & A, 0, "Space should press A handbrake while driving");
        assert_eq!(buttons & X, 0, "Space must not also trigger on-foot X binding");
    }

    #[test]
    fn driving_rmb_does_not_strobe_lb_while_lmb_fires_rb() {
        let cfg = default_bindings();
        let (mut buttons, mut lt, mut rt, mut ly) = (0u32, 1.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_RIGHT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(buttons & LEFT_SHOULDER, 0, "RMB must not press LB while driving");
        assert_eq!(lt, 0.0, "RMB must not apply brake trigger in keyboard driving");

        apply_driving_overrides(&cfg, &[], MB_LEFT, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_ne!(buttons & RIGHT_SHOULDER, 0, "LMB should press RB while driving");

        let mut wheel_buttons = 0u32;
        apply_driving_overrides(&cfg, &[], MB_LEFT, true, false, &mut wheel_buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!(
            wheel_buttons & RIGHT_SHOULDER,
            0,
            "LMB must not press RB while the radial wheel is open"
        );

        // In Cinematic Camera, RMB / LMB stay LT / RT for Auto Drive speed controls.
        let (mut cin_buttons, mut cin_lt, mut cin_rt, mut cin_ly) = (0u32, 1.0, 1.0, 0.0);
        apply_driving_overrides(&cfg, &[], MB_LEFT | MB_RIGHT, false, true, &mut cin_buttons, &mut cin_lt, &mut cin_rt, &mut cin_ly);
        assert_eq!((cin_buttons, cin_lt, cin_rt), (0, 1.0, 1.0));
    }

    #[test]
    fn driving_preserves_gas_brake_and_motorcycle_lean() {
        let cfg = default_bindings();
        let keys = [ks(b'W'), ks(0xA0)];
        let mut buttons = eval_buttons(&cfg, &keys, 0, true, false, false);
        let (mut lt, mut rt, mut ly) = (0.0, 0.0, 0.0);
        apply_driving_overrides(&cfg, &keys, 0, false, false, &mut buttons, &mut lt, &mut rt, &mut ly);
        assert_eq!((lt, rt, ly), (0.0, 1.0, 1.0));
        assert_eq!(buttons & A, 0, "Shift lean should suppress on-foot A binding");
    }

    #[test]
    fn driving_handbrake_sends_a_normally_and_yields_to_x_in_cinematic_mode() {
        let mut cfg = default_bindings();
        cfg.buttons.push((b'K', X));
        let space = [ks(0x20)];
        // On foot: Space remains X.
        assert_eq!(eval_buttons(&cfg, &space, 0, false, false, false), X);
        // Normal driving: Space becomes A (Handbrake) and suppresses X.
        assert_eq!(eval_buttons(&cfg, &space, 0, true, false, false), A);
        // Normal driving with secondary X key held simultaneously: keeps both A and X.
        let space_and_k = [ks(0x20), ks(b'K')];
        assert_eq!(eval_buttons(&cfg, &space_and_k, 0, true, false, false), A | X);
        // Cinematic camera in vehicle: Space yields back to X (Enable Auto Drive).
        assert_eq!(eval_buttons(&cfg, &space, 0, true, true, false), X);
        // Mouse4 bound to handbrake: stays LB on foot, pulls pure handbrake (A) while driving.
        let mut mb_cfg = default_bindings();
        mb_cfg.handbrake_vk = 0x05;
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, false, false, false), LEFT_SHOULDER);
        assert_eq!(eval_buttons(&mb_cfg, &[], MB_X1, true, false, false), A);
    }

    #[test]
    fn auto_center_mode_parses_all_aliases_and_normalizes_right_stick() {
        assert_eq!(AutoCenterMode::parse("auto"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("pc"), Some(AutoCenterMode::Auto));
        assert_eq!(AutoCenterMode::parse("0"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("off"), Some(AutoCenterMode::Off));
        assert_eq!(AutoCenterMode::parse("1"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::parse("true"), Some(AutoCenterMode::On));
        assert_eq!(AutoCenterMode::parse("invalid"), None);

        assert_eq!(normalize_unit_circle(1.0, 0.0), (1.0, 0.0));
        let (dx, dy) = normalize_unit_circle(1.0, 1.0);
        assert!((dx.hypot(dy) - 1.0).abs() < 1e-5);
    }

    static CAPTURE_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[cfg(windows)]
    #[test]
    fn syskeydown_f10_releases_mouse_capture_without_releasing_on_other_syskeys() {
        use windows_sys::Win32::UI::WindowsAndMessaging as wm;

        let _guard = CAPTURE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        struct Reset {
            captured: bool,
            registered: bool,
            menu_open: bool,
            menu_capture: u8,
        }
        impl Drop for Reset {
            fn drop(&mut self) {
                CAPTURED.store(self.captured, Ordering::Relaxed);
                REGISTERED.store(self.registered, Ordering::Relaxed);
                crate::settings::set_menu_open_for_test(self.menu_open);
                MENU_CAPTURE.store(self.menu_capture, Ordering::Relaxed);
                MOUSE_BUTTONS.store(0, Ordering::Relaxed);
                RIGHT_STICK_MOUSE_ACTIVE.store(false, Ordering::Relaxed);
            }
        }
        let _reset = Reset {
            captured: CAPTURED.load(Ordering::Relaxed),
            registered: REGISTERED.load(Ordering::Relaxed),
            menu_open: crate::settings::is_open(),
            menu_capture: MENU_CAPTURE.load(Ordering::Relaxed),
        };

        // Mark Raw Input already registered so handle_window_message exercises
        // the WM_SYSKEYDOWN / WM_KEYDOWN / re-capture lifecycle with a null HWND.
        REGISTERED.store(true, Ordering::Relaxed);
        crate::settings::set_menu_open_for_test(false);
        MENU_CAPTURE.store(MENU_CAP_IDLE, Ordering::Relaxed);
        CAPTURED.store(true, Ordering::Relaxed);
        let hwnd = std::ptr::null_mut();

        // Non-F10 system key (VK_MENU / Alt) must leave capture intact.
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x12, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        // Windows delivers F10 via WM_SYSKEYDOWN: releases capture and arms handoff.
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x79, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_F10_PENDING);

        // Mouse motion before the 8 ms poll thread opens the menu must not re-capture early.
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Once the menu opens, the handoff promotes to MENU_CAP_OPEN while staying released.
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_OPEN);

        // Closing the menu by any route restores mouse capture on the next mouse event.
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(mouse_captured());
        assert_eq!(MENU_CAPTURE.load(Ordering::Relaxed), MENU_CAP_IDLE);

        // If capture was already off before F10 (e.g. F6), opening/closing does not hijack it.
        CAPTURED.store(false, Ordering::Relaxed);
        assert!(!handle_window_message(hwnd, wm::WM_KEYDOWN, 0x79, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());

        // Losing focus while the menu is open cancels pending re-capture.
        CAPTURED.store(true, Ordering::Relaxed);
        assert!(!handle_window_message(hwnd, wm::WM_SYSKEYDOWN, 0x79, 0));
        crate::settings::set_menu_open_for_test(true);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!handle_window_message(hwnd, wm::WM_KILLFOCUS, 0, 0));
        crate::settings::set_menu_open_for_test(false);
        assert!(!handle_window_message(hwnd, wm::WM_MOUSEMOVE, 0, 0));
        assert!(!mouse_captured());
    }

    #[test]
    fn minigame_toggle_cycles_on_edge_and_auto_clears_on_vehicle_exit() {
        let mode = AtomicBool::new(false);
        let was_down = AtomicBool::new(false);
        let last_driver = AtomicBool::new(false);

        // Rising edge toggles ON while in driver seat; holding keeps it ON.
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, true));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, true));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, false));

        // Second rising edge toggles OFF.
        assert!(!update_minigame_toggle(&mode, &was_down, &last_driver, true, true));
        assert!(!update_minigame_toggle(&mode, &was_down, &last_driver, true, false));

        // Toggle ON while hotwiring inside vehicle, then exit vehicle -> auto-clears cleanly.
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, true));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, false));
        assert!(!update_minigame_toggle(&mode, &was_down, &last_driver, false, false));

        // On foot: stays ON across polls for lockpicking/hacking until toggled off,
        // and auto-clears upon entering the driver seat so driving controls aren't hijacked.
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, false, true));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, false, false));
        assert!(!update_minigame_toggle(&mode, &was_down, &last_driver, true, false));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, true));
        assert!(update_minigame_toggle(&mode, &was_down, &last_driver, true, false));
        assert!(!update_minigame_toggle(&mode, &was_down, &last_driver, false, false));
    }

    #[test]
    fn virtual_right_stick_holds_position_and_clamps_360_sweeps() {
        let mut vs = VirtualRightStick::default();
        // Move to 3 o'clock (positive X): holds steady when dx == 0, dy == 0.
        let (x1, y1) = vs.step(100.0, 0.0, 1.0, false, false);
        assert!(x1 > 0.4 && x1 < 0.5 && y1.abs() < 1e-6);
        let (x2, y2) = vs.step(0.0, 0.0, 1.0, false, false);
        assert_eq!((x2, y2), (x1, y1), "must hold position when mouse stops");

        // Large diagonal sweep clamps to unit circle without windup.
        let (x3, y3) = vs.step(500.0, -500.0, 1.0, false, false);
        assert!((x3.hypot(y3) - 1.0).abs() < 1e-5);
        assert!(x3 > 0.0 && y3 > 0.0);

        // Moving left immediately pulls back inward (no overshoot windup).
        let (x4, _) = vs.step(-100.0, 0.0, 1.0, false, false);
        assert!(x4 < x3);

        // Radial menu mode scales responsively and resets cleanly on exit.
        vs.reset();
        let (rx, ry) = vs.step(0.0, -100.0, 1.0, false, true);
        assert!(rx.abs() < 1e-6 && (ry - 0.6).abs() < 1e-5);
        vs.reset();
        assert!(!vs.active && vs.x == 0.0 && vs.y == 0.0);
    }

    #[test]
    fn hotwire_dual_trigger_bumper_and_altgr_minigame_translation() {
        let cfg = build_bindings(&HashMap::new());
        // On foot / Minigame Mode: dual-bumper Tab+Q and M4+M5 both emit LB | RB.
        assert_eq!(
            eval_buttons(&cfg, &[ks(0x09), ks(b'Q')], 0, false, false, true),
            LEFT_SHOULDER | RIGHT_SHOULDER
        );
        assert_eq!(
            eval_buttons(&cfg, &[], MB_X1 | MB_X2, false, false, true),
            LEFT_SHOULDER | RIGHT_SHOULDER
        );
        // Normal driving: unclaimed X presses Xbox X while Space stays Handbrake (A).
        assert_eq!(
            eval_buttons(&cfg, &[ks(0x20), ks(b'X')], 0, true, false, false),
            A | X
        );
        // European AltGr (RAlt + synthetic LCtrl) during right_stick_mouse hold must not press LS.
        assert_eq!(
            eval_buttons_with_opts(&cfg, &[ks(0xA5), ks(0xA2)], 0, false, false, true, true),
            0
        );
        // Right stick keyboard rebind follows controls.ini and updates bound_keys().
        let custom = build_bindings(&parse_ini_text("right_stick_up = Num8\nminigame_mode = B\n"));
        assert_eq!(custom.right_stick_up, 0x68);
        assert_eq!(custom.minigame_vks, vec![b'B']);
        assert_eq!(
            keys_of(&bound_keys_of(&custom), mivc_core::pad::PadControl::RightStickUp),
            vec![0x68]
        );

        // Conflict guards: claiming I/K/J/L or G for other actions clears the overlapping defaults.
        let claimed = build_bindings(&parse_ini_text(
            "sprint = I\nwheel_tab = G\n",
        ));
        assert_eq!(claimed.right_stick_up, 0);
        assert_eq!(claimed.right_stick_down, b'K');
        assert!(claimed.minigame_vks.is_empty());
        assert!(keys_of(&bound_keys_of(&claimed), mivc_core::pad::PadControl::RightStickUp).is_empty());
    }

    #[test]
    fn mnk_pad_minigame_mode_handles_triggers_and_circular_sticks() {
        let _guard = CAPTURE_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        struct Reset {
            captured: bool,
            mb: u32,
            minigame: bool,
            was_down: bool,
            last_driver: bool,
            raw_dx: i32,
            raw_dy: i32,
        }
        impl Drop for Reset {
            fn drop(&mut self) {
                CAPTURED.store(self.captured, Ordering::Relaxed);
                MOUSE_BUTTONS.store(self.mb, Ordering::Relaxed);
                MINIGAME_MODE.store(self.minigame, Ordering::Relaxed);
                MINIGAME_KEY_WAS_DOWN.store(self.was_down, Ordering::Relaxed);
                LAST_DRIVER_SEAT.store(self.last_driver, Ordering::Relaxed);
                RAW_DX.store(self.raw_dx, Ordering::Relaxed);
                RAW_DY.store(self.raw_dy, Ordering::Relaxed);
                VIRTUAL_RIGHT_STICK.lock().unwrap_or_else(|e| e.into_inner()).reset();
            }
        }
        let _reset = Reset {
            captured: CAPTURED.load(Ordering::Relaxed),
            mb: MOUSE_BUTTONS.load(Ordering::Relaxed),
            minigame: MINIGAME_MODE.load(Ordering::Relaxed),
            was_down: MINIGAME_KEY_WAS_DOWN.load(Ordering::Relaxed),
            last_driver: LAST_DRIVER_SEAT.load(Ordering::Relaxed),
            raw_dx: RAW_DX.swap(0, Ordering::Relaxed),
            raw_dy: RAW_DY.swap(0, Ordering::Relaxed),
        };

        CAPTURED.store(true, Ordering::Relaxed);
        MINIGAME_MODE.store(false, Ordering::Relaxed);
        MINIGAME_KEY_WAS_DOWN.store(false, Ordering::Relaxed);
        LAST_DRIVER_SEAT.store(false, Ordering::Relaxed);

        // Press G to toggle Minigame Mode ON, then sweep mouse and hold W+D + Z+X.
        let _ = mnk_pad(&[ks(b'G')]);
        assert!(minigame_mode_active());

        RAW_DX.store(120, Ordering::Relaxed);
        RAW_DY.store(0, Ordering::Relaxed);
        let pad1 = mnk_pad(&[ks(b'W'), ks(b'D'), ks(b'Z'), ks(b'X')]);
        assert_eq!((pad1.left_trigger, pad1.right_trigger), (1.0, 1.0));
        assert!((pad1.left_x.hypot(pad1.left_y) - 1.0).abs() < 1e-5);
        assert!(pad1.right_x > 0.4 && pad1.right_y.abs() < 1e-6);

        // Mouse stops -> Right Stick holds steady; I+L keyboard override takes circular precedence
        // and resets VirtualRightStick so releasing I+L returns cleanly to center.
        let pad2 = mnk_pad(&[]);
        assert_eq!((pad2.right_x, pad2.right_y), (pad1.right_x, pad1.right_y));
        let pad3 = mnk_pad(&[ks(b'I'), ks(b'L')]);
        assert!((pad3.right_x.hypot(pad3.right_y) - 1.0).abs() < 1e-5);
        assert!(pad3.right_x > 0.6 && pad3.right_y > 0.6);
        let pad3_released = mnk_pad(&[]);
        assert_eq!((pad3_released.right_x, pad3_released.right_y), (0.0, 0.0));

        // Second G press toggles Minigame Mode OFF and resets VirtualRightStick.
        let pad4 = mnk_pad(&[ks(b'G')]);
        assert!(!minigame_mode_active());
        assert_eq!((pad4.right_x, pad4.right_y), (0.0, 0.0));
    }

    #[test]
    fn carjacking_wasd_works_out_of_the_box_in_driver_seat_with_keyboard_driving() {
        let _guard = CAPTURE_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        struct Reset {
            captured: bool,
            mb: u32,
            minigame: bool,
            was_down: bool,
            last_driver: bool,
            radio_holding: bool,
        }
        impl Drop for Reset {
            fn drop(&mut self) {
                CAPTURED.store(self.captured, Ordering::Relaxed);
                MOUSE_BUTTONS.store(self.mb, Ordering::Relaxed);
                MINIGAME_MODE.store(self.minigame, Ordering::Relaxed);
                MINIGAME_KEY_WAS_DOWN.store(self.was_down, Ordering::Relaxed);
                LAST_DRIVER_SEAT.store(self.last_driver, Ordering::Relaxed);
                RADIO_HOLDING_WHEEL.store(self.radio_holding, Ordering::Relaxed);
            }
        }
        let _reset = Reset {
            captured: CAPTURED.load(Ordering::Relaxed),
            mb: MOUSE_BUTTONS.load(Ordering::Relaxed),
            minigame: MINIGAME_MODE.load(Ordering::Relaxed),
            was_down: MINIGAME_KEY_WAS_DOWN.load(Ordering::Relaxed),
            last_driver: LAST_DRIVER_SEAT.load(Ordering::Relaxed),
            radio_holding: RADIO_HOLDING_WHEEL.load(Ordering::Relaxed),
        };

        CAPTURED.store(true, Ordering::Relaxed);
        MOUSE_BUTTONS.store(0, Ordering::Relaxed);
        MINIGAME_MODE.store(false, Ordering::Relaxed);
        MINIGAME_KEY_WAS_DOWN.store(false, Ordering::Relaxed);
        LAST_DRIVER_SEAT.store(false, Ordering::Relaxed);
        RADIO_HOLDING_WHEEL.store(false, Ordering::Relaxed);

        // Live controls.ini default (`keyboard_driving = 1`): while carjacking/pre-ignition,
        // W/A/S/D stay pure normalized Left Stick without pressing G and without LT/RT bleed.
        let down = mnk_pad_with_vehicle(&[ks(b'S')], crate::vehicle::Seat::Driver, true, false, true, false, false);
        assert_eq!((down.left_x, down.left_y, down.left_trigger), (0.0, -1.0, 0.0));

        let right = mnk_pad_with_vehicle(&[ks(b'D')], crate::vehicle::Seat::Driver, true, false, true, false, false);
        assert_eq!((right.left_x, right.left_y), (1.0, 0.0));

        let down_right = mnk_pad_with_vehicle(
            &[ks(b'S'), ks(b'D')],
            crate::vehicle::Seat::Driver,
            true,
            false,
            true,
            false,
            false,
        );
        assert!((down_right.left_x.hypot(down_right.left_y) - 1.0).abs() < 1e-5);
        assert!(down_right.left_x > 0.6 && down_right.left_y < -0.6);
        assert_eq!((down_right.left_trigger, down_right.right_trigger), (0.0, 0.0));

        let up_right = mnk_pad_with_vehicle(
            &[ks(b'W'), ks(b'D')],
            crate::vehicle::Seat::Driver,
            true,
            false,
            true,
            false,
            false,
        );
        assert!((up_right.left_x.hypot(up_right.left_y) - 1.0).abs() < 1e-5);
        assert!(up_right.left_x > 0.6 && up_right.left_y > 0.6);
        assert_eq!(up_right.right_trigger, 0.0);

        // Once ignition starts (`carjacking_or_pre_ignition = false`), normal motorcycle/car
        // driving restores `*left_y = LShift - LCtrl` so W/S gas/brake never pitch bikes.
        let drive_gas = mnk_pad_with_vehicle(&[ks(b'W')], crate::vehicle::Seat::Driver, true, false, false, false, false);
        assert_eq!((drive_gas.right_trigger, drive_gas.left_y), (1.0, 0.0));
        let drive_brake = mnk_pad_with_vehicle(&[ks(b'S')], crate::vehicle::Seat::Driver, true, false, false, false, false);
        assert_eq!((drive_brake.left_trigger, drive_brake.left_y), (1.0, 0.0));
        let moto_lean_fwd = mnk_pad_with_vehicle(&[ks(b'W'), ks(0x10)], crate::vehicle::Seat::Driver, true, false, false, false, false);
        assert_eq!((moto_lean_fwd.right_trigger, moto_lean_fwd.left_y), (1.0, 1.0));
        let moto_lean_back = mnk_pad_with_vehicle(&[ks(b'W'), ks(0x11)], crate::vehicle::Seat::Driver, true, false, false, false, false);
        assert_eq!((moto_lean_back.right_trigger, moto_lean_back.left_y), (1.0, -1.0));

        // Radio wheel Q vs R: Q opens (`LEFT`), keeps `LEFT` while held across open, then
        // after release presses `RIGHT_SHOULDER` (`RB`) inside the open radio wheel (`[Q] >`).
        let open_tap = mnk_pad_with_vehicle(&[ks(b'Q')], crate::vehicle::Seat::Driver, true, false, false, false, false);
        assert_eq!(open_tap.buttons & LEFT, LEFT);
        assert_eq!(open_tap.buttons & RIGHT_SHOULDER, 0);
        let held_open = mnk_pad_with_vehicle(&[ks(b'Q')], crate::vehicle::Seat::Driver, true, false, false, true, false);
        assert_eq!(held_open.buttons & LEFT, LEFT);
        let _released = mnk_pad_with_vehicle(&[], crate::vehicle::Seat::Driver, true, false, false, true, false);
        let next_q = mnk_pad_with_vehicle(&[ks(b'Q')], crate::vehicle::Seat::Driver, true, false, false, true, false);
        assert_eq!(next_q.buttons & RIGHT_SHOULDER, RIGHT_SHOULDER);
        assert_eq!(next_q.buttons & LEFT, 0);
        let next_r = mnk_pad_with_vehicle(&[ks(b'R')], crate::vehicle::Seat::Driver, true, false, false, true, false);
        assert_ne!(next_r.buttons & RIGHT_SHOULDER, 0);

        // Non-regression: v1.1.5 LMB unarmed melee still presses B (not X) on foot.
        let mut melee_buttons = 0u32;
        apply_lmb_melee(true, false, MB_LEFT, true, Some(true), &mut melee_buttons);
        assert_eq!(melee_buttons, B);
        assert_eq!(melee_buttons & X, 0);
    }
}
