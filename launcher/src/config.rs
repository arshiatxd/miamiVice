use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::gpu::{CpuTier, GpuTier, GpuVendor, HardwareInfo, StorageKind, VramTier};

// --- Display & Preset Enums ---

pub const FRAME_LOCK_VSYNC: u32 = 0;
pub const FRAME_LOCK_MAX_CAP: u32 = 240;
pub const FRAME_LOCK_UNLIMITED: u32 = 241;
pub const CURRENT_CONFIG_REVISION: u32 = 6;

fn default_pipeline_smooth() -> String {
    "auto".into()
}

fn default_auto() -> String {
    "auto".into()
}

fn default_legacy_config_revision() -> u32 {
    0
}

fn default_coop_mode() -> String {
    "off".into()
}

fn default_coop_name() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().chars().take(20).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Player".into())
}

fn default_coop_port() -> u16 {
    27777
}

fn default_true() -> bool {
    true
}

fn default_frame_warp_reach() -> u32 {
    0
}

/// Frame Warp reach choices the runtime accepts, in tenths of a degree (0 = Auto, 1.9).
pub const FRAME_WARP_REACH_TENTHS: [u32; 6] = [10, 15, 19, 25, 30, 40];

/// Levels below the title's texture choice the runtime streams (`MIVC_TEXTURE_DETAIL`): 0, 1 or 2.
/// The choice holds on every card; 4096 from older configs reads as one level down.
pub fn texture_detail_levels(texture_max_dim: u32) -> u8 {
    match texture_max_dim {
        0 => 0,
        1024 => 2,
        _ => 1,
    }
}

/// Snaps `tenths` to the nearest of [`FRAME_WARP_REACH_TENTHS`] (0 stays Auto).
pub fn snap_frame_warp_reach(tenths: u32) -> u32 {
    if tenths == 0 {
        return 0;
    }
    FRAME_WARP_REACH_TENTHS.iter().copied().min_by_key(|v| v.abs_diff(tenths)).unwrap_or(19)
}

/// The runtime's `frame_warp_reach` text for `tenths` (0 = Auto, 1.9).
pub fn frame_warp_reach_text(tenths: u32) -> &'static str {
    match snap_frame_warp_reach(tenths) {
        10 => "1.0",
        15 => "1.5",
        25 => "2.5",
        30 => "3.0",
        40 => "4.0",
        _ => "1.9",
    }
}

/// Accepts legacy `bool` (`false -> Off`, `true -> On`) or `TriState` strings (`auto`, `off`, `on`).
fn deserialize_tristate_or_bool<'de, D>(deserializer: D) -> Result<TriState, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawVal {
        Bool(bool),
        State(TriState),
    }
    match RawVal::deserialize(deserializer)? {
        RawVal::Bool(false) => Ok(TriState::Off),
        RawVal::Bool(true) => Ok(TriState::On),
        RawVal::State(s) => Ok(s),
    }
}

fn default_nr_scale() -> u32 {
    100
}

fn default_ps_input_mode() -> String {
    "auto".into()
}

fn default_ds_trigger_strength() -> String {
    "strong".into()
}

fn default_ds_lightbar_mode() -> String {
    "dynamic".into()
}

fn default_ds_lightbar_rgb() -> [u8; 3] {
    [0, 120, 255]
}

fn default_ds_lightbar_brightness() -> u8 {
    100
}

fn default_launcher_lang() -> String {
    "auto".into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TriState {
    #[default]
    Auto,
    Off,
    On,
}

impl TriState {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Off, Self::On];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::On => "On",
        }
    }

    pub fn env_flag(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Off => Some("0"),
            Self::On => Some("1"),
        }
    }
}

pub fn frame_lock_label(val: u32) -> String {
    if val == FRAME_LOCK_VSYNC {
        "V-Sync (Display Sync)".into()
    } else if val > FRAME_LOCK_MAX_CAP {
        "Unlimited (Unlocked)".into()
    } else {
        format!("{val} FPS")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HardwarePreset {
    XboxSeriesX,
    XboxSeriesS,
    #[serde(alias = "MaxFps")]
    LowMaxFps,
    Medium,
    High,
    Ultra,
    Custom,
}

impl HardwarePreset {
    pub const ALL: [Self; 7] = [
        Self::XboxSeriesX,
        Self::XboxSeriesS,
        Self::LowMaxFps,
        Self::Medium,
        Self::High,
        Self::Ultra,
        Self::Custom,
    ];
    /// What the Graphics Preset row offers with the console presets.
    pub const CONSOLE: [Self; 3] = [Self::XboxSeriesX, Self::XboxSeriesS, Self::Custom];
    /// What it offers with the PC presets.
    pub const PC: [Self; 5] = [Self::LowMaxFps, Self::Medium, Self::High, Self::Ultra, Self::Custom];

    /// One of the PC presets (Low to Ultra).
    pub fn is_pc(self) -> bool {
        matches!(self, Self::LowMaxFps | Self::Medium | Self::High | Self::Ultra)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::XboxSeriesX => "Xbox Series X",
            Self::XboxSeriesS => "Xbox Series S",
            Self::LowMaxFps => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Ultra => "Ultra",
            Self::Custom => "Custom",
        }
    }

    pub fn short_label(self) -> &'static str {
        self.label()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DisplayMode {
    Borderless,
    Windowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayResolution {
    pub width: u32,
    pub height: u32,
}

impl DisplayResolution {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }

    pub const fn dims(self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn env_str(self) -> String {
        format!("{}x{}", self.width, self.height)
    }

    pub fn label(self) -> String {
        let tag = match (self.width, self.height) {
            (640, 480) => "480p 4:3",
            (854, 480) => "480p",
            (1280, 720) => "720p",
            (1600, 900) => "900p",
            (1920, 1080) => "1080p",
            (2560, 1440) => "1440p",
            (3840, 2160) => "4K UHD",
            (w, h) => {
                return format!("{w}x{h}");
            }
        };
        format!("{}x{} ({tag})", self.width, self.height)
    }
}

impl Default for DisplayResolution {
    fn default() -> Self {
        Self {
            width: 1920,
            height: 1080,
        }
    }
}

impl Serialize for DisplayResolution {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("{}x{}", self.width, self.height))
    }
}

impl<'de> Deserialize<'de> for DisplayResolution {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Str(String),
            Pair { width: u32, height: u32 },
        }
        match Repr::deserialize(deserializer)? {
            Repr::Pair { width, height } => Ok(Self {
                width: width.max(640),
                height: height.max(480),
            }),
            Repr::Str(s) => {
                let t = s.trim();
                let res = match t {
                    "R480p" | "480p" => Self::new(854, 480),
                    "R720p" | "720p" => Self::new(1280, 720),
                    "R900p" | "900p" => Self::new(1600, 900),
                    "R1080p" | "1080p" => Self::new(1920, 1080),
                    "R1440p" | "1440p" => Self::new(2560, 1440),
                    "R4k" | "4k" | "4K" => Self::new(3840, 2160),
                    _ => {
                        if let Some((w, h)) = t.split_once(['x', 'X'])
                            && let (Ok(pw), Ok(ph)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>())
                        {
                            Self::new(pw.max(640), ph.max(480))
                        } else {
                            Self::default()
                        }
                    }
                };
                Ok(res)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpscalerChoice {
    Auto,
    NvidiaDlss,
    AmdFsr,
    IntelXess,
    Native,
}

impl UpscalerChoice {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::NvidiaDlss,
        Self::AmdFsr,
        Self::IntelXess,
        Self::Native,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (DLSS / FSR)",
            Self::NvidiaDlss => "NVIDIA DLSS",
            Self::AmdFsr => "AMD FidelityFX FSR",
            Self::IntelXess => "Intel XeSS",
            Self::Native => "Title Native",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpscaleQuality {
    Quality,
    Balanced,
    Performance,
    DlaaNative,
}

impl UpscaleQuality {
    pub const ALL: [Self; 4] = [
        Self::Quality,
        Self::Balanced,
        Self::Performance,
        Self::DlaaNative,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Quality => "Quality (67%)",
            Self::Balanced => "Balanced (58%)",
            Self::Performance => "Performance (50%)",
            Self::DlaaNative => "DLAA / Native (100%)",
        }
    }

    /// Returns the numeric internal resolution scale factor for the runtime.
    pub fn scale_arg(self) -> &'static str {
        match self {
            Self::Quality => "0.67",
            Self::Balanced => "0.58",
            Self::Performance => "0.50",
            Self::DlaaNative => "1.0",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameGenChoice {
    Off,
    Auto,
    DlssFg,
    Fsr3,
    Mvfg,
    XessFg,
}

impl FrameGenChoice {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Auto,
        Self::DlssFg,
        Self::Fsr3,
        Self::XessFg,
        Self::Mvfg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto (Smart Select)",
            Self::DlssFg => "NVIDIA DLSS FG (max 4x)",
            Self::Fsr3 => "AMD FSR 3 FG (2x)",
            Self::Mvfg => "MiamiVice MVFG (2x-8x)",
            Self::XessFg => "Intel XeSS FG (2x-4x)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedFrameGen {
    pub active: bool,
    pub engine_name: &'static str,
    pub engine_arg: &'static str,
    pub effective_mult: u32,
    pub max_mult: u32,
    pub conflict_warning: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VendorCacheMode {
    AutoDetect,
    Nvidia,
    Amd,
}

impl VendorCacheMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::AutoDetect => "Auto-Detect GPU",
            Self::Nvidia => "NVIDIA Cache (Wave32)",
            Self::Amd => "AMD Cache (Wave64)",
        }
    }

    pub fn resolve(self, hw: &HardwareInfo) -> GpuVendor {
        match self {
            Self::Nvidia => GpuVendor::Nvidia,
            Self::Amd => GpuVendor::Amd,
            Self::AutoDetect => match hw.vendor {
                GpuVendor::Amd => GpuVendor::Amd,
                _ => GpuVendor::Nvidia,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlsMode {
    Auto,
    GamepadOnly,
    KeyboardMouse,
}

impl ControlsMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Both (Controller + KB/M)",
            Self::GamepadOnly => "Controller Only",
            Self::KeyboardMouse => "Keyboard & Mouse Only",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BindTrigger {
    #[default]
    Press,
    Hold,
    Tap,
}

impl BindTrigger {
    pub const ALL: [Self; 3] = [Self::Press, Self::Tap, Self::Hold];

    pub fn label(self) -> &'static str {
        match self {
            Self::Press => "Press",
            Self::Tap => "Tap",
            Self::Hold => "Hold",
        }
    }

    pub fn format_token(self, token: &str) -> String {
        let t = token.trim();
        if t.is_empty() {
            return String::new();
        }
        match self {
            Self::Press => t.to_owned(),
            Self::Tap => format!("tap:{t}"),
            Self::Hold => format!("hold:{t}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
/// Stores primary/secondary bindings and independent Press/Tap/Hold trigger modes.
pub struct ActionBind {
    pub primary: String,
    pub secondary: String,
    pub trigger: BindTrigger,
    pub secondary_trigger: BindTrigger,
}

impl ActionBind {
    /// Creates an action bind initialized with primary, secondary, and trigger mode.
    pub fn new(primary: &str, secondary: &str, trigger: BindTrigger) -> Self {
        Self {
            primary: primary.to_owned(),
            secondary: secondary.to_owned(),
            trigger,
            secondary_trigger: if secondary.is_empty() { BindTrigger::Press } else { trigger },
        }
    }

    /// Formats primary and secondary keys with their trigger prefixes for controls.ini.
    pub fn to_ini_value(&self) -> String {
        let mut parts = Vec::new();
        let p = self.trigger.format_token(&self.primary);
        if !p.is_empty() {
            parts.push(p);
        }
        let s = self.secondary_trigger.format_token(&self.secondary);
        if !s.is_empty() {
            parts.push(s);
        }
        parts.join(",")
    }
}

// --- Multi-Context Controls ---
/// Input context categories matching controller and KB/M schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindContext {
    OnFoot,
    Aiming,
    Melee,
    LandWaterVehicles,
    Aircraft,
    CameraMenu,
}

impl BindContext {
    /// Every context, for the controller diagram's pages.
    pub const ALL: [Self; 6] = [
        Self::OnFoot,
        Self::Aiming,
        Self::Melee,
        Self::LandWaterVehicles,
        Self::Aircraft,
        Self::CameraMenu,
    ];

    /// The keyboard and mouse table's tabs. Melee and Aircraft are not listed:
    /// the game reads no separate keys for them (punch is a row under On Foot).
    pub const KBM: [Self; 4] = [
        Self::OnFoot,
        Self::Aiming,
        Self::LandWaterVehicles,
        Self::CameraMenu,
    ];

    /// Returns display title for this context tab.
    pub fn label(self) -> &'static str {
        match self {
            Self::OnFoot => "On Foot",
            Self::Aiming => "Aiming",
            Self::Melee => "Melee",
            Self::LandWaterVehicles => "Land / Water Vehicles",
            Self::Aircraft => "Aircraft",
            Self::CameraMenu => "Camera & Menus",
        }
    }
}

/// Multi-context keyboard/mouse actions and custom controller button overrides.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContextActionMap {
    pub move_forward: ActionBind,
    pub move_back: ActionBind,
    pub move_left: ActionBind,
    pub move_right: ActionBind,
    pub sprint: ActionBind,
    pub jump: ActionBind,
    pub crouch_stealth: ActionBind,
    pub enter_vehicle: ActionBind,
    pub interact: ActionBind,
    pub cover: ActionBind,
    pub reload: ActionBind,
    pub melee: ActionBind,
    pub holster: ActionBind,
    pub waink_app: ActionBind,
    pub radio_menu: ActionBind,
    pub quick_nav: ActionBind,
    pub partner_menu: ActionBind,
    pub rest: ActionBind,
    pub detonate_explosives: ActionBind,
    pub cellphone: ActionBind,
    pub drive_accel: ActionBind,
    pub drive_brake: ActionBind,
    pub steer_left: ActionBind,
    pub steer_right: ActionBind,
    pub handbrake: ActionBind,
    pub horn: ActionBind,
    pub radio_wheel: ActionBind,
    pub look_behind_veh: ActionBind,
    pub veh_aim_npc: ActionBind,
    pub veh_fire_driveby: ActionBind,
    pub veh_duck: ActionBind,
    pub veh_headlights: ActionBind,
    pub fire: ActionBind,
    pub aim: ActionBind,
    pub weapon_wheel: ActionBind,
    pub special_ability: ActionBind,
    pub melee_strike: ActionBind,
    pub melee_block: ActionBind,
    pub melee_dodge: ActionBind,
    pub melee_grapple: ActionBind,
    pub air_throttle_up: ActionBind,
    pub air_throttle_down: ActionBind,
    pub air_yaw_left: ActionBind,
    pub air_yaw_right: ActionBind,
    pub air_landing_gear: ActionBind,
    pub air_countermeasures: ActionBind,
    pub camera_mode: ActionBind,
    pub look_behind: ActionBind,
    pub pause_menu: ActionBind,
    pub map_shortcut: ActionBind,
    pub phone: ActionBind,
    pub accept: ActionBind,
    pub back_cancel: ActionBind,
    pub walk: ActionBind,
    pub right_stick_mouse: ActionBind,
    pub wheel_tab: ActionBind,
    pub shop_prev: ActionBind,
    pub shop_next: ActionBind,
    pub shop_exit: ActionBind,
    pub scroll_weapons: bool,
    pub drive_ws_triggers: bool,
    pub vehicle_auto_center: bool,
    pub wheel_invert: bool,
    pub control_scheme: u8,
    pub controller_binds: BTreeMap<String, String>,
}

impl ContextActionMap {
    /// Constructs default multi-context keyboard/mouse and controller scheme settings.
    pub fn defaults() -> Self {
        Self {
            move_forward: ActionBind::new("W", "", BindTrigger::Press),
            move_back: ActionBind::new("S", "", BindTrigger::Press),
            move_left: ActionBind::new("A", "", BindTrigger::Press),
            move_right: ActionBind::new("D", "", BindTrigger::Press),
            sprint: ActionBind::new("LShift", "", BindTrigger::Hold),
            jump: ActionBind::new("Space", "", BindTrigger::Tap),
            crouch_stealth: ActionBind::new("LControl", "", BindTrigger::Press),
            enter_vehicle: ActionBind::new("F", "", BindTrigger::Tap),
            interact: ActionBind::new("E", "", BindTrigger::Press),
            cover: ActionBind::new("Q", "", BindTrigger::Press),
            reload: ActionBind::new("R", "", BindTrigger::Tap),
            melee: ActionBind::new("MouseLeft", "", BindTrigger::Press),
            holster: ActionBind::new("Tab", "", BindTrigger::Tap),
            waink_app: ActionBind::new("Up", "", BindTrigger::Hold),
            radio_menu: ActionBind::new("Left", "", BindTrigger::Press),
            quick_nav: ActionBind::new("Right", "", BindTrigger::Press),
            partner_menu: ActionBind::new("Down", "", BindTrigger::Press),
            rest: ActionBind::new("B", "", BindTrigger::Hold),
            detonate_explosives: ActionBind::new("G", "", BindTrigger::Press),
            cellphone: ActionBind::new("Up", "", BindTrigger::Tap),
            drive_accel: ActionBind::new("W", "MouseLeft", BindTrigger::Press),
            drive_brake: ActionBind::new("S", "Space", BindTrigger::Press),
            steer_left: ActionBind::new("A", "", BindTrigger::Press),
            steer_right: ActionBind::new("D", "", BindTrigger::Press),
            handbrake: ActionBind::new("Space", "", BindTrigger::Press),
            horn: ActionBind::new("E", "", BindTrigger::Tap),
            radio_wheel: ActionBind::new("Q", "", BindTrigger::Hold),
            look_behind_veh: ActionBind::new("C", "Mouse3", BindTrigger::Press),
            veh_aim_npc: ActionBind::new("MouseRight", "", BindTrigger::Hold),
            veh_fire_driveby: ActionBind::new("MouseLeft", "", BindTrigger::Press),
            veh_duck: ActionBind::new("X", "LControl", BindTrigger::Press),
            veh_headlights: ActionBind::new("H", "", BindTrigger::Tap),
            fire: ActionBind::new("MouseLeft", "", BindTrigger::Press),
            aim: ActionBind::new("MouseRight", "", BindTrigger::Hold),
            weapon_wheel: ActionBind::new("Tab", "", BindTrigger::Hold),
            special_ability: ActionBind::new("CapsLock", "", BindTrigger::Press),
            melee_strike: ActionBind::new("MouseLeft", "F", BindTrigger::Press),
            melee_block: ActionBind::new("Space", "Q", BindTrigger::Hold),
            melee_dodge: ActionBind::new("Space", "", BindTrigger::Tap),
            melee_grapple: ActionBind::new("G", "", BindTrigger::Press),
            air_throttle_up: ActionBind::new("W", "LShift", BindTrigger::Press),
            air_throttle_down: ActionBind::new("S", "LControl", BindTrigger::Press),
            air_yaw_left: ActionBind::new("Q", "", BindTrigger::Press),
            air_yaw_right: ActionBind::new("E", "", BindTrigger::Press),
            air_landing_gear: ActionBind::new("G", "", BindTrigger::Tap),
            air_countermeasures: ActionBind::new("X", "", BindTrigger::Press),
            camera_mode: ActionBind::new("V", "", BindTrigger::Tap),
            look_behind: ActionBind::new("C", "Mouse3", BindTrigger::Press),
            pause_menu: ActionBind::new("Escape", "P", BindTrigger::Press),
            map_shortcut: ActionBind::new("M", "", BindTrigger::Tap),
            phone: ActionBind::new("Up", "", BindTrigger::Tap),
            accept: ActionBind::new("Enter", "", BindTrigger::Press),
            back_cancel: ActionBind::new("Backspace", "", BindTrigger::Press),
            walk: ActionBind::new("LAlt", "", BindTrigger::Hold),
            right_stick_mouse: ActionBind::new("RAlt", "", BindTrigger::Hold),
            wheel_tab: ActionBind::new("R", "Mouse3", BindTrigger::Press),
            shop_prev: ActionBind::new("Q", "", BindTrigger::Press),
            shop_next: ActionBind::new("E", "", BindTrigger::Press),
            shop_exit: ActionBind::new("Escape", "", BindTrigger::Press),
            scroll_weapons: true,
            drive_ws_triggers: true,
            vehicle_auto_center: false,
            wheel_invert: false,
            control_scheme: 0,
            controller_binds: BTreeMap::new(),
        }
    }
}

impl ContextActionMap {
    /// Migrates untouched pre-1.0.9 defaults to the v3 layout while preserving custom rebinds.
    pub fn migrate_to_layout_v3(&mut self) {
        fn swap(cur: &mut ActionBind, old: ActionBind, new: &ActionBind) {
            if *cur == old {
                *cur = new.clone();
            }
        }
        let new = Self::defaults();
        swap(&mut self.crouch_stealth, ActionBind::new("LControl", "", BindTrigger::Press), &new.crouch_stealth);
        swap(&mut self.enter_vehicle, ActionBind::new("E", "", BindTrigger::Tap), &new.enter_vehicle);
        swap(&mut self.interact, ActionBind::new("G", "", BindTrigger::Press), &new.interact);
        swap(&mut self.melee, ActionBind::new("F", "", BindTrigger::Hold), &new.melee);
        swap(&mut self.horn, ActionBind::new("H", "", BindTrigger::Tap), &new.horn);
        swap(&mut self.veh_headlights, ActionBind::new("L", "", BindTrigger::Tap), &new.veh_headlights);
        swap(&mut self.look_behind_veh, ActionBind::new("C", "", BindTrigger::Press), &new.look_behind_veh);
        swap(&mut self.look_behind, ActionBind::new("C", "", BindTrigger::Press), &new.look_behind);
        swap(
            &mut self.special_ability,
            ActionBind::new("CapsLock", "Mouse3", BindTrigger::Press),
            &new.special_ability,
        );
    }

    /// Moves untouched v3 defaults to the RDR2 + GTA V hybrid PC layout
    /// (`LControl` crouch/stealth, `C, Mouse3` look behind), preserving custom rebinds.
    pub fn migrate_to_layout_v4(&mut self) {
        let new = Self::defaults();
        if self.crouch_stealth == ActionBind::new("C", "", BindTrigger::Press) {
            self.crouch_stealth = new.crouch_stealth.clone();
        }
        if self.look_behind == ActionBind::new("Mouse3", "", BindTrigger::Press) {
            self.look_behind = new.look_behind.clone();
        }
        if self.look_behind_veh == ActionBind::new("Mouse3", "", BindTrigger::Press) {
            self.look_behind_veh = new.look_behind_veh.clone();
        }
    }
}

impl Default for ContextActionMap {
    fn default() -> Self {
        Self::defaults()
    }
}

pub type KeybindConfig = ContextActionMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherConfig {
    /// Persistent launcher settings across display, graphics, controls, mods, and paths.
    pub dark_mode: bool,
    pub sidebar_open: bool,
    pub tour_dismissed: bool,
    pub log_panel_height: f32,

    pub preset: HardwarePreset,
    pub custom_console_series_x: bool,
    pub display_mode: DisplayMode,
    pub resolution: DisplayResolution,
    #[serde(alias = "fps_limit")]
    pub frame_lock: u32,
    pub allow_tearing: bool,

    pub upscaler: UpscalerChoice,
    pub upscale_quality: UpscaleQuality,
    pub sharpening: f32,
    /// DLSS render preset: `auto` (each mode its own: K up to Balanced, M at
    /// Performance, L at Ultra Performance) or a letter the runtime forces.
    pub dlss_preset: String,
    #[serde(default)]
    pub dlss_ray_reconstruction: bool,
    #[serde(default, deserialize_with = "deserialize_tristate_or_bool")]
    pub reflex_frame_warp: TriState,
    /// Frame Warp reach in tenths of a degree, one of [`FRAME_WARP_REACH_TENTHS`] (0 = Auto, 1.9).
    #[serde(default = "default_frame_warp_reach")]
    pub frame_warp_reach: u32,
    #[serde(default)]
    pub dlss_neural_rendering: bool,
    #[serde(default = "default_nr_scale")]
    pub dlss_neural_rendering_scale: u32,
    #[serde(default = "default_nr_scale")]
    pub dlss_neural_rendering_intensity: u32,
    /// Keep drawn graphics PSOs resident: Auto (evict on <=16 GB RAM), On (keep), Off (evict).
    #[serde(default, deserialize_with = "deserialize_tristate_or_bool")]
    pub keep_drawn_pipelines: TriState,
    /// Free RAM floor in MB before PSOs are evicted (0 = Auto: 1024 on <=16 GB RAM).
    #[serde(default)]
    pub pipeline_ram_floor_mb: u32,
    /// Update every installed SDK at launcher start when a newer verified build exists.
    #[serde(default)]
    pub sdk_auto_update: bool,
    /// Per-SDK auto-update ids (`sdks::CATALOG` ids plus `dlss-int8` / `xess`).
    #[serde(default)]
    pub sdk_auto_update_ids: Vec<String>,
    pub frame_gen: FrameGenChoice,
    pub frame_gen_multiplier: u32,
    pub hudless_fg: bool,
    pub reflex_mode: String,
    /// AMD Radeon Anti-Lag 2 (`MIVC_ANTILAG2`); sent only on an AMD card.
    pub amd_antilag2: bool,
    /// FSR frame generation through AMD's own swap chain (`MIVC_FSR_FG_PROXY`); sent only on an AMD card.
    pub amd_fsr_fg_proxy: bool,
    /// Pinned AMD FSR upscaler version (`auto`, `3.1`, `4.0` -> `MIVC_FSR_VERSION`).
    #[serde(default = "default_auto")]
    pub amd_fsr_version: String,
    /// Pinned AMD FSR frame generation version (`auto`, `3.1`, `4.0` -> `MIVC_FSR_FG_VERSION`).
    #[serde(default = "default_auto")]
    pub amd_fsr_fg_version: String,
    /// AMD FSR automatic exposure override (`MIVC_FSR_AUTO_EXPOSURE`).
    #[serde(default)]
    pub amd_fsr_auto_exposure: TriState,

    pub ray_tracing: bool,
    pub shader_replace_enabled: bool,
    pub shadow_quality: u8,
    pub reflection_quality: u8,
    pub water_quality: u8,
    pub motion_blur: bool,
    #[serde(default)]
    pub postfx_depth_of_field: TriState,
    #[serde(default)]
    pub postfx_aim_vignette: TriState,
    pub cpu_draw_boost: bool,
    pub lod_scale: f32,
    pub draw_scale: f32,
    pub crowd_density: f32,
    pub traffic_density: f32,
    pub grass_lod: f32,
    pub small_cull_threshold: f32,
    pub texture_max_dim: u32,
    pub mip_lod_bias: f32,
    pub anisotropic: u32,

    pub dstorage_hdd_io: bool,
    pub dstorage_staging_mb: u32,
    /// Sequential boot/cutscene Standby RAM prefetcher on mechanical HDDs (`MIVC_HDD_PREFETCH`).
    pub hdd_prefetch: bool,
    /// DirectStorage worker thread count (`MIVC_DSTORAGE_WORKERS`, 0 = auto).
    pub dstorage_workers: u32,
    /// Concurrent non-audio HDD requests (`MIVC_DSTORAGE_HDD_CONCURRENCY`).
    pub hdd_concurrency: u32,
    /// Overlapped Win32 I/O queue depth on HDDs (`MIVC_DSTORAGE_HDD_OVERLAPPED_QD`).
    pub hdd_overlapped_qd: u32,
    /// Request coalescing gap in KiB on HDDs (`MIVC_DSTORAGE_HDD_MERGE_GAP_KB`).
    pub hdd_merge_gap_kb: u32,
    /// Small-read HDD store cache cap in MiB (`MIVC_DSTORAGE_HDD_CACHE_MB`).
    pub hdd_cache_mb: u32,
    pub thin_threads: u32,
    pub pipeline_workers: u32,
    /// Smooth graphics PSO compiles (`MIVC_PIPELINE_SMOOTH`: `auto`, `on`, `off`).
    #[serde(default = "default_pipeline_smooth")]
    pub pipeline_smooth: String,
    /// Prioritize GPU command recording worker queue scheduling (`MIVC_OPT_RECORD_PRIORITY`).
    pub opt_record_priority: bool,
    /// Live gameplay compute pipeline wait cap in milliseconds (`MIVC_LASTING_LIVE_WAIT_MS`).
    pub lasting_live_wait_ms: u32,
    /// Decode Opus voices off the title's mixer thread (`MIVC_OPUS_ASYNC`).
    pub opus_async: bool,
    pub vendor_cache_mode: VendorCacheMode,
    pub pipeline_binary_cache: bool,
    pub preload_before_launch: bool,
    pub skip_startup_pipeline_hold: bool,
    /// The title's stream budget in MB, passed as `--stream-budget` (0: the
    /// runtime picks it for the card).
    pub stream_budget_mb: u32,
    /// Cap in MB on the mip levels kept after the title lets them go
    /// (`MIVC_KEPT_MIPS_MB`; 0: picked by the card's memory).
    pub kept_mips_mb: u32,
    /// Cap in GB on the texture store in the cache folder
    /// (`MIVC_DSTORAGE_CACHE_GB`; 0: the runtime's default).
    pub texture_store_cap_gb: u32,
    /// Read a built HDD optimized layout (`<cache>/hdd-layout`); off passes
    /// `MIVC_HDD_LAYOUT=0`.
    pub hdd_layout_enabled: bool,
    /// Read zlib requests of unpacked archives from `zlib_unpack_dir`
    /// (`MIVC_ZLIB_UNPACK_DIR`).
    pub zlib_unpack_enabled: bool,
    /// The folder chosen for unpacked archives (empty: none).
    pub zlib_unpack_dir: String,
    /// Read shaders.rpf from its copy in the cache folder when one is
    /// present; off passes `MIVC_SHADERS_COPY=0`.
    pub ssd_shaders_enabled: bool,
    /// Keep compiled pipelines on the fastest SSD while the cache folder is on a hard drive
    /// (`MIVC_PIPELINE_CACHE_DIR=<ssd>:\miamivice-cache\<vendor>\pipelines`).
    pub pipelines_on_ssd: bool,
    /// On RTX 20/30, load sdli1995's dlssg_sm86 for DLSS frame generation
    /// when its files are fetched (`MIVC_DLSSG_SM86`).
    pub dlssg_sm86_enabled: bool,
    /// dlssg_sm86's DLSS upscaler speed-up on RTX 20/30: `off`, `perf`
    /// (Performance tier) or `precision` (Precision tier).
    pub dlssg_sm86_sr: String,
    /// Each Graphics section shows an Advanced dropdown with its in-game
    /// options (`settings-options.txt`).
    pub graphics_advanced: bool,
    /// The Graphics Preset row offers the PC presets (Low to Ultra) instead
    /// of the console ones.
    pub pc_presets: bool,
    /// In-game options set in Advanced mode: `section.key` to the choice
    /// text, written to settings.ini after the preset's values.
    pub advanced_options: BTreeMap<String, String>,

    pub controls_mode: ControlsMode,
    pub use_both_inputs: bool,
    pub keybinds: KeybindConfig,
    pub mouse_sensitivity: f32,
    pub invert_y: bool,
    #[serde(default = "default_ps_input_mode")]
    pub ps_input_mode: String,
    #[serde(default = "default_true")]
    pub ds_triggers: bool,
    #[serde(default = "default_ds_trigger_strength")]
    pub ds_trigger_strength: String,
    #[serde(default = "default_ds_lightbar_mode")]
    pub ds_lightbar_mode: String,
    #[serde(default = "default_ds_lightbar_rgb")]
    pub ds_lightbar_rgb: [u8; 3],
    #[serde(default = "default_ds_lightbar_brightness")]
    pub ds_lightbar_brightness: u8,
    #[serde(default = "default_true")]
    pub ds_haptics_usb: bool,

    pub game_exe: String,
    pub runtime_dir: String,
    pub compiler_target_dir: String,
    pub compiler_exe_override: String,
    pub cache_root: String,
    pub data_root: String,
    pub cache_root_custom: bool,
    pub data_root_custom: bool,

    /// When the runtime's weather scheduler runs (`MIVC_DYNAMIC_WEATHER`):
    /// `auto` (no natural change in the first 30 in-game minutes), `on`, `off`.
    pub dynamic_weather: String,

    /// The runtime's mods\ loader (the hook framework); off passes `MIVC_NO_MODS=1`.
    pub mod_loader_enabled: bool,
    pub mod_first_person: bool,
    pub mod_direct_mouse: bool,
    pub mod_map_mouse: bool,
    pub mod_skip_intro: bool,
    pub mod_prompts: String,

    // --- Native 2-PC UDP Co-op ---
    #[serde(default = "default_coop_mode")]
    pub coop_mode: String,
    #[serde(default = "default_coop_name")]
    pub coop_player_name: String,
    #[serde(default = "default_coop_port")]
    pub coop_port: u16,
    #[serde(default)]
    pub coop_pin: String,
    #[serde(default)]
    pub coop_join_target: String,
    #[serde(default = "default_true")]
    pub coop_sync_world: bool,
    #[serde(default)]
    pub coop_friendly_fire: bool,

    pub close_on_launch: bool,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default = "default_launcher_lang")]
    pub launcher_language: String,
    pub use_diag_build: bool,
    pub dred: bool,
    pub gpu_timing: bool,
    pub pending_shader_task: String,
    pub last_shader_fingerprint: String,
    #[serde(default = "default_legacy_config_revision")]
    pub config_revision: u32,
}

pub fn is_valid_runtime_dir(p: &Path) -> bool {
    p.join("MiamiViceRuntime.exe").is_file()
        || p.join("target").join("dist").join("MiamiViceRuntime.exe").is_file()
        || p.join("target").join("release").join("MiamiViceRuntime.exe").is_file()
        || p.join("target").join("diag").join("MiamiViceRuntime.exe").is_file()
        || p.join("victory.exe").is_file()
        || p.join("target").join("release").join("victory.exe").is_file()
        || p.join("target").join("diag").join("victory.exe").is_file()
        || (p.join("Cargo.toml").is_file() && p.join("crates").is_dir())
}

pub fn detect_runtime_dir() -> String {
    let mut candidates = Vec::new();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    if let Some(ref dir) = exe_dir {
        candidates.push(dir.clone());
        if let Some(parent) = dir.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("MiamiVice"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }

    for c in candidates {
        if is_valid_runtime_dir(&c) {
            return c.to_string_lossy().into_owned();
        }
    }
    if let Some(dir) = exe_dir {
        return dir.to_string_lossy().into_owned();
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("MiamiVice")
            .to_string_lossy()
            .into_owned();
    }
    r"C:\MiamiVice".into()
}

/// Returns true when a saved `game_exe` matches a leftover developer machine path that is missing locally.
pub fn is_stale_dev_game_path(path: &str) -> bool {
    let trimmed = path.trim();
    is_stale_dev_game_path_with(trimmed, Path::new(trimmed).is_file())
}

fn is_stale_dev_game_path_with(path: &str, file_exists: bool) -> bool {
    !file_exists && path.eq_ignore_ascii_case(r"F:\ggs\videogame2\game_scarlett_master.exe")
}

fn ssd_root(hw: &HardwareInfo) -> char {
    hw.fastest_ssd.unwrap_or('C')
}

impl Default for LauncherConfig {
    fn default() -> Self {
        let hw = HardwareInfo::default();
        let ssd = ssd_root(&hw);
        let mut cfg = Self {
            dark_mode: true,
            sidebar_open: true,
            tour_dismissed: false,
            log_panel_height: 210.0,
            preset: HardwarePreset::XboxSeriesX,
            custom_console_series_x: true,
            display_mode: DisplayMode::Borderless,
            resolution: DisplayResolution::new(1920, 1080),
            frame_lock: FRAME_LOCK_UNLIMITED,
            allow_tearing: true,
            upscaler: UpscalerChoice::Auto,
            upscale_quality: UpscaleQuality::Quality,
            sharpening: 0.10,
            dlss_preset: "auto".into(),
            dlss_ray_reconstruction: false,
            reflex_frame_warp: TriState::Auto,
            frame_warp_reach: 0,
            dlss_neural_rendering: false,
            dlss_neural_rendering_scale: 100,
        dlss_neural_rendering_intensity: 100,
            keep_drawn_pipelines: TriState::Auto,
            pipeline_ram_floor_mb: 0,
            sdk_auto_update: false,
            sdk_auto_update_ids: Vec::new(),
            frame_gen: FrameGenChoice::Auto,
            frame_gen_multiplier: 2,
            hudless_fg: true,
            reflex_mode: "on".into(),
            amd_antilag2: false,
            amd_fsr_fg_proxy: false,
            amd_fsr_version: "auto".into(),
            amd_fsr_fg_version: "auto".into(),
            amd_fsr_auto_exposure: TriState::Auto,
            ray_tracing: false,
            shader_replace_enabled: true,
            shadow_quality: 2,
            reflection_quality: 2,
            water_quality: 1,
            motion_blur: true,
            postfx_depth_of_field: TriState::Auto,
            postfx_aim_vignette: TriState::Auto,
            cpu_draw_boost: false,
            lod_scale: 1.0,
            draw_scale: 1.0,
            crowd_density: 1.0,
            traffic_density: 1.0,
            grass_lod: 0.85,
            small_cull_threshold: 1.0,
            texture_max_dim: 0,
            mip_lod_bias: -1.5,
            anisotropic: 16,
            dstorage_hdd_io: true,
            dstorage_staging_mb: 256,
            hdd_prefetch: true,
            dstorage_workers: 0,
            hdd_concurrency: 2,
            hdd_overlapped_qd: 4,
            hdd_merge_gap_kb: 256,
            hdd_cache_mb: 2560,
            thin_threads: 0,
            pipeline_workers: 4,
            pipeline_smooth: "auto".into(),
            opt_record_priority: true,
            lasting_live_wait_ms: 50,
            opus_async: true,
            vendor_cache_mode: VendorCacheMode::AutoDetect,
            pipeline_binary_cache: true,
            preload_before_launch: false,
            skip_startup_pipeline_hold: false,
            stream_budget_mb: 0,
            kept_mips_mb: 0,
            texture_store_cap_gb: 0,
            hdd_layout_enabled: true,
            zlib_unpack_enabled: false,
            zlib_unpack_dir: String::new(),
            ssd_shaders_enabled: true,
            pipelines_on_ssd: false,
            dlssg_sm86_enabled: true,
            dlssg_sm86_sr: "off".into(),
            graphics_advanced: false,
            pc_presets: false,
            advanced_options: BTreeMap::new(),
            controls_mode: ControlsMode::Auto,
            use_both_inputs: true,
            keybinds: KeybindConfig::defaults(),
            mouse_sensitivity: 1.0,
            invert_y: false,
            ps_input_mode: default_ps_input_mode(),
            ds_triggers: true,
            ds_trigger_strength: default_ds_trigger_strength(),
            ds_lightbar_mode: default_ds_lightbar_mode(),
            ds_lightbar_rgb: default_ds_lightbar_rgb(),
            ds_lightbar_brightness: default_ds_lightbar_brightness(),
            ds_haptics_usb: true,
            game_exe: String::new(),
            runtime_dir: detect_runtime_dir(),
            compiler_target_dir: String::new(),
            compiler_exe_override: String::new(),
            cache_root: format!(r"{ssd}:\miamivice-cache"),
            data_root: format!(r"{ssd}:\miamivice-data"),
            cache_root_custom: false,
            data_root_custom: false,
            dynamic_weather: "auto".into(),

            mod_loader_enabled: true,
            mod_first_person: false,
            mod_direct_mouse: true,
            mod_map_mouse: true,
            mod_skip_intro: false,
            mod_prompts: "auto".into(),
            coop_mode: default_coop_mode(),
            coop_player_name: default_coop_name(),
            coop_port: default_coop_port(),
            coop_pin: String::new(),
            coop_join_target: String::new(),
            coop_sync_world: true,
            coop_friendly_fire: false,
            close_on_launch: false,
            minimize_to_tray: false,
            launcher_language: default_launcher_lang(),
            use_diag_build: false,
            dred: false,
            gpu_timing: false,
            pending_shader_task: String::new(),
            last_shader_fingerprint: String::new(),
            config_revision: CURRENT_CONFIG_REVISION,
        };
        cfg.apply_preset(HardwarePreset::XboxSeriesX, &hw);
        cfg
    }
}

/// Combined game + cache storage base powering separate SSD and HDD runtime profiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageBase {
    NvmeSsd,
    SataSsd,
    HybridHddSsd,
    Hdd7200,
    Hdd5400,
}

impl StorageBase {
    pub fn from_kinds(game_kind: StorageKind, cache_kind: StorageKind) -> Self {
        match (game_kind.is_hdd(), cache_kind.is_hdd(), game_kind) {
            (false, _, StorageKind::NvmeSsd) => Self::NvmeSsd,
            (false, _, _) => Self::SataSsd,
            (true, _, StorageKind::Hdd5400) => Self::Hdd5400,
            (true, false, _) => Self::HybridHddSsd,
            (true, true, _) => Self::Hdd7200,
        }
    }

    pub fn runtime_class(self) -> &'static str {
        match self {
            Self::NvmeSsd | Self::SataSsd => "ssd",
            Self::HybridHddSsd | Self::Hdd7200 | Self::Hdd5400 => "hdd",
        }
    }
}

impl LauncherConfig {
    /// Detects whether NVIDIA Streamline DLSS and AMD FidelityFX FSR DLLs are present.
    pub fn sdk_presence(&self) -> (bool, bool) {
        let rt = Path::new(&self.runtime_dir);
        let sl_dir = rt.join("nvidia-sdk").join("Streamline").join("bin").join("x64");
        let sl_new = rt.join("streamline");
        let dlss_alt = rt.join("dlss");
        let sl_ok = sl_dir.join("sl.interposer.dll").is_file()
            || sl_dir.join("nvngx_dlss.dll").is_file()
            || sl_new.join("sl.interposer.dll").is_file()
            || dlss_alt.join("nvngx_dlss.dll").is_file();
        let fx_bin = rt.join("amd-sdk").join("FidelityFX").join("bin");
        let fsr_alt = rt.join("fsr");
        let fsr_ok = fx_bin.join("amd_fidelityfx_framegeneration_dx12.dll").is_file()
            || fx_bin.join("amd_fidelityfx_upscaler_dx12.dll").is_file()
            || fsr_alt.join("amd_fidelityfx_framegeneration_dx12.dll").is_file()
            || fsr_alt.join("amd_fidelityfx_upscaler_dx12.dll").is_file();
        (sl_ok, fsr_ok)
    }

    /// DLSS frame generation by dlssg_sm86 can run: an RTX 20/30 card, the
    /// setting on and its files fetched (`crate::sm86`).
    pub fn dlssg_sm86_ready(&self, hw: &HardwareInfo) -> bool {
        self.dlssg_sm86_enabled && hw.is_rtx_20_30() && crate::sm86::installed(&self.runtime_dir)
    }

    /// dlssg_sm86's DLSS upscaler speed-up can run: as above, a mode picked
    /// and its files fetched.
    pub fn dlssg_sm86_sr_ready(&self, hw: &HardwareInfo) -> bool {
        self.dlssg_sm86_enabled
            && hw.is_rtx_20_30()
            && crate::sm86::sr_ini_mode(&self.dlssg_sm86_sr) != "Off"
            && crate::sm86::sr_installed(&self.runtime_dir)
    }

    pub fn resolve_frame_gen(&self, hw: &HardwareInfo, sl_ok: bool, fsr_ok: bool) -> ResolvedFrameGen {
        let requested_mult = match self.frame_gen_multiplier {
            2 | 3 | 4 | 8 => self.frame_gen_multiplier,
            _ => 2,
        };

        if self.frame_gen == FrameGenChoice::Off {
            return ResolvedFrameGen {
                active: false,
                engine_name: "Off",
                engine_arg: "none",
                effective_mult: 2,
                max_mult: 8,
                conflict_warning: None,
            };
        }

        if self.frame_lock == FRAME_LOCK_VSYNC {
            return ResolvedFrameGen {
                active: false,
                engine_name: "Locked",
                engine_arg: "none",
                effective_mult: 2,
                max_mult: 8,
                conflict_warning: Some(
                    "* Incompatible with V-Sync ON — change Frame Cap to Unlocked or a numeric FPS limit to unlock Frame Generation.".into(),
                ),
            };
        }

        if self.frame_gen == FrameGenChoice::DlssFg {
            if self.upscaler == UpscalerChoice::Native {
                return ResolvedFrameGen {
                    active: false,
                    engine_name: "Locked",
                    engine_arg: "none",
                    effective_mult: 2,
                    max_mult: 4,
                    conflict_warning: Some(
                        "* NVIDIA DLSS FG cannot run with Title Native upscaler — change Upscaler to Auto / NVIDIA DLSS, or switch Frame Gen to AMD FSR 3 / MVFG.".into(),
                    ),
                };
            }
            if !hw.supports_dlss_fg() && !self.dlssg_sm86_ready(hw) {
                return ResolvedFrameGen {
                    active: false,
                    engine_name: "Locked",
                    engine_arg: "none",
                    effective_mult: 2,
                    max_mult: 4,
                    conflict_warning: Some(
                        "* NVIDIA DLSS FG needs an RTX 40/50 GPU, or on RTX 20/30 the dlssg_sm86 files (Performance > Upscaler SDKs). Or switch Frame Generation to Auto, AMD FSR 3 FG, or MiamiVice MVFG.".into(),
                    ),
                };
            }
            if !sl_ok {
                return ResolvedFrameGen {
                    active: false,
                    engine_name: "Locked",
                    engine_arg: "none",
                    effective_mult: 2,
                    max_mult: 4,
                    conflict_warning: Some(
                        "* NVIDIA Streamline SDK missing — install it in Performance > Upscaler SDKs or switch Frame Gen to Auto / MVFG.".into(),
                    ),
                };
            }
            let mult = requested_mult.min(4);
            return ResolvedFrameGen {
                active: true,
                engine_name: "NVIDIA DLSS FG",
                engine_arg: "dlss",
                effective_mult: mult,
                max_mult: 4,
                conflict_warning: None,
            };
        }

        if self.frame_gen == FrameGenChoice::Fsr3 {
            if !fsr_ok {
                return ResolvedFrameGen {
                    active: false,
                    engine_name: "Locked",
                    engine_arg: "none",
                    effective_mult: 2,
                    max_mult: 2,
                    conflict_warning: Some(
                        "* AMD FidelityFX SDK missing — install it in Performance > Upscaler SDKs or switch Frame Gen to Auto / MiamiVice MVFG.".into(),
                    ),
                };
            }
            return ResolvedFrameGen {
                active: true,
                engine_name: "AMD FSR 3 FG",
                engine_arg: "fsr",
                effective_mult: 2,
                max_mult: 2,
                conflict_warning: None,
            };
        }

        if self.frame_gen == FrameGenChoice::XessFg {
            let warn = if self.upscaler == UpscalerChoice::Native {
                Some("* Intel XeSS FG takes its inputs from the upscaler: change Upscaler to Auto, NVIDIA DLSS, AMD FSR or Intel XeSS.")
            } else if !crate::xess::installed(&self.runtime_dir) {
                Some("* Intel XeSS SDK missing: fetch it in Performance > Upscaler SDKs, or switch Frame Generation to another engine.")
            } else {
                None
            };
            if let Some(w) = warn {
                return ResolvedFrameGen {
                    active: false,
                    engine_name: "Locked",
                    engine_arg: "none",
                    effective_mult: 2,
                    max_mult: 4,
                    conflict_warning: Some(w.into()),
                };
            }
            return ResolvedFrameGen {
                active: true,
                engine_name: "Intel XeSS FG",
                engine_arg: "xess",
                effective_mult: requested_mult.min(4),
                max_mult: 4,
                conflict_warning: None,
            };
        }

        if self.frame_gen == FrameGenChoice::Mvfg {
            return ResolvedFrameGen {
                active: true,
                engine_name: "MiamiVice MVFG",
                engine_arg: "mvfg",
                effective_mult: requested_mult,
                max_mult: 8,
                conflict_warning: None,
            };
        }

        if (hw.supports_dlss_fg() || self.dlssg_sm86_ready(hw))
            && sl_ok
            && self.upscaler != UpscalerChoice::Native
            && self.upscaler != UpscalerChoice::AmdFsr
            && self.upscaler != UpscalerChoice::IntelXess
        {
            return ResolvedFrameGen {
                active: true,
                engine_name: "NVIDIA DLSS FG",
                engine_arg: "dlss",
                effective_mult: requested_mult.min(4),
                max_mult: 4,
                conflict_warning: None,
            };
        }
        if fsr_ok {
            return ResolvedFrameGen {
                active: true,
                engine_name: "AMD FSR 3 FG",
                engine_arg: "fsr",
                effective_mult: 2,
                max_mult: 2,
                conflict_warning: None,
            };
        }
        ResolvedFrameGen {
            active: true,
            engine_name: "MiamiVice MVFG",
            engine_arg: "mvfg",
            effective_mult: requested_mult,
            max_mult: 8,
            conflict_warning: None,
        }
    }

    pub fn auto_assign_ssd_paths(&mut self, hw: &HardwareInfo) {
        let ssd = ssd_root(hw);
        if !self.cache_root_custom {
            self.cache_root = format!(r"{ssd}:\miamivice-cache");
        }
        if !self.data_root_custom {
            self.data_root = format!(r"{ssd}:\miamivice-data");
        }
    }

    pub fn apply_preset(&mut self, preset: HardwarePreset, hw: &HardwareInfo) {
        self.preset = preset;
        self.apply_preset_values(preset, hw);
        if !hw.dxr_supported {
            self.ray_tracing = false;
        }
    }

    /// Tunes GPU quality, CPU crowd/LOD budgets, VRAM caps, and storage streaming from hardware telemetry.
    pub fn apply_auto_optimize(&mut self, hw: &HardwareInfo, sl_ok: bool, fsr_ok: bool) -> String {
        self.vendor_cache_mode = VendorCacheMode::AutoDetect;
        self.display_mode = DisplayMode::Borderless;
        // The frame lock below matches the screen, so tearing buys nothing.
        self.allow_tearing = false;
        self.shader_replace_enabled = true;
        self.pipeline_binary_cache = true;
        self.skip_startup_pipeline_hold = false;
        self.hudless_fg = true;

        let storage_kind = hw.effective_game_storage_kind();
        let slow_drive = storage_kind.is_hdd();
        let slow_5400 = storage_kind == StorageKind::Hdd5400;
        self.dstorage_hdd_io = slow_drive;

        let pick_res = |target_w: u32, target_h: u32| -> DisplayResolution {
            // Never past the screen: a larger output is scaled down by the
            // display and costs GPU time it cannot show.
            let target_w = target_w.min(hw.native_resolution.0.max(1280));
            let target_h = target_h.min(hw.native_resolution.1.max(720));
            let capped: Option<(u32, u32)> = hw
                .available_resolutions
                .iter()
                .copied()
                .filter(|&(w, h)| w <= target_w && h <= target_h)
                .max_by_key(|&(w, h)| (w as u64) * (h as u64));
            if let Some((w, h)) = capped {
                return DisplayResolution::new(w, h);
            }
            DisplayResolution::new(
                hw.native_resolution.0.min(target_w).max(1280),
                hw.native_resolution.1.min(target_h).max(720),
            )
        };

        let vram_tier = hw.vram_tier();
        let cpu_tier = hw.cpu_tier();
        let frame_threads = hw.effective_frame_threads();
        let ram_constrained = hw.is_16gb_or_less();
        let pagefile_tight = hw.page_file_small(true);
        let constrain_to_series_s = hw.gpu_tier == GpuTier::Entry
            || vram_tier <= VramTier::Gb6
            || (vram_tier <= VramTier::Gb8 && hw.is_laptop())
            || (vram_tier <= VramTier::Gb10 && (ram_constrained || slow_drive))
            || (ram_constrained && pagefile_tight);

        if (hw.gpu_tier == GpuTier::Entry && vram_tier == VramTier::Under6Gb) || hw.is_8gb_tier() {
            let base = if hw.is_8gb_tier() {
                HardwarePreset::LowMaxFps
            } else {
                HardwarePreset::XboxSeriesS
            };
            self.apply_preset(base, hw);
            self.resolution = pick_res(1280, 720);
            self.upscale_quality = if hw.gpu_tier == GpuTier::Entry {
                UpscaleQuality::Performance
            } else {
                UpscaleQuality::Balanced
            };
            self.shadow_quality = 1;
            self.reflection_quality = 1;
            self.water_quality = 0;
            self.ray_tracing = false;
            self.motion_blur = false;
            self.anisotropic = 16;
        } else if hw.gpu_tier == GpuTier::Mid || hw.gpu_tier == GpuTier::Entry {
            let base = if vram_tier >= VramTier::Gb8 && !constrain_to_series_s {
                HardwarePreset::XboxSeriesX
            } else {
                HardwarePreset::XboxSeriesS
            };
            self.apply_preset(base, hw);
            self.resolution = if hw.gpu_tier == GpuTier::Mid
                && vram_tier >= VramTier::Gb12
                && !ram_constrained
                && !slow_drive
                && frame_threads > 12
            {
                pick_res(2560, 1440)
            } else {
                pick_res(1920, 1080)
            };
            self.upscale_quality = if u64::from(self.resolution.width) * u64::from(self.resolution.height) > 1920 * 1080 {
                UpscaleQuality::Balanced
            } else if hw.gpu_tier == GpuTier::Mid && vram_tier >= VramTier::Gb12 {
                UpscaleQuality::Quality
            } else {
                UpscaleQuality::Balanced
            };
            self.shadow_quality = if vram_tier <= VramTier::Gb6 || (hw.gpu_tier == GpuTier::Entry && hw.is_laptop()) { 1 } else { 2 };
            self.reflection_quality = if vram_tier <= VramTier::Gb6 || (hw.gpu_tier == GpuTier::Entry && hw.is_laptop()) { 1 } else { 2 };
            self.water_quality = 1;
            self.ray_tracing = false;
            self.motion_blur = true;
            self.anisotropic = 16;
        } else {
            let base = if constrain_to_series_s {
                HardwarePreset::XboxSeriesS
            } else {
                HardwarePreset::XboxSeriesX
            };
            self.apply_preset(base, hw);
            self.resolution = if vram_tier >= VramTier::Gb24Plus
                && !ram_constrained
                && !slow_drive
                && frame_threads > 12
            {
                pick_res(3840, 2160)
            } else if vram_tier >= VramTier::Gb12 && !ram_constrained && !slow_drive {
                pick_res(2560, 1440)
            } else {
                pick_res(1920, 1080)
            };
            // Reserve DLAA for 1080p high-VRAM headroom systems; <=10 GB, 16 GB RAM, or HDD use Quality.
            self.upscale_quality = if u64::from(self.resolution.width) * u64::from(self.resolution.height) <= 1920 * 1080
                && vram_tier >= VramTier::Gb12
                && !ram_constrained
                && !slow_drive
            {
                UpscaleQuality::DlaaNative
            } else {
                UpscaleQuality::Quality
            };
            self.shadow_quality = 3;
            self.reflection_quality = 3;
            self.water_quality = 1;
            // Disable RT on HDD, laptop <=8 GB, or tight pagefile so BVH streaming never overflows VRAM/commit.
            self.ray_tracing = hw.dxr_supported
                && vram_tier >= VramTier::Gb12
                && frame_threads > 12
                && !ram_constrained
                && !slow_drive
                && !pagefile_tight;
            self.motion_blur = true;
            self.anisotropic = 16;
        }

        // --- CPU & Storage Density Scaling ---
        let cpu_label = cpu_tier.label();
        match cpu_tier {
            CpuTier::Legacy => {
                self.cpu_draw_boost = true;
                self.draw_scale = 0.55;
                self.crowd_density = 0.30;
                self.traffic_density = 0.30;
                self.lod_scale = 0.50;
                self.grass_lod = 0.25;
                self.small_cull_threshold = 3.0;
                self.shadow_quality = 1;
            }
            CpuTier::Budget4C8T => {
                // 4C/8T quad-core CPUs need tighter draw/crowd budgets than 6C/12T to avoid frame stalls.
                self.cpu_draw_boost = true;
                self.draw_scale = if slow_drive { 0.40 } else { 0.60 };
                self.crowd_density = if slow_drive { 0.30 } else { 0.45 };
                self.traffic_density = if slow_drive { 0.30 } else { 0.45 };
                self.lod_scale = if slow_drive { 0.40 } else { 0.60 };
                self.grass_lod = if slow_drive { 0.25 } else { 0.35 };
                self.small_cull_threshold = if slow_drive { 3.0 } else { 2.5 };
                self.shadow_quality = self.shadow_quality.min(if slow_drive { 1 } else { 2 });
            }
            CpuTier::Mid6C12T => {
                // 6C/12T (e.g. Ryzen 5 3600X): balanced CPU draw reduction without harming Series X/S lighting parity.
                self.cpu_draw_boost = true;
                self.draw_scale = if slow_drive { 0.45 } else { 0.70 };
                self.crowd_density = if slow_drive { 0.35 } else { 0.55 };
                self.traffic_density = if slow_drive { 0.35 } else { 0.55 };
                self.lod_scale = if slow_drive { 0.45 } else { 0.70 };
                self.grass_lod = if slow_drive { 0.25 } else { 0.45 };
                self.small_cull_threshold = if slow_drive { 3.0 } else { 2.0 };
                if slow_drive {
                    self.shadow_quality = self.shadow_quality.min(1);
                }
            }
            CpuTier::High8C16T => {
                self.cpu_draw_boost = false;
                self.draw_scale = 0.95;
                self.crowd_density = 0.85;
                self.traffic_density = 0.85;
                self.lod_scale = 0.95;
                self.grass_lod = 0.75;
                self.small_cull_threshold = 1.15;
            }
            CpuTier::Ultra12CPlus => {
                self.cpu_draw_boost = false;
                self.draw_scale = 1.0;
                self.crowd_density = 1.0;
                self.traffic_density = 1.0;
                self.lod_scale = 1.0;
                self.grass_lod = 0.90;
                self.small_cull_threshold = 1.0;
            }
        }
        self.thin_threads = 0;

        // RDR2 / Cyberpunk Slow HDD Mode: cap density, distance, and Ultra shadows so streaming seeks keep pace on spinning disks.
        if slow_drive {
            self.draw_scale = self.draw_scale.min(if slow_5400 { 0.40 } else { 0.65 });
            self.crowd_density = self.crowd_density.min(if slow_5400 { 0.30 } else { 0.45 });
            self.traffic_density = self.traffic_density.min(if slow_5400 { 0.30 } else { 0.45 });
            self.lod_scale = self.lod_scale.min(if slow_5400 { 0.45 } else { 0.70 });
            self.grass_lod = self.grass_lod.min(if slow_5400 { 0.25 } else { 0.40 });
            self.small_cull_threshold = self.small_cull_threshold.max(if slow_5400 { 2.5 } else { 1.75 });
            self.shadow_quality = self.shadow_quality.min(if slow_5400 { 1 } else { 2 });
        }
        if frame_threads <= 12 {
            self.shadow_quality = self.shadow_quality.min(2);
        }

        // Open-world CPU frame rate target used to pace Frame Generation cleanly against screen Hz.
        let title_fps = match cpu_tier {
            CpuTier::Legacy | CpuTier::Budget4C8T | CpuTier::Mid6C12T => 30,
            CpuTier::High8C16T => 45,
            CpuTier::Ultra12CPlus => 60,
        };

        // VRAM + RAM + pagefile texture cap: never starve 6/8/10 GB cards or 16 GB RAM commit headroom.
        self.texture_max_dim = match vram_tier {
            VramTier::Under6Gb => 1024,
            VramTier::Gb6 if hw.is_8gb_tier() => 1024,
            VramTier::Gb6 | VramTier::Gb8 | VramTier::Gb10 => 2048,
            VramTier::Gb12 if ram_constrained || pagefile_tight => 2048,
            _ if ram_constrained && pagefile_tight => 2048,
            _ => 0,
        };
        self.mip_lod_bias = -1.5;
        let _ = self.apply_streaming_auto_optimize(hw);

        // Advanced options (F1 menu): synced with GPU tier, CPU draw reduction, and storage without degrading GI/timecycle.
        let gfx_tier = if (hw.gpu_tier == GpuTier::Entry && vram_tier == VramTier::Under6Gb) || hw.is_8gb_tier() {
            0
        } else if hw.gpu_tier == GpuTier::Mid || hw.gpu_tier == GpuTier::Entry {
            1
        } else {
            2
        };
        let cpu_low = cpu_tier == CpuTier::Legacy;
        let advanced = auto_advanced_options(gfx_tier, cpu_low, self.cpu_draw_boost, slow_drive, self.ray_tracing);
        // Clear stale untested overrides before applying current tier defaults so prior Low/Off edits never linger.
        self.advanced_options.retain(|k, _| !k.starts_with("untested."));
        for (key, value) in &advanced {
            self.advanced_options.insert(format!("untested.{key}"), (*value).to_owned());
        }
        self.dlss_preset = "auto".into();
        self.dlss_ray_reconstruction = self.ray_tracing && vram_tier >= VramTier::Gb12;
        self.dlss_neural_rendering = false;
        self.dlss_neural_rendering_scale = 50;
        self.dlss_neural_rendering_intensity = 100;
        self.reflex_frame_warp = TriState::Auto;
        self.frame_warp_reach = 0;
        self.postfx_depth_of_field = TriState::Auto;
        self.postfx_aim_vignette = TriState::Auto;

        self.upscaler = match hw.vendor {
            GpuVendor::Nvidia if sl_ok => UpscalerChoice::NvidiaDlss,
            GpuVendor::Amd if fsr_ok => UpscalerChoice::AmdFsr,
            GpuVendor::Intel if crate::xess::upscaler_installed(&self.runtime_dir) => UpscalerChoice::IntelXess,
            _ if fsr_ok => UpscalerChoice::AmdFsr,
            _ => UpscalerChoice::Auto,
        };
        self.reflex_mode = if hw.vendor == GpuVendor::Nvidia {
            if sl_ok { "boost".into() } else { "on".into() }
        } else {
            "off".into()
        };
        // RTX 20/30: dlssg_sm86's upscaler speed-up; Precision on High cards, Performance on Mid/Entry.
        if hw.is_rtx_20_30() {
            self.dlssg_sm86_enabled = true;
            self.dlssg_sm86_sr = if hw.gpu_tier == GpuTier::High { "precision" } else { "perf" }.into();
        }

        // Frame generation paced to screen Hz and capped by VRAM/RAM headroom to prevent Ada MFG cliffs.
        self.frame_lock = FRAME_LOCK_UNLIMITED;
        self.frame_gen = FrameGenChoice::Auto;
        self.frame_gen_multiplier = 2;
        let fg_cap = auto_fg_max_mult(hw, vram_tier, ram_constrained, pagefile_tight);
        if fg_cap == 0 {
            self.frame_gen = FrameGenChoice::Off;
            self.frame_lock = crate::gpu::normalize_refresh_hz(hw.refresh_hz).min(FRAME_LOCK_MAX_CAP);
        } else {
            let max_mult = self.resolve_frame_gen(hw, sl_ok, fsr_ok).max_mult.min(fg_cap);
            let (fg_mult, lock) = frame_gen_pacing(hw.refresh_hz, title_fps, max_mult);
            match fg_mult {
                Some(m) => self.frame_gen_multiplier = m,
                None => self.frame_gen = FrameGenChoice::Off,
            }
            self.frame_lock = lock.min(FRAME_LOCK_MAX_CAP);
        }

        let fg = self.resolve_frame_gen(hw, sl_ok, fsr_ok);
        if fg.active {
            // Blur smears generated frames.
            self.motion_blur = false;
        }
        // AMD: Anti-Lag 2 works natively and with FSR FG (paused only for XeSS FG); pin FSR FG 3.1 off RDNA 4.
        self.amd_antilag2 = hw.vendor == GpuVendor::Amd && fg.engine_name != "XeSS FG";
        self.amd_fsr_fg_proxy = false;
        self.amd_fsr_version = "auto".into();
        self.amd_fsr_fg_version = if hw.vendor == GpuVendor::Amd && !hw.is_rdna4() {
            "3.1".into()
        } else {
            "auto".into()
        };
        self.amd_fsr_auto_exposure = TriState::Auto;
        let fg_desc = if fg.active {
            format!("{} {}x", fg.engine_name, fg.effective_mult)
        } else {
            "Off".into()
        };
        format!(
            "Auto-Optimized ({} · {cpu_label}): {} at {} Hz · {} fps lock · {} ({}) · {} · FG: {}",
            self.preset.label(),
            self.resolution.label(),
            crate::gpu::normalize_refresh_hz(hw.refresh_hz),
            self.frame_lock,
            self.upscaler.label(),
            self.upscale_quality.label(),
            hw.game_drive_label,
            fg_desc,
        ) + &format!("; {} advanced options set", advanced.len())
            + if slow_drive { "; game on an HDD: fewer people and cars, nearer detail" } else { "" }
    }

    /// Tunes Streaming & Threads settings from the active Game, Cache, CPU, and RAM profile.
    pub fn apply_streaming_auto_optimize(&mut self, hw: &HardwareInfo) -> String {
        let (game_kind, game_drive) = if self.game_exe.trim().is_empty() {
            (hw.effective_game_storage_kind(), hw.game_drive_label.clone())
        } else {
            crate::gpu::detect_storage_kind(&self.game_exe)
        };
        let (cache_kind, cache_drive) = if self.cache_root.trim().is_empty() {
            (StorageKind::NvmeSsd, "Auto SSD".to_owned())
        } else {
            crate::gpu::detect_storage_kind(&self.cache_root)
        };
        let cache_free_gb = crate::gpu::drive_space_gb(&self.cache_root).map(|(f, _)| f);
        let msg = self.apply_streaming_auto_optimize_for_kinds(
            hw,
            game_kind,
            &game_drive,
            cache_kind,
            &cache_drive,
            cache_free_gb,
        );
        let ssd_free_gb = hw.fastest_ssd.and_then(|l| crate::gpu::drive_space_gb(&format!(r"{l}:\")).map(|(f, _)| f));
        self.pipelines_on_ssd = auto_pipelines_on_ssd(cache_kind.is_hdd(), &self.cache_root, hw.fastest_ssd, ssd_free_gb);
        match hw.fastest_ssd {
            Some(l) if self.pipelines_on_ssd => msg + &format!(", pipelines on {l}:"),
            _ => msg,
        }
    }

    /// Deterministic compatibility entry point accepting legacy `(is_hdd, drive_label)` pairs.
    #[cfg(test)]
    pub fn apply_streaming_auto_optimize_with(
        &mut self,
        hw: &HardwareInfo,
        game_is_hdd: bool,
        game_drive: &str,
        cache_is_hdd: bool,
        cache_drive: &str,
        cache_free_gb: Option<f64>,
    ) -> String {
        let game_kind = StorageKind::from_label_hint(game_is_hdd, game_drive);
        let cache_kind = StorageKind::from_label_hint(cache_is_hdd, cache_drive);
        self.apply_streaming_auto_optimize_for_kinds(
            hw,
            game_kind,
            game_drive,
            cache_kind,
            cache_drive,
            cache_free_gb,
        )
    }

    /// Per-tier deterministic Streaming & Threads tuning across NVMe SSD, SATA SSD, 7200/5400 RPM HDD, and mixed storage.
    pub fn apply_streaming_auto_optimize_for_kinds(
        &mut self,
        hw: &HardwareInfo,
        game_kind: StorageKind,
        game_drive: &str,
        cache_kind: StorageKind,
        cache_drive: &str,
        cache_free_gb: Option<f64>,
    ) -> String {
        // --- Storage & Streaming Auto-Optimize ---
        let game_is_hdd = game_kind.is_hdd();
        let cache_is_hdd = cache_kind.is_hdd();
        let mixed_hdd_ssd = game_is_hdd && !cache_is_hdd;
        let is_5400 = game_kind == StorageKind::Hdd5400;
        let is_nvme_pair = game_kind == StorageKind::NvmeSsd && !cache_is_hdd;

        self.dstorage_hdd_io = game_is_hdd;
        self.hdd_layout_enabled = game_is_hdd;
        self.ssd_shaders_enabled = mixed_hdd_ssd;
        self.hdd_prefetch = game_is_hdd && hw.total_ram_mb >= 14_000 && !hw.page_file_short();

        // Distinct per-storage-tier DirectStorage worker, queue, coalescing, and staging presets.
        if !game_is_hdd {
            // SSD paths: unlock full concurrent DirectStorage speed, differentiated between NVMe vs SATA AHCI.
            self.hdd_concurrency = 2;
            self.hdd_overlapped_qd = 4;
            self.hdd_merge_gap_kb = 256;
            self.hdd_cache_mb = if hw.is_16gb_or_less() { 1536 } else { 2560 };
            if is_nvme_pair {
                self.dstorage_workers = if hw.logical_cpus <= 8 { 4 } else { (hw.logical_cpus as u32 / 2).clamp(6, 8) };
                self.dstorage_staging_mb = if hw.is_8gb_tier() || hw.total_ram_mb <= 10_000 {
                    128
                } else if hw.total_ram_mb < 28_000 {
                    256
                } else {
                    512
                };
            } else {
                // SATA SSD: keep AHCI queue saturation crisp without oversubscribing staging buffers.
                self.dstorage_workers = if hw.logical_cpus <= 8 { 3 } else { (hw.logical_cpus as u32 / 2).clamp(4, 6) };
                self.dstorage_staging_mb = if hw.is_8gb_tier() || hw.total_ram_mb <= 10_000 {
                    128
                } else {
                    256
                };
            }
        } else if is_5400 {
            // 5400 RPM HDD: strict sequential serialization + 512 KB coalescing so cutscenes and audio stay crackle-free.
            self.dstorage_workers = 2;
            self.hdd_concurrency = 1;
            self.hdd_overlapped_qd = 2;
            self.hdd_merge_gap_kb = 512;
            self.hdd_cache_mb = if mixed_hdd_ssd && !hw.is_8gb_tier() && !hw.is_16gb_or_less() { 2048 } else { 1536 };
            self.dstorage_staging_mb = 128;
        } else if mixed_hdd_ssd {
            // Mixed (7200 RPM HDD + SSD cache): higher NCQ depth and wider SSD store cutoffs.
            self.dstorage_workers = if hw.logical_cpus <= 6 { 3 } else { 4 };
            self.hdd_concurrency = 3;
            self.hdd_overlapped_qd = 8;
            self.hdd_merge_gap_kb = 512;
            self.hdd_cache_mb = if hw.is_8gb_tier() {
                1536
            } else if hw.is_16gb_or_less() {
                3072
            } else {
                4096
            };
            self.dstorage_staging_mb = if hw.is_8gb_tier() || hw.total_ram_mb <= 10_000 {
                128
            } else {
                256
            };
        } else {
            // Full HDD (7200 RPM HDD game + HDD cache): ordered NCQ reads with wider coalescing.
            self.dstorage_workers = if hw.logical_cpus <= 6 { 3 } else { 4 };
            self.hdd_concurrency = 3;
            self.hdd_overlapped_qd = 8;
            self.hdd_merge_gap_kb = 512;
            self.hdd_cache_mb = if hw.is_8gb_tier() || hw.is_16gb_or_less() { 1536 } else { 2560 };
            self.dstorage_staging_mb = if hw.is_8gb_tier() || hw.total_ram_mb <= 10_000 {
                128
            } else if hw.is_16gb_or_less() {
                192
            } else {
                256
            };
        }

        self.pipeline_binary_cache = true;
        self.vendor_cache_mode = VendorCacheMode::AutoDetect;

        self.pipeline_workers = if hw.logical_cpus <= 6 || hw.total_ram_mb <= 10_000 || is_5400 {
            2
        } else if hw.is_16gb_or_less() {
            if hw.logical_cpus <= 12 { 3 } else { 4 }
        } else if hw.cpu_topology.is_hybrid && hw.cpu_topology.e_cores >= 4 && hw.logical_cpus >= 12 {
            if hw.logical_cpus >= 20 && is_nvme_pair && !cache_is_hdd {
                8
            } else if hw.logical_cpus >= 16 {
                6
            } else {
                4
            }
        } else if hw.logical_cpus <= 12 || cache_is_hdd {
            4
        } else if hw.logical_cpus <= 16 || !is_nvme_pair {
            6
        } else {
            8
        };
        // Low Windows commit headroom risks virtual-memory OOM during parallel PSO compilation.
        if hw.page_file_short() || (hw.page_file_small(self.effective_console_series_x()) && hw.is_16gb_or_less()) {
            self.pipeline_workers = self.pipeline_workers.min(2);
            self.dstorage_staging_mb = self.dstorage_staging_mb.min(128);
        }

        self.opt_record_priority = true;
        self.lasting_live_wait_ms = 50;
        self.opus_async = true;
        self.thin_threads = auto_thin_threads(hw);
        self.pipeline_smooth = "auto".into();
        self.preload_before_launch = false;
        self.skip_startup_pipeline_hold = false;
        self.stream_budget_mb = auto_stream_budget_mb(hw);
        self.kept_mips_mb = auto_kept_mips_mb_for(hw);
        self.texture_store_cap_gb =
            cache_free_gb.map_or(0, |free| crate::gpu::recommended_store_cap_gb(cache_is_hdd, free));

        let tip = if cache_is_hdd {
            " — tip: move Cache Folder to an SSD"
        } else {
            ""
        };
        format!(
            "Streaming Auto-Optimized (Game: {game_drive} · Cache: {cache_drive}): HDD Reader {}, {} DS workers, {} MB staging, {} PSO workers, rec {}, stream budget {}, kept mips {}, store cap {}{tip}",
            if self.dstorage_hdd_io { "On" } else { "Off" },
            self.dstorage_workers,
            self.dstorage_staging_mb,
            self.pipeline_workers,
            if self.thin_threads == 0 { "auto".to_owned() } else { format!("{}T", self.thin_threads) },
            if self.stream_budget_mb == 0 { "auto".to_owned() } else { format!("{} MB", self.stream_budget_mb) },
            if self.kept_mips_mb == 0 { "auto".to_owned() } else { format!("{} MB", self.kept_mips_mb) },
            if self.texture_store_cap_gb == 0 { "auto".to_owned() } else { format!("{} GB", self.texture_store_cap_gb) },
        )
    }

    pub fn effective_vendor(&self, hw: &HardwareInfo) -> GpuVendor {
        self.vendor_cache_mode.resolve(hw)
    }

    /// Resolves `MIVC_PIPELINE_SMOOTH` (`Some(true/false)` override, or `None` for runtime default).
    pub fn effective_pipeline_smooth(&self, hw: &HardwareInfo) -> Option<bool> {
        match self.pipeline_smooth.trim().to_ascii_lowercase().as_str() {
            "on" | "1" | "true" => Some(true),
            "off" | "0" | "false" => Some(false),
            _ => {
                if hw.vendor == GpuVendor::Amd {
                    None
                } else if hw.is_16gb_or_less()
                    || hw.vram_mb <= 7_000
                    || self.dstorage_hdd_io
                    || hw.page_file_small(self.effective_console_series_x())
                {
                    Some(true)
                } else {
                    None
                }
            }
        }
    }

    pub fn effective_cache_dir(&self, hw: &HardwareInfo) -> PathBuf {
        Path::new(&self.cache_root).join(self.effective_vendor(hw).cache_subdir())
    }

    pub fn effective_console_series_x(&self) -> bool {
        match self.preset {
            HardwarePreset::XboxSeriesX => true,
            HardwarePreset::XboxSeriesS | HardwarePreset::LowMaxFps => false,
            HardwarePreset::Medium | HardwarePreset::High | HardwarePreset::Ultra => true,
            HardwarePreset::Custom => self.custom_console_series_x,
        }
    }

    pub fn shader_source_fingerprint(&self, hw: &HardwareInfo) -> String {
        use std::time::UNIX_EPOCH;
        let exe_path = Path::new(&self.game_exe);
        let (exe_len, exe_mtime) = std::fs::metadata(exe_path)
            .map(|m| {
                let ts = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                (m.len(), ts)
            })
            .unwrap_or((0, 0));
        let mut rpf_count = 0u64;
        let mut rpf_bytes = 0u64;
        let mut rpf_max_mtime = 0u64;
        if let Some(game_dir) = exe_path.parent()
            && let Ok(rd) = std::fs::read_dir(game_dir)
        {
            for e in rd.flatten() {
                if let Ok(meta) = e.metadata()
                    && meta.is_file()
                {
                    let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.ends_with(".rpf") || name.contains("shader") {
                        rpf_count += 1;
                        rpf_bytes = rpf_bytes.saturating_add(meta.len());
                        let ts = meta
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map_or(0, |d| d.as_secs());
                        rpf_max_mtime = rpf_max_mtime.max(ts);
                    }
                }
            }
        }
        format!(
            "{}:{exe_len}:{exe_mtime}:{rpf_count}:{rpf_bytes}:{rpf_max_mtime}",
            self.effective_vendor(hw).cache_subdir()
        )
    }

    pub fn config_file_path(&self) -> PathBuf {
        Path::new(&self.runtime_dir).join("miamivice_launcher.json")
    }

    pub fn controls_ini_path(&self) -> PathBuf {
        Path::new(&self.runtime_dir).join("controls.ini")
    }

    pub fn save_json_only(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(self.config_file_path(), json).map_err(|e| e.to_string())
    }

    pub fn load_or_default(hw: &HardwareInfo) -> Self {
        Self::load_from(&Self::config_candidates(), hw, true)
    }

    /// The saved config with its migrations applied in memory only: nothing is written back.
    pub fn load_readonly(hw: &HardwareInfo) -> Self {
        Self::load_from(&Self::config_candidates(), hw, false)
    }

    fn config_candidates() -> [PathBuf; 2] {
        [Self::default().config_file_path(), PathBuf::from("miamivice_launcher.json")]
    }

    fn load_from(candidates: &[PathBuf], hw: &HardwareInfo, save_migrated: bool) -> Self {
        let mut cfg = Self::default();
        let mut loaded_from_disk = false;
        for path in candidates {
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(parsed) = serde_json::from_str::<Self>(text.trim_start_matches('\u{FEFF}'))
            {
                cfg = parsed;
                loaded_from_disk = true;
                break;
            }
        }
        let mut migrated = false;
        if loaded_from_disk {
            migrated = cfg.migrate_texture_detail(hw.vram_mb);
            migrated |= cfg.apply_migrations();
        }
        if is_stale_dev_game_path(&cfg.game_exe) {
            cfg.game_exe.clear();
            if loaded_from_disk {
                migrated = true;
            }
        }
        if !is_valid_runtime_dir(Path::new(&cfg.runtime_dir)) {
            cfg.runtime_dir = detect_runtime_dir();
            if loaded_from_disk {
                migrated = true;
            }
        }
        cfg.frame_lock = cfg.frame_lock.min(FRAME_LOCK_UNLIMITED);
        if !matches!(cfg.frame_gen_multiplier, 2 | 3 | 4 | 8) {
            cfg.frame_gen_multiplier = 2;
        }
        if !hw.dxr_supported {
            cfg.ray_tracing = false;
        }
        cfg.auto_assign_ssd_paths(hw);
        if migrated && save_migrated {
            let _ = cfg.save_json_only();
        }
        cfg
    }

    /// Migrates legacy saved settings once when upgrading from an older revision.
    pub fn apply_migrations(&mut self) -> bool {
        let mut changed = false;
        if self.config_revision < 1 {
            self.skip_startup_pipeline_hold = false;
            changed = true;
        }
        if self.config_revision < 2 {
            if self.mip_lod_bias >= -0.05 {
                self.mip_lod_bias = -1.5;
            }
            changed = true;
        }
        if self.config_revision < 3 {
            self.keybinds.migrate_to_layout_v3();
            changed = true;
        }
        if self.config_revision < 4 {
            self.keybinds.migrate_to_layout_v4();
            changed = true;
        }
        // Reach was whole degrees before revision 5; it is tenths now, snapped to the runtime's choices.
        let old_reach = if self.config_revision < 5 { self.frame_warp_reach.saturating_mul(10) } else { self.frame_warp_reach };
        let reach = snap_frame_warp_reach(old_reach);
        if reach != self.frame_warp_reach {
            self.frame_warp_reach = reach;
            changed = true;
        }
        if self.config_revision < CURRENT_CONFIG_REVISION {
            self.config_revision = CURRENT_CONFIG_REVISION;
            changed = true;
        }
        changed
    }

    /// Before revision 6, 2048 and 4096 streamed full on >10.5 GB cards and one level down otherwise.
    /// Runs before `apply_migrations` so a stored choice keeps the level it streamed.
    pub fn migrate_texture_detail(&mut self, vram_mb: u64) -> bool {
        if self.config_revision >= 6 || !matches!(self.texture_max_dim, 2048 | 4096) {
            return false;
        }
        let old = if vram_mb > 10_500 { 0 } else { 2048 };
        let changed = old != self.texture_max_dim;
        self.texture_max_dim = old;
        changed
    }

    pub fn save_all(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(self.config_file_path(), &json).map_err(|e| e.to_string())?;

        let _ = self.write_controls_ini();
        self.sync_game_xml();
        Ok(())
    }

    /// Writes multi-context controls (`controls.ini`) including tap/hold and controller overrides.
    pub fn write_controls_ini(&self) -> PathBuf {
        let kb = &self.keybinds;
        let mut remap_lines = String::new();
        for (k, v) in &kb.controller_binds {
            remap_lines.push_str(&format!("{k} = {v}\r\n"));
        }
        // B is reload / back / unarmed melee; LMB triggers B when unarmed
        // (`lmb_melee`), since the game's unarmed punch is B while X jumps/climbs.
        let b_ini = kb.reload.to_ini_value();
        // The game's Y both enters vehicles and interacts, so both rows feed `y`
        // and `interact` (D-pad Right) stays unbound.
        let y_ini = [kb.enter_vehicle.to_ini_value(), kb.interact.to_ini_value()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        let is_lmb = |s: &str| matches!(s.trim().to_ascii_lowercase().as_str(), "mouseleft" | "mouse1" | "lmb");
        let lmb_on = if is_lmb(&kb.melee.primary) || is_lmb(&kb.melee.secondary) { 1 } else { 0 };
        let scroll_on = if kb.scroll_weapons { 1 } else { 0 };
        let or_none = |b: &ActionBind| {
            let v = b.to_ini_value();
            if v.is_empty() { "none".to_owned() } else { v }
        };
        let walk_ini = or_none(&kb.walk);
        let rsm_ini = or_none(&kb.right_stick_mouse);
        let wtab_ini = or_none(&kb.wheel_tab);
        let sprev_ini = or_none(&kb.shop_prev);
        let snext_ini = or_none(&kb.shop_next);
        let sexit_ini = or_none(&kb.shop_exit);
        let hb_ini = or_none(&kb.handbrake);
        let map_ini = or_none(&kb.map_shortcut);
        let body = format!(
            "# MiamiVice Multi-Context Controls (controls.ini)\r\n\
             [Controls]\r\n\
             scheme = {}\r\n\
             sensitivity = {:.3}\r\n\
             invert_y = {}\r\n\
             wheel_invert = {}\r\n\
             lmb_melee = {lmb_on}\r\n\
             scroll_weapons = {scroll_on}\r\n\
             keyboard_driving = {}\r\n\
             vehicle_auto_center = {}\r\n\
             move_up = {}\r\n\
             move_down = {}\r\n\
             move_left = {}\r\n\
             move_right = {}\r\n\
             a = {}\r\n\
             b = {}\r\n\
             x = {}\r\n\
             y = {}\r\n\
             interact = {}\r\n\
             lb = {}\r\n\
             rb = {}\r\n\
             ls = {}\r\n\
             rs = {}\r\n\
             focus = {}\r\n\
             walk = {walk_ini}\r\n\
             right_stick_mouse = {rsm_ini}\r\n\
             wheel_tab = {wtab_ini}\r\n\
             shop_prev = {sprev_ini}\r\n\
             shop_next = {snext_ini}\r\n\
             shop_exit = {sexit_ini}\r\n\
             handbrake = {hb_ini}\r\n\
             map = {map_ini}\r\n\
             horn = {}\r\n\
             radio_wheel = {}\r\n\
             headlights = {}\r\n\
             lt = {}\r\n\
             rt = {}\r\n\
             menu = {}\r\n\
             view = {}\r\n\
             confirm = {}\r\n\
             cancel = {}\r\n\
             dpad_up = {}\r\n\
             dpad_down = {}\r\n\
             dpad_left = {}\r\n\
             dpad_right = {}\r\n\
             \r\n\
             [OnFoot]\r\n\
             move_up = {}\r\n\
             move_down = {}\r\n\
             move_left = {}\r\n\
             move_right = {}\r\n\
             sprint = {}\r\n\
             jump = {}\r\n\
             crouch = {}\r\n\
             enter_vehicle = {}\r\n\
             interact = {}\r\n\
             cover = {}\r\n\
             reload = {}\r\n\
             melee = {}\r\n\
             holster = {}\r\n\
             waink_app = {}\r\n\
             radio_menu = {}\r\n\
             quick_nav = {}\r\n\
             partner_menu = {}\r\n\
             rest = {}\r\n\
             detonate = {}\r\n\
             cellphone = {}\r\n\
             \r\n\
             [InVehicle]\r\n\
             veh_up = {}\r\n\
             veh_down = {}\r\n\
             veh_left = {}\r\n\
             veh_right = {}\r\n\
             veh_rt = {}\r\n\
             veh_lt = {}\r\n\
             handbrake = {}\r\n\
             veh_y = {}\r\n\
             veh_horn = {}\r\n\
             veh_radio = {}\r\n\
             veh_rs = {}\r\n\
             aim_npc = {}\r\n\
             fire_driveby = {}\r\n\
             duck = {}\r\n\
             veh_headlights = {}\r\n\
             \r\n\
             [Aiming]\r\n\
             aim_lt = {}\r\n\
             aim_rt = {}\r\n\
             aim_lb = {}\r\n\
             aim_rb = {}\r\n\
             aim_focus = {}\r\n\
             aim_reload = {}\r\n\
             \r\n\
             [Melee]\r\n\
             strike = {}\r\n\
             block = {}\r\n\
             dodge = {}\r\n\
             grapple = {}\r\n\
             \r\n\
             [Aircraft]\r\n\
             throttle_up = {}\r\n\
             throttle_down = {}\r\n\
             yaw_left = {}\r\n\
             yaw_right = {}\r\n\
             landing_gear = {}\r\n\
             countermeasures = {}\r\n\
             \r\n\
             [CameraMenu]\r\n\
             cam_view = {}\r\n\
             cam_rs = {}\r\n\
             cam_menu = {}\r\n\
             map = {}\r\n\
             cam_dpad_up = {}\r\n\
             cam_confirm = {}\r\n\
             cam_cancel = {}\r\n\
             \r\n\
             [ControllerRemap]\r\n\
             {remap_lines}",
            kb.control_scheme,
            self.mouse_sensitivity,
            if self.invert_y { 1 } else { 0 },
            if kb.wheel_invert { 1 } else { 0 },
            if kb.drive_ws_triggers { 1 } else { 0 },
            if kb.vehicle_auto_center { 1 } else { 0 },
            kb.move_forward.to_ini_value(),
            kb.move_back.to_ini_value(),
            kb.move_left.to_ini_value(),
            kb.move_right.to_ini_value(),
            kb.sprint.to_ini_value(),
            b_ini,
            kb.jump.to_ini_value(),
            y_ini,
            "none",
            kb.weapon_wheel.to_ini_value(),
            kb.cover.to_ini_value(),
            kb.crouch_stealth.to_ini_value(),
            kb.look_behind.to_ini_value(),
            kb.special_ability.to_ini_value(),
            kb.horn.to_ini_value(),
            kb.radio_wheel.to_ini_value(),
            kb.veh_headlights.to_ini_value(),
            kb.aim.to_ini_value(),
            kb.fire.to_ini_value(),
            kb.pause_menu.to_ini_value(),
            kb.camera_mode.to_ini_value(),
            kb.accept.to_ini_value(),
            kb.back_cancel.to_ini_value(),
            kb.waink_app.to_ini_value(),
            kb.partner_menu.to_ini_value(),
            kb.radio_menu.to_ini_value(),
            kb.quick_nav.to_ini_value(),
            kb.move_forward.to_ini_value(),
            kb.move_back.to_ini_value(),
            kb.move_left.to_ini_value(),
            kb.move_right.to_ini_value(),
            kb.sprint.to_ini_value(),
            kb.jump.to_ini_value(),
            kb.crouch_stealth.to_ini_value(),
            kb.enter_vehicle.to_ini_value(),
            "none",
            kb.cover.to_ini_value(),
            kb.reload.to_ini_value(),
            kb.melee.to_ini_value(),
            kb.holster.to_ini_value(),
            kb.waink_app.to_ini_value(),
            kb.radio_menu.to_ini_value(),
            kb.quick_nav.to_ini_value(),
            kb.partner_menu.to_ini_value(),
            kb.rest.to_ini_value(),
            kb.detonate_explosives.to_ini_value(),
            kb.cellphone.to_ini_value(),
            kb.move_forward.to_ini_value(),
            kb.move_back.to_ini_value(),
            kb.steer_left.to_ini_value(),
            kb.steer_right.to_ini_value(),
            kb.drive_accel.to_ini_value(),
            kb.drive_brake.to_ini_value(),
            kb.handbrake.to_ini_value(),
            kb.enter_vehicle.to_ini_value(),
            kb.horn.to_ini_value(),
            kb.radio_wheel.to_ini_value(),
            kb.look_behind_veh.to_ini_value(),
            kb.veh_aim_npc.to_ini_value(),
            kb.veh_fire_driveby.to_ini_value(),
            kb.veh_duck.to_ini_value(),
            kb.veh_headlights.to_ini_value(),
            kb.aim.to_ini_value(),
            kb.fire.to_ini_value(),
            kb.weapon_wheel.to_ini_value(),
            kb.cover.to_ini_value(),
            kb.special_ability.to_ini_value(),
            kb.reload.to_ini_value(),
            kb.melee_strike.to_ini_value(),
            kb.melee_block.to_ini_value(),
            kb.melee_dodge.to_ini_value(),
            kb.melee_grapple.to_ini_value(),
            kb.air_throttle_up.to_ini_value(),
            kb.air_throttle_down.to_ini_value(),
            kb.air_yaw_left.to_ini_value(),
            kb.air_yaw_right.to_ini_value(),
            kb.air_landing_gear.to_ini_value(),
            kb.air_countermeasures.to_ini_value(),
            kb.camera_mode.to_ini_value(),
            kb.look_behind.to_ini_value(),
            kb.pause_menu.to_ini_value(),
            kb.map_shortcut.to_ini_value(),
            kb.phone.to_ini_value(),
            kb.accept.to_ini_value(),
            kb.back_cancel.to_ini_value(),
        );
        let p = self.controls_ini_path();
        let _ = std::fs::write(&p, body);
        p
    }

    /// The game's own `storage/settings/settings.xml` (the title's graphics options).
    pub fn game_settings_xml_path(&self) -> PathBuf {
        Path::new(&self.data_root).join("7952987A").join("storage").join("settings").join("settings.xml")
    }

    pub fn sync_game_xml(&self) {
        let xml_path = self.game_settings_xml_path();
        let Ok(mut xml) = std::fs::read_to_string(&xml_path) else {
            return;
        };
        let fps = if self.frame_lock == FRAME_LOCK_VSYNC || self.frame_lock > FRAME_LOCK_MAX_CAP {
            60
        } else {
            self.frame_lock.max(30)
        };
        let vsync = if self.frame_lock == FRAME_LOCK_VSYNC { "1" } else { "0" };
        let rt_str = if self.ray_tracing { "true" } else { "false" };

        xml = replace_xml_val(&xml, "desiredFPS", &fps.to_string());
        xml = replace_xml_val(&xml, "frameRateLimit", &fps.to_string());
        xml = replace_xml_val(&xml, "vSync", vsync);
        xml = replace_xml_val(&xml, "anisotropicFiltering", &self.anisotropic.to_string());
        xml = replace_xml_val(&xml, "rtDynamicShadows", rt_str);
        xml = replace_xml_val(&xml, "rtLODLightShadows", rt_str);
        let (res_w, res_h) = self.resolution.dims();
        xml = replace_nested_xml_dims(&xml, "uiResolution", res_w, res_h);
        xml = replace_nested_xml_dims(&xml, "resolutionFullscreen", res_w, res_h);
        xml = replace_xml_val(&xml, "lowFrequencySoundUpdate", "false");

        let is_low = self.preset == HardwarePreset::LowMaxFps || self.cpu_draw_boost;
        xml = replace_xml_val(&xml, "lodScale", &format!("{:.6}", self.lod_scale));
        xml = replace_xml_val(&xml, "grassLod", &format!("{:.6}", self.grass_lod));
        xml = replace_xml_val(&xml, "smallCullThreshold", &format!("{:.6}", self.small_cull_threshold));
        xml = replace_xml_val(&xml, "asyncComputeEnabled", if is_low { "false" } else { "true" });
        xml = replace_xml_val(&xml, "transferQueuesEnabled", if is_low { "false" } else { "true" });
        xml = replace_xml_val(&xml, "manualMipBias", &format!("{:.6}", self.mip_lod_bias));
        if self.upscaler != UpscalerChoice::Native {
            xml = replace_xml_val(&xml, "sharpenEnabled", "false");
            xml = replace_xml_val(&xml, "sharpenIntensity", "0.000000");
            xml = replace_xml_val(&xml, "fsrSharpen", "0.000000");
        }

        let (ss_q, wh_q, long_sh, part_sh) = match self.shadow_quality {
            0 => ("0.000000", "0.000000", "false", "false"),
            1 => ("0.500000", "0.500000", "false", "false"),
            2 => ("1.000000", "1.000000", "true", "true"),
            _ => ("1.000000", "1.000000", "true", "true"),
        };
        xml = replace_xml_val(&xml, "directionalScreenSpaceShadowQuality", ss_q);
        xml = replace_xml_val(&xml, "worldHeightShadowQuality", wh_q);
        xml = replace_xml_val(&xml, "shadowLongShadows", long_sh);
        xml = replace_xml_val(&xml, "shadowParticleShadows", part_sh);

        let (ssr, ssro, w_x, w_y) = match self.reflection_quality {
            0 => ("false", "0", "256", "128"),
            1 => ("true", "1", "256", "128"),
            2 => ("true", "2", "512", "256"),
            _ => ("true", "4", "512", "256"),
        };
        xml = replace_xml_val(&xml, "waterReflectionSSR", if self.water_quality > 0 { ssr } else { "false" });
        xml = replace_xml_val(&xml, "waterReflectionResX", if self.water_quality > 0 { w_x } else { "256" });
        xml = replace_xml_val(&xml, "waterReflectionResY", if self.water_quality > 0 { w_y } else { "128" });
        xml = replace_xml_val(&xml, "ssroSampleCount", ssro);
        xml = replace_xml_val(&xml, "decorationResolutionShift", if self.shadow_quality <= 1 { "1" } else { "0" });
        xml = replace_xml_val(&xml, "vehicleLodBias", if is_low { "1.000000" } else { "0.000000" });
        xml = replace_xml_val(&xml, "motionBlur", if self.motion_blur { "true" } else { "false" });
        xml = replace_xml_val(&xml, "maxTexUpgradesPerFrame", if self.preset == HardwarePreset::LowMaxFps { "3" } else { "5" });

        let _ = std::fs::write(&xml_path, xml);
        self.sync_engine_settings_ini();
    }

    /// Syncs quality, RT, and CPU draw sliders into `7952987A/settings.ini` while keeping user keys.
    pub fn sync_engine_settings_ini(&self) {
        let ini_path = self.engine_settings_ini_path();
        if ini_path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_err()) {
            return;
        }
        let _ = std::fs::write(ini_path, self.engine_settings_ini_text());
    }

    /// The game's `settings.ini` the runtime reads (beside its storage folder); `menu_style.ini` sits beside it.
    pub fn engine_settings_ini_path(&self) -> PathBuf {
        Path::new(&self.data_root).join("7952987A").join("settings.ini")
    }

    /// The `7952987A/settings.ini` text a sync would write, built in memory from the file on disk.
    pub fn engine_settings_ini_text(&self) -> String {
        let ini_path = self.engine_settings_ini_path();
        let existing = std::fs::read_to_string(&ini_path).unwrap_or_default();
        let line_ending = if existing.contains("\r\n") { "\r\n" } else { "\n" };
        let had_bom = existing.starts_with('\u{FEFF}');
        let mut lines: Vec<String> = existing
            .trim_start_matches('\u{FEFF}')
            .lines()
            .map(str::to_owned)
            .collect();

        let is_strict_low = self.preset == HardwarePreset::LowMaxFps;
        let is_low = is_strict_low || self.cpu_draw_boost;
        let quality_3 = |q: u8| match q {
            0 | 1 => "low",
            2 => "medium",
            _ => "high",
        };
        let ss_q = match self.shadow_quality {
            0 | 1 => "0",
            2 => "1",
            _ => "2",
        };
        let sh_toggle = if self.shadow_quality <= 1 { "off" } else { "on" };
        let sh_qual = quality_3(self.shadow_quality);
        let refl_qual = quality_3(self.reflection_quality);
        let ssro = match self.reflection_quality {
            0 | 1 => "1",
            2 => "2",
            _ => "4",
        };
        let water_qual = match self.water_quality {
            0 => "low",
            1 => "medium",
            _ => "high",
        };
        let water_ssr = if self.water_quality == 0 || self.reflection_quality == 0 {
            "off"
        } else {
            "on"
        };
        let (water_rx, water_ry) = if self.water_quality == 0 || self.reflection_quality <= 1 {
            ("256", "128")
        } else {
            ("512", "256")
        };

        let lod_s = nearest_choice(
            self.lod_scale,
            &[(0.25, "0.25"), (0.5, "0.5"), (0.75, "0.75"), (1.0, "1"), (1.5, "1.5"), (2.0, "2"), (4.0, "4")],
        );
        let grass_s = nearest_choice(
            self.grass_lod,
            &[(0.25, "0.25"), (0.5, "0.5"), (0.75, "0.75"), (1.0, "1"), (1.5, "1.5"), (2.0, "2"), (4.0, "4")],
        );
        let cull_s = nearest_choice(
            self.small_cull_threshold,
            &[(0.0, "0"), (0.5, "0.5"), (1.0, "1"), (2.0, "2"), (4.0, "4")],
        );
        let mip_s = if (self.mip_lod_bias + 1.5).abs() < 0.05 {
            "default"
        } else {
            nearest_choice(
                self.mip_lod_bias,
                &[(-2.0, "-2"), (-1.0, "-1"), (-0.5, "-0.5"), (0.0, "0"), (0.5, "0.5"), (1.0, "1")],
            )
        };

        upsert_ini_key(&mut lines, "picture", "motion_blur", if self.motion_blur { "on" } else { "off" });
        // --- DLSS RR / Neural Rendering / Reflex 2 Frame Warp (runtime reads these from [picture]) ---
        upsert_ini_key(&mut lines, "picture", "ray_reconstruction", if self.dlss_ray_reconstruction { "on" } else { "off" });
        upsert_ini_key(&mut lines, "picture", "neural_rendering", if self.dlss_neural_rendering { "on" } else { "off" });
        let nr_percent = |v: u32| match v {
            0..=37 => "25%",
            38..=62 => "50%",
            63..=87 => "75%",
            _ => "100%",
        };
        let nr_scale = nr_percent(self.dlss_neural_rendering_scale);
        upsert_ini_key(&mut lines, "picture", "neural_rendering_scale", nr_scale);
        upsert_ini_key(&mut lines, "picture", "neural_rendering_intensity", nr_percent(self.dlss_neural_rendering_intensity));
        let warp_on = self.reflex_frame_warp == TriState::On;
        upsert_ini_key(&mut lines, "picture", "frame_warp", if warp_on { "on" } else { "off" });
        upsert_ini_key(&mut lines, "picture", "frame_warp_reach", frame_warp_reach_text(self.frame_warp_reach));
        // The launcher's language drives the in-game menu at the next launch; `auto` leaves the OS choice.
        let lang = self.launcher_language.trim();
        let auto = lang.is_empty() || lang.eq_ignore_ascii_case("auto");
        upsert_ini_key(&mut lines, "picture", "language", if auto { "default" } else { lang });

        let rt_qual = if self.ray_tracing { "default" } else { "low" };
        let rt_sw = if self.ray_tracing { "on" } else { "off" };
        let pairs: [(&str, &str); 38] = [
            ("lod_scale", lod_s),
            ("grass_lod", grass_s),
            ("small_cull_threshold", cull_s),
            ("manual_mip_bias", mip_s),
            ("directional_shadow_quality", sh_qual),
            ("local_shadow_quality", sh_qual),
            ("shadow_soft_shadows", sh_qual),
            ("shadow_alpha_shadow_quality", sh_qual),
            ("shadow_grass_shadows", sh_qual),
            ("directional_screen_space_shadow_quality", ss_q),
            ("world_height_shadow_quality", ss_q),
            ("shadow_long_shadows", sh_toggle),
            ("shadow_particle_shadows", sh_toggle),
            ("shadow_alpha_tinted_shadows", sh_toggle),
            ("decoration_resolution_shift", if self.shadow_quality <= 1 { "1" } else { "default" }),
            ("rt_directional_shadows", rt_qual),
            ("rt_local_shadows", rt_qual),
            ("bvh_quality", rt_qual),
            ("rt_lod_light_shadows", rt_sw),
            ("rt_dynamic_shadows", rt_sw),
            ("reflection_quality", refl_qual),
            ("mirror_quality", refl_qual),
            ("ssro_sample_count", ssro),
            ("water_quality", water_qual),
            ("water_lighting_quality", water_qual),
            ("water_simulation_quality", water_qual),
            ("water_surface_wave_sim_quality", water_qual),
            ("water_tessellation_quality", water_qual),
            ("water_reflection_ssr", water_ssr),
            ("water_reflection_res_x", water_rx),
            ("water_reflection_res_y", water_ry),
            ("async_compute_enabled", if is_low { "off" } else { "default" }),
            ("transfer_queues_enabled", if is_strict_low { "off" } else { "default" }),
            ("vehicle_lod_bias", if is_low { "1" } else { "default" }),
            ("vehicle_hd_count", if is_low { "0" } else { "default" }),
            ("tree_quality", if is_low { "low" } else { "default" }),
            ("tree_tessellation_enabled", if is_low { "off" } else { "default" }),
            ("hair_simulation_quality", if is_low { "low" } else { "default" }),
        ];
        for (k, v) in pairs {
            upsert_ini_key(&mut lines, "untested", k, v);
        }
        let low_extra: [(&str, &str); 9] = [
            ("particle_quality", if is_low { "low" } else { "default" }),
            ("volumetrics_quality", if is_low { "low" } else { "default" }),
            ("volumetrics_lighting_quality", if is_low { "low" } else { "default" }),
            ("global_illumination_quality", if is_strict_low { "low" } else { "default" }),
            ("lighting_quality", if is_strict_low { "low" } else { "default" }),
            ("decal_quality", if is_low { "low" } else { "default" }),
            ("fur_display_quality", if is_low { "low" } else { "default" }),
            ("deepsurface_quality", if is_strict_low { "low" } else { "default" }),
            ("max_tex_upgrades_per_frame", if is_strict_low { "2" } else { "default" }),
        ];
        for (k, v) in low_extra {
            upsert_ini_key(&mut lines, "untested", k, v);
        }
        // Reset residual lighting/material/texture keys from older sessions before user advanced_options apply.
        for stale_key in [
            "timecycle_quality",
            "alpha_transmission",
            "subsurface_scatter_quality",
            "tessellation",
            "damage_models_enabled",
            "hair_gpu_memory_budget",
            "ped_prop_max_texture_quality",
            "vehicle_max_texture_quality",
            "weapon_max_texture_quality",
            "water_lighting_quality",
            "volumetrics_raymarch_resolution_unclamped",
        ] {
            upsert_ini_key(&mut lines, "untested", stale_key, "default");
        }
        // Advanced mode's choices go last; only options and choices the
        // runtime lists are written.
        let options = game_options(&self.data_root);
        for (id, value) in &self.advanced_options {
            let Some((section, key)) = id.split_once('.') else { continue };
            let ok = options
                .iter()
                .find(|o| o.section == section && o.key == key)
                .is_some_and(|o| value == "default" || o.choices.iter().any(|c| c == value));
            if ok {
                upsert_ini_key(&mut lines, section, key, value);
            }
        }

        let mut out = String::with_capacity(existing.len() + 1024);
        if had_bom {
            out.push('\u{FEFF}');
        }
        out.push_str(&lines.join(line_ending));
        out.push_str(line_ending);
        out
    }
}

/// Preset table values; hardware-dependent adjustments happen in `apply_preset_values`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresetValues {
    pub preset: HardwarePreset,
    /// The console the title sees.
    pub series_x: bool,
    /// Output size; a PC preset takes the largest the display offers up to it.
    pub resolution: (u32, u32),
    pub frame_lock: u32,
    pub upscale_quality: UpscaleQuality,
    pub sharpening: f32,
    /// Ray tracing where DXR is there and the card has `rt_min_vram_mb` or more.
    pub ray_tracing: bool,
    pub rt_min_vram_mb: u64,
    pub shadow_quality: u8,
    pub reflection_quality: u8,
    pub water_quality: u8,
    pub motion_blur: bool,
    pub cpu_draw_boost: bool,
    pub lod_scale: f32,
    pub grass_lod: f32,
    pub small_cull_threshold: f32,
    /// 0: no cap, which becomes 2048 on a card under 10 GB in a constrained system.
    pub texture_max_dim: u32,
    pub mip_lod_bias: f32,
    pub anisotropic: u32,
    /// 512 becomes 256 in a constrained system.
    pub dstorage_staging_mb: u32,
    /// PSO workers with under 8, 8 to 11, 12 to 15 and 16 or more threads.
    pub pipeline_workers: [u32; 4],
}

pub const PRESETS: [PresetValues; 6] = [
    PresetValues {
        preset: HardwarePreset::XboxSeriesX, series_x: true, resolution: (1920, 1080), frame_lock: FRAME_LOCK_UNLIMITED,
        upscale_quality: UpscaleQuality::Quality, sharpening: 0.10, ray_tracing: true, rt_min_vram_mb: 0,
        shadow_quality: 3, reflection_quality: 3, water_quality: 1, motion_blur: true, cpu_draw_boost: false,
        lod_scale: 1.0, grass_lod: 0.85, small_cull_threshold: 1.0,
        texture_max_dim: 0, mip_lod_bias: -1.5, anisotropic: 16, dstorage_staging_mb: 512, pipeline_workers: [2, 2, 4, 6],
    },
    PresetValues {
        preset: HardwarePreset::XboxSeriesS, series_x: false, resolution: (1280, 720), frame_lock: 30,
        upscale_quality: UpscaleQuality::Balanced, sharpening: 0.10, ray_tracing: false, rt_min_vram_mb: 0,
        shadow_quality: 2, reflection_quality: 2, water_quality: 1, motion_blur: true, cpu_draw_boost: false,
        lod_scale: 0.75, grass_lod: 0.55, small_cull_threshold: 1.25,
        texture_max_dim: 2048, mip_lod_bias: -1.5, anisotropic: 16, dstorage_staging_mb: 128, pipeline_workers: [2, 4, 4, 4],
    },
    PresetValues {
        preset: HardwarePreset::LowMaxFps, series_x: false, resolution: (1280, 720), frame_lock: FRAME_LOCK_UNLIMITED,
        upscale_quality: UpscaleQuality::Performance, sharpening: 0.15, ray_tracing: false, rt_min_vram_mb: 0,
        shadow_quality: 1, reflection_quality: 1, water_quality: 0, motion_blur: false, cpu_draw_boost: true,
        lod_scale: 0.45, grass_lod: 0.15, small_cull_threshold: 3.5,
        texture_max_dim: 1024, mip_lod_bias: -1.0, anisotropic: 16, dstorage_staging_mb: 128, pipeline_workers: [2, 2, 2, 2],
    },
    PresetValues {
        preset: HardwarePreset::Medium, series_x: true, resolution: (1920, 1080), frame_lock: FRAME_LOCK_UNLIMITED,
        upscale_quality: UpscaleQuality::Balanced, sharpening: 0.10, ray_tracing: false, rt_min_vram_mb: 0,
        shadow_quality: 2, reflection_quality: 2, water_quality: 1, motion_blur: true, cpu_draw_boost: false,
        lod_scale: 0.8, grass_lod: 0.55, small_cull_threshold: 1.25,
        texture_max_dim: 2048, mip_lod_bias: -1.5, anisotropic: 16, dstorage_staging_mb: 256, pipeline_workers: [2, 4, 4, 4],
    },
    PresetValues {
        preset: HardwarePreset::High, series_x: true, resolution: (1920, 1080), frame_lock: FRAME_LOCK_UNLIMITED,
        upscale_quality: UpscaleQuality::Quality, sharpening: 0.10, ray_tracing: false, rt_min_vram_mb: 0,
        shadow_quality: 3, reflection_quality: 3, water_quality: 1, motion_blur: true, cpu_draw_boost: false,
        lod_scale: 1.0, grass_lod: 0.75, small_cull_threshold: 1.0,
        texture_max_dim: 0, mip_lod_bias: -1.5, anisotropic: 16, dstorage_staging_mb: 512, pipeline_workers: [2, 4, 4, 6],
    },
    PresetValues {
        preset: HardwarePreset::Ultra, series_x: true, resolution: (2560, 1440), frame_lock: FRAME_LOCK_UNLIMITED,
        upscale_quality: UpscaleQuality::Quality, sharpening: 0.10, ray_tracing: true, rt_min_vram_mb: 12_000,
        shadow_quality: 3, reflection_quality: 3, water_quality: 2, motion_blur: true, cpu_draw_boost: false,
        lod_scale: 1.5, grass_lod: 1.0, small_cull_threshold: 0.75,
        texture_max_dim: 0, mip_lod_bias: -1.5, anisotropic: 16, dstorage_staging_mb: 512, pipeline_workers: [2, 4, 6, 8],
    },
];

/// The lowest game frame rate frame generation is paced to.
pub const FG_MIN_TITLE_FPS: u32 = 30;

/// Frame Gen multiplier and lock (`lock * mult == refresh_hz`, keeping `lock >= FG_MIN_TITLE_FPS`).
pub fn frame_gen_pacing(refresh_hz: u32, title_fps: u32, max_mult: u32) -> (Option<u32>, u32) {
    let refresh = crate::gpu::normalize_refresh_hz(refresh_hz);
    if title_fps >= refresh || refresh / 2 < FG_MIN_TITLE_FPS {
        return (None, refresh);
    }
    let mut mult = 2;
    for m in 2..=max_mult.clamp(2, 4) {
        if refresh / m < FG_MIN_TITLE_FPS {
            break;
        }
        mult = m;
        if refresh / m <= title_fps {
            break;
        }
    }
    (Some(mult), refresh / mult)
}

/// The table's values for `preset` (none for Custom).
pub fn preset_values(preset: HardwarePreset) -> Option<&'static PresetValues> {
    PRESETS.iter().find(|v| v.preset == preset)
}

/// The largest size the display offers up to `(w, h)`, else `(w, h)`.
fn fit_resolution(hw: &HardwareInfo, (w, h): (u32, u32)) -> DisplayResolution {
    hw.available_resolutions
        .iter()
        .copied()
        .filter(|&(aw, ah)| aw <= w && ah <= h)
        .max_by_key(|&(aw, ah)| u64::from(aw) * u64::from(ah))
        .map_or(DisplayResolution::new(w, h), |(aw, ah)| DisplayResolution::new(aw, ah))
}

impl LauncherConfig {
    /// The preset's row of [`PRESETS`], adjusted to the hardware.
    fn apply_preset_values(&mut self, preset: HardwarePreset, hw: &HardwareInfo) {
        let Some(v) = preset_values(preset) else { return };
        let constrained = hw.vram_mb <= 11_000 || hw.is_16gb_or_less();
        self.custom_console_series_x = v.series_x;
        self.resolution = if preset.is_pc() {
            fit_resolution(hw, v.resolution)
        } else {
            DisplayResolution::new(v.resolution.0, v.resolution.1)
        };
        self.frame_lock = v.frame_lock;
        self.upscaler = UpscalerChoice::Auto;
        self.upscale_quality = v.upscale_quality;
        self.sharpening = v.sharpening;
        self.frame_gen = FrameGenChoice::Auto;
        self.frame_gen_multiplier = 2;
        self.hudless_fg = true;
        self.ray_tracing = v.ray_tracing && hw.dxr_supported && hw.vram_mb >= v.rt_min_vram_mb;
        self.shader_replace_enabled = true;
        self.shadow_quality = v.shadow_quality;
        self.reflection_quality = v.reflection_quality;
        self.water_quality = v.water_quality;
        self.motion_blur = v.motion_blur;
        self.cpu_draw_boost = v.cpu_draw_boost;
        self.lod_scale = v.lod_scale;
        self.grass_lod = v.grass_lod;
        self.small_cull_threshold = v.small_cull_threshold;
        self.texture_max_dim = if v.texture_max_dim == 0 && hw.vram_mb < 10_000 && constrained { 2048 } else { v.texture_max_dim };
        self.mip_lod_bias = v.mip_lod_bias;
        self.anisotropic = v.anisotropic;
        self.dstorage_hdd_io = hw.game_is_hdd;
        self.dstorage_staging_mb = if v.dstorage_staging_mb == 512 && constrained { 256 } else { v.dstorage_staging_mb };
        self.thin_threads = 0;
        let tier = match hw.logical_cpus {
            0..=7 => 0,
            8..=11 => 1,
            12..=15 => 2,
            _ => 3,
        };
        self.pipeline_workers = v.pipeline_workers[tier];
    }
}

/// One in-game option as the runtime lists it in `settings-options.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameOption {
    pub key: String,
    pub section: String,
    /// `now`, `reset` or `start`: when a change from the F1 menu applies.
    pub applies: String,
    pub label: String,
    pub choices: Vec<String>,
    pub about: String,
}

impl GameOption {
    pub fn id(&self) -> String {
        format!("{}.{}", self.section, self.key)
    }

    /// The launcher section whose Advanced dropdown lists it: `display`,
    /// `upscaling`, `lighting`, `world` or `textures`.
    pub fn launcher_group(&self) -> &'static str {
        let k = self.key.as_str();
        match k {
            "language" | "resolution" | "frame_rate" | "desired_fps" | "sync_interval" | "hud_placement"
            | "hud_scale" | "exposure" | "gamma" | "graphics_quality_preset" | "map_msaa" => "display",
            "upscaler" | "upscaler_mode" | "upscaler_sharpening" | "sharpen_intensity" | "scaling_mode"
            | "taa" | "frame_generation" | "frame_generator" | "reflex" => "upscaling",
            "texture_detail" | "nvapi_cvv" | "texture_quality" | "texture_streaming_quality"
            | "max_tex_upgrades_per_frame" | "decal_quality" | "decoration_resolution_shift"
            | "deepsurface_quality" | "pom_quality" | "manual_mip_bias" => "textures",
            _ if k.starts_with("tex_lod_scale") || k.ends_with("max_texture_quality") => "textures",
            "mirror_quality" | "subsurface_scatter_quality" | "alpha_transmission" | "bvh_quality"
            | "lens_flares_screen_res_div_exponent" | "ssro_sample_count" | "timecycle_quality" => "lighting",
            _ if k.starts_with("motion_blur")
                || k.starts_with("rt_")
                || k.starts_with("water_")
                || k.starts_with("volumetrics")
                || k.contains("shadow")
                || k.contains("lighting")
                || k.contains("illumination")
                || k.contains("reflection") =>
            {
                "lighting"
            }
            _ => "world",
        }
    }
}

/// The advanced options Auto-Optimize sets, with their choices for a low, mid and high card.
pub const AUTO_ADVANCED_KEYS: [(&str, [&str; 3]); 13] = [
    ("tree_quality", ["low", "medium", "high"]),
    ("imposter_quality", ["low", "medium", "high"]),
    ("pom_quality", ["low", "medium", "high"]),
    ("shadow_soft_shadows", ["low", "medium", "high"]),
    ("shadow_grass_shadows", ["low", "medium", "high"]),
    ("shadow_long_shadows", ["off", "on", "on"]),
    ("shadow_particle_shadows", ["off", "off", "on"]),
    ("water_reflection_ssr", ["off", "on", "on"]),
    ("water_simulation_quality", ["low", "medium", "high"]),
    ("volumetrics_lighting_quality", ["low", "medium", "high"]),
    ("ped_max_texture_quality", ["medium", "high", "high"]),
    ("vehicle_hd_count", ["1", "2", "4"]),
    ("vrs_enabled", ["on", "off", "off"]),
];

// --- CPU & HDD Advanced Caps ---
/// Advanced INI overrides per GPU tier, respecting CPU draw boost and HDD streaming caps.
pub fn auto_advanced_options(
    tier: usize,
    cpu_low: bool,
    cpu_draw_boost: bool,
    slow_drive: bool,
    ray_tracing: bool,
) -> Vec<(&'static str, &'static str)> {
    let tier = tier.min(2);
    let mut out: Vec<(&str, &str)> = AUTO_ADVANCED_KEYS
        .iter()
        .map(|(key, values)| {
            let mut value = values[tier];
            if cpu_low {
                value = match *key {
                    "vehicle_hd_count" => "0",
                    "shadow_particle_shadows" | "shadow_long_shadows" => "off",
                    "tree_quality"
                    | "volumetrics_lighting_quality"
                    | "shadow_grass_shadows"
                    | "shadow_soft_shadows"
                    | "water_simulation_quality" => "low",
                    _ => value,
                };
            } else if cpu_draw_boost && slow_drive {
                value = match *key {
                    "vehicle_hd_count" => "0",
                    "shadow_particle_shadows" | "shadow_long_shadows" => "off",
                    "tree_quality"
                    | "volumetrics_lighting_quality"
                    | "shadow_grass_shadows"
                    | "shadow_soft_shadows"
                    | "imposter_quality" => "low",
                    "water_simulation_quality" => "low",
                    "ped_max_texture_quality" => "medium",
                    _ => value,
                };
            } else if cpu_draw_boost {
                value = match *key {
                    "tree_quality" | "volumetrics_lighting_quality" => "low",
                    "vehicle_hd_count" => "1",
                    "shadow_particle_shadows" => "off",
                    "shadow_soft_shadows"
                    | "shadow_grass_shadows"
                    | "water_simulation_quality" => values[tier.min(1)],
                    _ => value,
                };
            }
            if slow_drive {
                value = match *key {
                    "imposter_quality" => values[tier.min(1)],
                    "ped_max_texture_quality" => "medium",
                    "vehicle_hd_count" if !cpu_low => "1",
                    _ => value,
                };
            }
            (*key, value)
        })
        .collect();
    if ray_tracing {
        out.push(("rt_directional_shadows", if tier == 2 { "high" } else { "medium" }));
    }
    out
}

pub fn parse_game_options(text: &str) -> Vec<GameOption> {
    let valid = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 6 || !valid(f[0].trim()) || !valid(f[1].trim()) {
                return None;
            }
            Some(GameOption {
                key: f[0].trim().into(),
                section: f[1].trim().into(),
                applies: f[2].trim().into(),
                label: f[3].trim().into(),
                choices: f[4].split('|').map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()).collect(),
                about: f[5].trim().into(),
            })
        })
        .collect()
}

/// The runtime's option list as of this build, for a data folder the runtime
/// has not written one to yet (a fresh install).
const BUILTIN_GAME_OPTIONS: &str = include_str!("settings-options.default.txt");

type GameOptionsCache = (PathBuf, std::time::SystemTime, Vec<GameOption>);
static GAME_OPTIONS: std::sync::Mutex<Option<GameOptionsCache>> = std::sync::Mutex::new(None);

/// The runtime's option list for `data_root`, read again when the file changes.
pub fn game_options(data_root: &str) -> Vec<GameOption> {
    let path = Path::new(data_root).join("7952987A").join("settings-options.txt");
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut guard = GAME_OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some((p, t, v)), Some(m)) = (guard.as_ref(), mtime)
        && *p == path
        && *t == m
    {
        return v.clone();
    }
    let mut v = parse_game_options(&std::fs::read_to_string(&path).unwrap_or_default());
    if v.is_empty() {
        // Before the runtime's first start there is no list yet: use the one
        // this launcher was built with.
        v = parse_game_options(BUILTIN_GAME_OPTIONS);
    }
    *guard = mtime.map(|m| (path, m, v.clone()));
    v
}

/// Minimum free GB on target SSD before Auto-Optimize moves HDD pipeline caches there.
pub const PIPELINES_SSD_MIN_FREE_GB: f64 = 25.0;

/// Auto-Optimize's Pipelines On SSD: the cache folder is on a hard drive and an SSD on another
/// drive has [`PIPELINES_SSD_MIN_FREE_GB`] free.
pub fn auto_pipelines_on_ssd(cache_is_hdd: bool, cache_root: &str, fastest_ssd: Option<char>, ssd_free_gb: Option<f64>) -> bool {
    crate::runner::ssd_pipelines_dir_for(true, cache_root, cache_is_hdd, fastest_ssd, "nvidia").is_some()
        && ssd_free_gb.is_some_and(|g| g >= PIPELINES_SSD_MIN_FREE_GB)
}

/// Caps auto Frame Gen multiplier by VRAM/RAM/CPU/storage headroom to prevent heavy ghosting or WDDM spills.
pub fn auto_fg_max_mult(
    hw: &HardwareInfo,
    vram_tier: VramTier,
    ram_constrained: bool,
    pagefile_tight: bool,
) -> u32 {
    if hw.is_8gb_tier()
        || vram_tier == VramTier::Under6Gb
        || (vram_tier <= VramTier::Gb6 && ram_constrained && pagefile_tight)
    {
        0
    } else if vram_tier <= VramTier::Gb6
        || (vram_tier == VramTier::Gb8 && (hw.is_laptop() || ram_constrained))
        || (vram_tier == VramTier::Gb10 && ram_constrained)
        || hw.cpu_tier() <= CpuTier::Mid6C12T
        || hw.effective_game_storage_kind().is_hdd()
    {
        2
    } else if vram_tier == VramTier::Gb8 {
        3
    } else {
        4
    }
}

/// Auto-picks subrender recording worker count (`MIVC_SUBRENDER_WORKERS`), respecting hybrid P-cores.
pub fn auto_thin_threads(hw: &HardwareInfo) -> u32 {
    let frame_t = hw.effective_frame_threads();
    if hw.cpu_topology.is_hybrid {
        if frame_t <= 8 {
            5
        } else if frame_t <= 12 {
            6
        } else {
            8
        }
    } else if frame_t <= 8 {
        5
    } else if frame_t <= 12 {
        6
    } else {
        0
    }
}

/// Auto-picks `--stream-budget` in MB (0 = runtime auto) so 6-10 GB cards avoid WDDM spills.
pub fn auto_stream_budget_mb(hw: &HardwareInfo) -> u32 {
    if hw.vram_mb == 0 {
        0
    } else if hw.vram_mb < 5_500 {
        1600
    } else if hw.vram_mb <= 7_000 {
        1800
    } else if hw.vram_mb <= 9_500 && (hw.is_laptop() || hw.is_16gb_or_less()) {
        2400
    } else if hw.vram_mb <= 10_500 && hw.is_16gb_or_less() {
        3600
    } else {
        0
    }
}

pub fn auto_kept_mips_mb(vram_mb: u64) -> u32 {
    if vram_mb == 0 {
        0
    } else if vram_mb <= 7_000 {
        128
    } else if vram_mb <= 9_500 {
        192
    } else {
        0
    }
}

/// Returns auto-tuned kept mip cap considering both VRAM and 16 GB system RAM headroom.
pub fn auto_kept_mips_mb_for(hw: &HardwareInfo) -> u32 {
    let base = auto_kept_mips_mb(hw.vram_mb);
    if base > 0 {
        base
    } else if hw.game_is_hdd && hw.vram_mb >= 9_500 {
        512
    } else if hw.vram_mb > 0 && hw.vram_mb <= 10_500 && hw.total_ram_mb > 0 && hw.is_16gb_or_less() {
        256
    } else {
        0
    }
}

fn nearest_choice<'a>(val: f32, choices: &[(f32, &'a str)]) -> &'a str {
    choices
        .iter()
        .min_by(|a, b| (a.0 - val).abs().total_cmp(&(b.0 - val).abs()))
        .map_or("default", |c| c.1)
}

fn ini_line_key(line: &str) -> Option<&str> {
    let t = line.trim();
    if t.is_empty() || t.starts_with([';', '#', '[']) {
        return None;
    }
    t.split_once('=').map(|(k, _)| k.trim())
}

fn upsert_ini_key(lines: &mut Vec<String>, section: &str, key: &str, value: &str) {
    let formatted = format!("{key} = {value}");
    if let Some(pos) = lines
        .iter()
        .rposition(|l| ini_line_key(l).is_some_and(|k| k == key))
    {
        lines[pos] = formatted;
        return;
    }
    let header = format!("[{section}]");
    if let Some(sec_idx) = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case(&header))
    {
        let mut insert_at = sec_idx + 1;
        while insert_at < lines.len() && !lines[insert_at].trim().starts_with('[') {
            insert_at += 1;
        }
        while insert_at > sec_idx + 1 && lines[insert_at - 1].trim().is_empty() {
            insert_at -= 1;
        }
        lines.insert(insert_at, formatted);
        return;
    }
    if !lines.is_empty() && !lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.push(String::new());
    }
    lines.push(header);
    lines.push(formatted);
}

fn replace_nested_xml_dims(xml: &str, parent: &str, w: u32, h: u32) -> String {
    let open = format!("<{parent}>");
    let close = format!("</{parent}>");
    let Some(start) = xml.find(&open) else {
        return xml.to_string();
    };
    let Some(rel_end) = xml[start..].find(&close) else {
        return xml.to_string();
    };
    let end = start + rel_end + close.len();
    let mut block = xml[start..end].to_string();
    block = replace_xml_val(&block, "width", &w.to_string());
    block = replace_xml_val(&block, "height", &h.to_string());
    let mut out = String::with_capacity(xml.len() + 16);
    out.push_str(&xml[..start]);
    out.push_str(&block);
    out.push_str(&xml[end..]);
    out
}

fn replace_xml_val(xml: &str, tag: &str, new_val: &str) -> String {
    let needle = format!("<{tag} value=\"");
    let Some(pos) = xml.find(&needle) else {
        return xml.to_string();
    };
    let start = pos + needle.len();
    let Some(rel_end) = xml[start..].find('"') else {
        return xml.to_string();
    };
    let mut out = String::with_capacity(xml.len() + 16);
    out.push_str(&xml[..start]);
    out.push_str(new_val);
    out.push_str(&xml[start + rel_end..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rdr2_defaults_and_controls_ini_avoid_flat_key_clobber() {
        let mut cfg = LauncherConfig::default();
        let tmp = std::env::temp_dir().join(format!("mivc_cfg_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        cfg.data_root = tmp.to_string_lossy().into_owned();
        cfg.runtime_dir = tmp.to_string_lossy().into_owned();

        assert_eq!(cfg.keybinds.enter_vehicle.primary, "F");
        assert_eq!(cfg.keybinds.interact.primary, "E");
        assert_eq!(cfg.keybinds.crouch_stealth.primary, "LControl");
        assert_eq!(cfg.keybinds.look_behind.primary, "C");
        assert_eq!(cfg.keybinds.look_behind.secondary, "Mouse3");
        assert_eq!(cfg.keybinds.reload.primary, "R");
        assert_eq!(cfg.keybinds.melee.primary, "MouseLeft");
        assert_eq!(cfg.keybinds.special_ability.primary, "CapsLock");
        assert_eq!(cfg.keybinds.special_ability.secondary, "");
        assert!((cfg.sharpening - 0.10).abs() < 1e-6);

        let ini_path = cfg.write_controls_ini();
        let text = std::fs::read_to_string(&ini_path).unwrap();
        assert!(text.contains("y = tap:F,E\r\n"), "{text}");
        assert!(text.contains("b = tap:R\r\n"), "{text}");
        assert!(text.contains("interact = none\r\n"), "{text}");
        assert!(text.contains("focus = CapsLock\r\n"), "{text}");
        assert!(text.contains("ls = LControl\r\n"), "{text}");
        assert!(text.contains("rs = C,Mouse3\r\n"), "{text}");
        assert!(text.contains("handbrake = Space\r\n"), "{text}");
        assert!(text.contains("map = tap:M\r\n"), "{text}");
        assert!(text.contains("lmb_melee = 1\r\n"), "{text}");
        assert!(text.contains("scroll_weapons = 1\r\n"), "{text}");
        assert!(text.contains("walk = hold:LAlt\r\n"), "{text}");
        assert!(text.contains("right_stick_mouse = hold:RAlt\r\n"), "{text}");
        assert!(text.contains("wheel_tab = R,Mouse3\r\n"), "{text}");
        assert!(text.contains("shop_prev = Q\r\n"), "{text}");
        assert!(text.contains("shop_next = E\r\n"), "{text}");
        assert!(text.contains("shop_exit = Escape\r\n"), "{text}");
        assert!(text.contains("horn = tap:E\r\n"), "{text}");
        assert!(text.contains("radio_wheel = hold:Q\r\n"), "{text}");
        assert!(text.contains("headlights = tap:H\r\n"), "{text}");
        // Later sections must not overwrite [Controls] b / interact / ls / lb.
        assert_eq!(text.matches("\nb = ").count(), 1);
        assert_eq!(text.matches("\ninteract = none").count(), 2); // [Controls] + [OnFoot] agree

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_game_xml_applies_mip_lod_bias_and_disables_redundant_sharpening() {
        let mut cfg = LauncherConfig::default();
        let tmp = std::env::temp_dir().join(format!("mivc_xml_test_{}", std::process::id()));
        let settings_dir = tmp.join("7952987A").join("storage").join("settings");
        std::fs::create_dir_all(&settings_dir).unwrap();
        let xml_path = settings_dir.join("settings.xml");
        std::fs::write(
            &xml_path,
            "<rage><manualMipBias value=\"1.063432\" /><sharpenEnabled value=\"true\" /><sharpenIntensity value=\"1.000000\" /><fsrSharpen value=\"0.200000\" /></rage>",
        )
        .unwrap();

        cfg.data_root = tmp.to_string_lossy().into_owned();
        cfg.upscaler = UpscalerChoice::NvidiaDlss;
        cfg.mip_lod_bias = -0.5;
        cfg.sync_game_xml();

        let out = std::fs::read_to_string(&xml_path).unwrap();
        assert!(out.contains("<manualMipBias value=\"-0.500000\" />"), "{out}");
        assert!(out.contains("<sharpenEnabled value=\"false\" />"), "{out}");
        assert!(out.contains("<sharpenIntensity value=\"0.000000\" />"), "{out}");
        assert!(out.contains("<fsrSharpen value=\"0.000000\" />"), "{out}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sync_engine_settings_ini_writes_valid_choices_and_preserves_existing_keys() {
        let mut cfg = LauncherConfig::default();
        let tmp = std::env::temp_dir().join(format!("mivc_ini_sync_{}", std::process::id()));
        let title_dir = tmp.join("7952987A");
        std::fs::create_dir_all(&title_dir).unwrap();
        let ini_path = title_dir.join("settings.ini");
        std::fs::write(
            &ini_path,
            "; keep comment\n[picture]\nlanguage = default\ngamma = 25\n[untested]\nlod_scale = default\n[layer]\nnvapi_cvv = on\n",
        )
        .unwrap();

        cfg.data_root = tmp.to_string_lossy().into_owned();
        cfg.motion_blur = false;
        cfg.ray_tracing = false;
        cfg.shadow_quality = 1;
        cfg.reflection_quality = 1;
        cfg.water_quality = 0;
        cfg.lod_scale = 0.70373136;
        cfg.grass_lod = 0.5597015;
        cfg.small_cull_threshold = 3.5;
        cfg.mip_lod_bias = 1.0858209;
        cfg.cpu_draw_boost = true;
        cfg.sync_engine_settings_ini();

        let text = std::fs::read_to_string(&ini_path).unwrap();
        assert!(text.contains("; keep comment"), "{text}");
        assert!(text.contains("gamma = 25"), "{text}");
        assert!(text.contains("nvapi_cvv = on"), "{text}");
        assert!(text.contains("motion_blur = off"), "{text}");
        assert!(text.contains("lod_scale = 0.75"), "{text}");
        assert!(text.contains("grass_lod = 0.5"), "{text}");
        assert!(text.contains("small_cull_threshold = 4"), "{text}");
        assert!(text.contains("manual_mip_bias = 1"), "{text}");
        assert!(text.contains("rt_directional_shadows = low"), "{text}");
        assert!(text.contains("rt_dynamic_shadows = off"), "{text}");
        assert!(text.contains("directional_shadow_quality = low"), "{text}");
        assert!(text.contains("directional_screen_space_shadow_quality = 0"), "{text}");
        assert!(text.contains("world_height_shadow_quality = 0"), "{text}");
        assert!(text.contains("vehicle_hd_count = 0"), "{text}");
        assert!(text.contains("async_compute_enabled = off"), "{text}");
        assert!(text.contains("tree_quality = low"), "{text}");
        // CPU draw-call boost must not downgrade GI/lighting quality or mip upgrade rate on non-LowMaxFps presets.
        assert!(text.contains("global_illumination_quality = default"), "{text}");
        assert!(text.contains("lighting_quality = default"), "{text}");
        assert!(text.contains("max_tex_upgrades_per_frame = default"), "{text}");
        assert!(text.contains("decoration_resolution_shift = 1"), "{text}");

        cfg.cpu_draw_boost = false;
        cfg.shadow_quality = 3;
        cfg.mip_lod_bias = -1.5;
        cfg.sync_engine_settings_ini();
        let text2 = std::fs::read_to_string(&ini_path).unwrap();
        assert!(text2.contains("async_compute_enabled = default"), "{text2}");
        assert!(text2.contains("tree_quality = default"), "{text2}");
        assert!(text2.contains("manual_mip_bias = default"), "{text2}");
        assert!(text2.contains("decoration_resolution_shift = default"), "{text2}");

        cfg.preset = HardwarePreset::LowMaxFps;
        cfg.sync_engine_settings_ini();
        let text3 = std::fs::read_to_string(&ini_path).unwrap();
        assert!(text3.contains("global_illumination_quality = low"), "{text3}");
        assert!(text3.contains("lighting_quality = low"), "{text3}");
        assert!(text3.contains("max_tex_upgrades_per_frame = 2"), "{text3}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn layout_v3_migration_moves_untouched_old_defaults_and_keeps_rebinds() {
        let mut cfg: LauncherConfig = serde_json::from_str(r#"{"config_revision": 2}"#).unwrap();
        let kb = &mut cfg.keybinds;
        kb.crouch_stealth = ActionBind::new("LControl", "", BindTrigger::Press);
        kb.enter_vehicle = ActionBind::new("E", "", BindTrigger::Tap);
        kb.interact = ActionBind::new("G", "", BindTrigger::Press);
        kb.melee = ActionBind::new("F", "", BindTrigger::Hold);
        // A user rebind of look behind must survive.
        kb.look_behind = ActionBind::new("B", "", BindTrigger::Press);
        assert!(cfg.apply_migrations());
        let kb = &cfg.keybinds;
        assert_eq!(kb.crouch_stealth.primary, "LControl");
        assert_eq!(kb.enter_vehicle.primary, "F");
        assert_eq!(kb.interact.primary, "E");
        assert_eq!(kb.melee.primary, "MouseLeft");
        assert_eq!(kb.look_behind.primary, "B");
        assert_eq!(cfg.config_revision, CURRENT_CONFIG_REVISION);
        assert!(!cfg.apply_migrations());
    }

    #[test]
    fn layout_v4_migration_moves_untouched_v3_defaults_to_rdr2_gtav_hybrid() {
        let mut cfg: LauncherConfig = serde_json::from_str(r#"{"config_revision": 3}"#).unwrap();
        let kb = &mut cfg.keybinds;
        kb.crouch_stealth = ActionBind::new("C", "", BindTrigger::Press);
        kb.look_behind = ActionBind::new("Mouse3", "", BindTrigger::Press);
        kb.look_behind_veh = ActionBind::new("X", "", BindTrigger::Press);
        assert!(cfg.apply_migrations());
        assert_eq!(cfg.keybinds.crouch_stealth.primary, "LControl");
        assert_eq!(cfg.keybinds.look_behind.primary, "C");
        assert_eq!(cfg.keybinds.look_behind.secondary, "Mouse3");
        assert_eq!(cfg.keybinds.look_behind_veh.primary, "X");
        assert_eq!(cfg.config_revision, CURRENT_CONFIG_REVISION);
    }

    #[test]
    fn legacy_config_migration_disables_skip_startup_pipeline_hold_and_fixes_mip_bias() {
        let mut cfg: LauncherConfig =
            serde_json::from_str(r#"{"skip_startup_pipeline_hold": true, "mip_lod_bias": 0.59538245}"#).unwrap();
        assert_eq!(cfg.config_revision, 0);
        assert!(cfg.skip_startup_pipeline_hold);

        assert!(cfg.apply_migrations());
        assert!(!cfg.skip_startup_pipeline_hold);
        assert!((cfg.mip_lod_bias - (-1.5)).abs() < 0.001);
        assert_eq!(cfg.config_revision, CURRENT_CONFIG_REVISION);

        // Revision 1 with legacy positive/zero mip_lod_bias migrates once to -1.5.
        let mut cfg_v1: LauncherConfig =
            serde_json::from_str(r#"{"config_revision": 1, "skip_startup_pipeline_hold": true, "mip_lod_bias": 0.0}"#).unwrap();
        assert!(cfg_v1.apply_migrations());
        assert!(cfg_v1.skip_startup_pipeline_hold);
        assert!((cfg_v1.mip_lod_bias - (-1.5)).abs() < 0.001);
        assert_eq!(cfg_v1.config_revision, CURRENT_CONFIG_REVISION);

        // Once migrated to revision 2, a user setting explicit values keeps them.
        cfg.skip_startup_pipeline_hold = true;
        cfg.mip_lod_bias = 0.5;
        assert!(!cfg.apply_migrations());
        assert!(cfg.skip_startup_pipeline_hold);
        assert!((cfg.mip_lod_bias - 0.5).abs() < 0.001);
    }

    #[test]
    fn auto_optimize_keeps_startup_pipeline_hold_enabled() {
        let mut cfg = LauncherConfig::default();
        cfg.skip_startup_pipeline_hold = true;
        let hw = HardwareInfo::default();
        let _ = cfg.apply_auto_optimize(&hw, true, true);
        assert!(!cfg.skip_startup_pipeline_hold);
    }

    #[test]
    fn default_config_has_no_hardcoded_dev_paths() {
        let cfg = LauncherConfig::default();
        assert!(cfg.game_exe.is_empty());
        assert!(!detect_runtime_dir().to_ascii_lowercase().contains(r"\ggs\miamivice"));
    }

    #[test]
    fn stale_dev_game_path_clears_only_when_missing() {
        assert!(is_stale_dev_game_path_with(
            r"F:\ggs\videogame2\game_scarlett_master.exe",
            false
        ));
        assert!(!is_stale_dev_game_path_with(
            r"F:\ggs\videogame2\game_scarlett_master.exe",
            true
        ));
        assert!(!is_stale_dev_game_path_with(
            r"D:\Games\Title\game_scarlett_master.exe",
            false
        ));
    }

    #[test]
    fn streaming_auto_optimize_tunes_by_selected_game_and_cache_storage() {
        let mut hw = HardwareInfo::default();
        hw.logical_cpus = 12;
        hw.total_ram_mb = 24_576;
        hw.vram_mb = 6_141;

        let mut cfg = LauncherConfig::default();
        cfg.skip_startup_pipeline_hold = true;
        cfg.vendor_cache_mode = VendorCacheMode::Amd;
        let msg_nvme = cfg.apply_streaming_auto_optimize_with(
            &hw,
            false,
            "F: SSD/NVMe",
            false,
            "C: SSD/NVMe",
            Some(120.0),
        );
        assert!(!cfg.dstorage_hdd_io);
        assert_eq!(cfg.dstorage_staging_mb, 256);
        assert!(cfg.pipeline_binary_cache);
        assert_eq!(cfg.vendor_cache_mode, VendorCacheMode::AutoDetect);
        assert_eq!(cfg.pipeline_workers, 4);
        assert!(!cfg.skip_startup_pipeline_hold);
        assert!(!msg_nvme.contains("move Cache Folder to an SSD"), "{msg_nvme}");

        // HDD game + SSD cache keeps the HDD reader on.
        hw.total_ram_mb = 16_384;
        hw.vram_mb = 10_051;
        let _ = cfg.apply_streaming_auto_optimize_with(
            &hw,
            true,
            "F: HDD",
            false,
            "C: SSD/NVMe",
            Some(80.0),
        );
        assert!(cfg.dstorage_hdd_io);
        assert_eq!(cfg.dstorage_staging_mb, 256);
        assert_eq!(cfg.pipeline_workers, 3);

        // HDD game + HDD cache emits the SSD tip.
        let msg_hdd_cache = cfg.apply_streaming_auto_optimize_with(
            &hw,
            true,
            "F: HDD",
            true,
            "D: HDD",
            Some(10.0),
        );
        assert!(cfg.dstorage_hdd_io);
        assert_eq!(cfg.pipeline_workers, 3);
        assert!(msg_hdd_cache.contains("move Cache Folder to an SSD"), "{msg_hdd_cache}");

        // High-end NVMe + NVMe system (32 GB RAM, 20T, 16 GB VRAM) unlocks 512 MB / 8 workers.
        hw.logical_cpus = 20;
        hw.total_ram_mb = 32_768;
        hw.vram_mb = 16_384;
        let _ = cfg.apply_streaming_auto_optimize_with(
            &hw,
            false,
            "D: SSD/NVMe",
            false,
            "C: SSD/NVMe",
            Some(200.0),
        );
        assert!(!cfg.dstorage_hdd_io);
        assert_eq!(cfg.dstorage_staging_mb, 512);
        assert_eq!(cfg.pipeline_workers, 8);
    }

    #[test]
    fn preset_table_covers_every_preset_and_rises_from_low_to_ultra() {
        for p in HardwarePreset::ALL {
            assert_eq!(preset_values(p).is_some(), p != HardwarePreset::Custom, "{p:?}");
        }
        assert!(HardwarePreset::CONSOLE.iter().all(|p| !p.is_pc()));
        assert!(HardwarePreset::PC.iter().filter(|p| **p != HardwarePreset::Custom).all(|p| p.is_pc()));
        let hw = HardwareInfo::default();
        let mut last = 0u32;
        for p in [HardwarePreset::LowMaxFps, HardwarePreset::Medium, HardwarePreset::High, HardwarePreset::Ultra] {
            let mut cfg = LauncherConfig::default();
            cfg.apply_preset(p, &hw);
            assert_eq!(cfg.preset, p);
            let score = u32::from(cfg.shadow_quality) + u32::from(cfg.reflection_quality) + cfg.anisotropic;
            assert!(score >= last, "{p:?}");
            last = score;
        }
    }

    #[test]
    fn console_presets_keep_their_values_from_the_table() {
        let mut hw = HardwareInfo::default();
        hw.vram_mb = 10_240;
        hw.logical_cpus = 12;
        hw.dxr_supported = true;
        let mut cfg = LauncherConfig::default();
        cfg.apply_preset(HardwarePreset::XboxSeriesX, &hw);
        assert!(cfg.custom_console_series_x);
        assert_eq!(cfg.resolution, DisplayResolution::new(1920, 1080));
        assert_eq!(cfg.texture_max_dim, 0);
        assert_eq!(cfg.dstorage_staging_mb, 256);
        assert_eq!(cfg.pipeline_workers, 4);
        assert!(cfg.ray_tracing);
        cfg.apply_preset(HardwarePreset::XboxSeriesS, &hw);
        assert!(!cfg.custom_console_series_x);
        assert_eq!(cfg.frame_lock, 30);
        assert_eq!(cfg.texture_max_dim, 2048);
        assert_eq!(cfg.dstorage_staging_mb, 128);
        assert!(!cfg.ray_tracing);
        cfg.apply_preset(HardwarePreset::Ultra, &hw);
        assert!(!cfg.ray_tracing, "Ultra keeps ray tracing for 12 GB cards and up");
    }

    #[test]
    fn auto_optimize_sets_advanced_options_the_runtime_lists() {
        // Choices as the runtime lists them (settings-options.txt).
        let listed = |key: &str| -> &[&str] {
            match key {
                "vehicle_hd_count" => &["0", "1", "2", "3", "4", "6", "8"],
                "shadow_long_shadows" | "shadow_particle_shadows" | "water_reflection_ssr" | "vrs_enabled" => &["off", "on"],
                _ => &["low", "medium", "high", "ultra"],
            }
        };
        for tier in 0..3 {
            for cpu_low in [false, true] {
                for cpu_draw_boost in [false, true] {
                    for slow_drive in [false, true] {
                        for rt in [false, true] {
                            let opts = auto_advanced_options(tier, cpu_low, cpu_draw_boost, slow_drive, rt);
                            assert_eq!(opts.len(), AUTO_ADVANCED_KEYS.len() + usize::from(rt));
                            for (k, v) in &opts {
                                assert!(listed(k).contains(v), "{k}={v}");
                            }
                            if cpu_low {
                                assert!(opts.contains(&("vehicle_hd_count", "0")) && opts.contains(&("shadow_particle_shadows", "off")));
                            }
                        }
                    }
                }
            }
        }
        assert!(auto_advanced_options(0, false, false, false, false).contains(&("tree_quality", "low")));
        assert!(auto_advanced_options(2, false, false, false, false).contains(&("tree_quality", "high")));

        let hw = HardwareInfo { vram_mb: 16_384, total_ram_mb: 32_768, logical_cpus: 16, gpu_tier: GpuTier::High, ..Default::default() };
        let mut cfg = LauncherConfig::default();
        cfg.advanced_options.insert("untested.tree_quality".into(), "ultra".into());
        cfg.advanced_options.insert("picture.gamma".into(), "15".into());
        let msg = cfg.apply_auto_optimize(&hw, true, true);
        assert!(msg.contains("advanced options set"), "{msg}");
        assert_eq!(cfg.advanced_options.get("untested.tree_quality").map(String::as_str), Some("high"));
        assert_eq!(cfg.advanced_options.get("picture.gamma").map(String::as_str), Some("15"));
    }

    #[test]
    fn auto_optimize_profiles_stay_within_the_card_and_system() {
        for vram in [4096u64, 6144, 8192, 10_240, 12_288, 16_384] {
            for ram in [16_384u64, 24_576, 32_768] {
                for (hdd, label) in [(true, "HDD"), (false, "SATA SSD"), (false, "NVMe")] {
                    let mut hw = HardwareInfo::default();
                    hw.vram_mb = vram;
                    hw.total_ram_mb = ram;
                    hw.commit_limit_mb = ram * 2;
                    hw.game_is_hdd = hdd;
                    hw.game_drive_label = label.into();
                    hw.dxr_supported = true;
                    hw.logical_cpus = 12;
                    hw.gpu_tier = if vram < 6_000 { GpuTier::Entry } else if vram < 11_000 { GpuTier::Mid } else { GpuTier::High };
                    let mut cfg = LauncherConfig::default();
                    let msg = cfg.apply_auto_optimize(&hw, true, true);
                    let case = format!("{vram} MB VRAM, {ram} MB RAM, {label}");
                    assert!(!msg.is_empty(), "{case}");
                    if vram < 12_000 {
                        assert!(!cfg.ray_tracing, "{case}");
                    }
                    if vram < 10_000 {
                        assert!(cfg.texture_max_dim != 0 && cfg.texture_max_dim <= 2048, "{case}");
                    }
                    if vram < 5_500 {
                        assert_eq!(cfg.texture_max_dim, 1024, "{case}");
                    }
                    assert_eq!(cfg.dstorage_hdd_io, hdd, "{case}");
                }
            }
        }
    }

    #[test]
    fn game_options_go_to_the_section_they_belong_to() {
        let group = |key: &str, section: &str| {
            GameOption {
                key: key.into(),
                section: section.into(),
                applies: "now".into(),
                label: key.into(),
                choices: Vec::new(),
                about: String::new(),
            }
            .launcher_group()
        };
        assert_eq!(group("resolution", "picture"), "display");
        assert_eq!(group("exposure", "picture"), "display");
        assert_eq!(group("upscaler_mode", "picture"), "upscaling");
        assert_eq!(group("frame_generator", "picture"), "upscaling");
        assert_eq!(group("motion_blur_scale", "picture"), "lighting");
        assert_eq!(group("directional_shadow_quality", "untested"), "lighting");
        assert_eq!(group("water_reflection_ssr", "untested"), "lighting");
        assert_eq!(group("rt_local_shadows", "untested"), "lighting");
        assert_eq!(group("tex_lod_scale_slod2", "untested"), "textures");
        assert_eq!(group("ped_max_texture_quality", "untested"), "textures");
        assert_eq!(group("texture_detail", "picture"), "textures");
        assert_eq!(group("lod_scale", "untested"), "world");
        assert_eq!(group("an_option_added_later", "untested"), "world");
    }

    #[test]
    fn a_fresh_data_folder_gets_the_built_in_option_list() {
        let dir = std::env::temp_dir().join(format!("mivc-fresh-options-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let opts = game_options(dir.to_str().unwrap());
        assert!(opts.len() > 50, "built-in list has {} options", opts.len());
        assert!(opts.iter().any(|o| o.key == "upscaler"));
        for group in ["display", "upscaling", "lighting", "world", "textures"] {
            assert!(opts.iter().any(|o| o.launcher_group() == group), "no options for {group}");
        }
    }

    #[test]
    fn advanced_options_are_written_after_the_preset_and_validated() {
        let root = std::env::temp_dir().join(format!("mivc-adv-{}", std::process::id()));
        let title = root.join("7952987A");
        std::fs::create_dir_all(&title).unwrap();
        std::fs::write(
            title.join("settings-options.txt"),
            "# header\nlod_scale\tuntested\tnow\tObject detail distance\t0.25|0.5|1|2|4\tDistance scale.\nbad key\tuntested\tnow\tX\ta\tb\n",
        )
        .unwrap();
        let opts = parse_game_options(&std::fs::read_to_string(title.join("settings-options.txt")).unwrap());
        assert_eq!(opts.len(), 1);
        assert_eq!(opts[0].id(), "untested.lod_scale");
        assert_eq!(opts[0].choices.len(), 5);
        let mut cfg = LauncherConfig::default();
        cfg.data_root = root.to_string_lossy().into_owned();
        cfg.advanced_options.insert("untested.lod_scale".into(), "2".into());
        cfg.advanced_options.insert("untested.unknown".into(), "1".into());
        cfg.advanced_options.insert("picture.x".into(), "evil\n[layer]".into());
        cfg.sync_engine_settings_ini();
        let ini = std::fs::read_to_string(title.join("settings.ini")).unwrap();
        assert!(ini.lines().any(|l| l.trim() == "lod_scale = 2"), "{ini}");
        assert!(!ini.contains("unknown"));
        assert!(!ini.contains("evil"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn streaming_auto_optimize_sets_texture_store_cap_from_cache_drive() {
        let hw = HardwareInfo::default();
        let mut cfg = LauncherConfig::default();
        cfg.apply_streaming_auto_optimize_with(&hw, false, "SSD", false, "SSD", Some(100.0));
        assert_eq!(cfg.texture_store_cap_gb, 32);
        cfg.apply_streaming_auto_optimize_with(&hw, true, "HDD", true, "HDD", Some(900.0));
        assert_eq!(cfg.texture_store_cap_gb, 2);
        cfg.texture_store_cap_gb = 64;
        cfg.apply_streaming_auto_optimize_with(&hw, false, "SSD", false, "SSD", None);
        assert_eq!(cfg.texture_store_cap_gb, 0);
    }

    #[test]
    fn streaming_auto_optimize_sets_memory_settings_by_card() {
        assert_eq!(auto_kept_mips_mb(0), 0);
        assert_eq!(auto_kept_mips_mb(5_920), 128);
        assert_eq!(auto_kept_mips_mb(8_192), 192);
        assert_eq!(auto_kept_mips_mb(10_240), 0);
        for (vram, budget, kept) in [(5_920, 1800, 128), (8_192, 0, 192), (10_240, 0, 0)] {
            let mut cfg = LauncherConfig { stream_budget_mb: 4000, kept_mips_mb: 768, ..LauncherConfig::default() };
            let hw = HardwareInfo { vram_mb: vram, logical_cpus: 12, total_ram_mb: 24_576, ..HardwareInfo::default() };
            let msg = cfg.apply_streaming_auto_optimize_with(&hw, false, "D:", false, "C:", Some(200.0));
            assert_eq!(cfg.stream_budget_mb, budget, "auto budget for {vram}");
            assert_eq!(cfg.kept_mips_mb, kept, "kept mips for {vram}");
            if budget == 0 {
                assert!(msg.contains("stream budget auto"), "{msg}");
            } else {
                assert!(msg.contains(&format!("stream budget {budget} MB")), "{msg}");
            }
        }
    }

    #[test]
    fn frame_gen_pacing_fills_the_screen_without_extra_frames() {
        assert_eq!(frame_gen_pacing(60, 30, 4), (Some(2), 30));
        assert_eq!(frame_gen_pacing(60, 60, 4), (None, 60));
        assert_eq!(frame_gen_pacing(144, 30, 4), (Some(4), 36));
        assert_eq!(frame_gen_pacing(144, 60, 4), (Some(3), 48));
        assert_eq!(frame_gen_pacing(144, 30, 2), (Some(2), 72));
        assert_eq!(frame_gen_pacing(240, 60, 8), (Some(4), 60));
        assert_eq!(frame_gen_pacing(75, 30, 4), (Some(2), 37));
        assert_eq!(frame_gen_pacing(50, 30, 4), (None, 50));
        assert_eq!(frame_gen_pacing(0, 30, 4), (Some(2), 30));
        assert_eq!(crate::gpu::normalize_refresh_hz(1), 60);
        assert_eq!(crate::gpu::normalize_refresh_hz(165), 165);
    }

    #[test]
    fn auto_optimize_fits_a_six_core_cpu_and_a_60_hz_1080p_screen() {
        let hw = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3080".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 10_051,
            dxr_supported: true,
            avx2_supported: true,
            total_ram_mb: 16_310,
            logical_cpus: 12,
            game_is_hdd: true,
            game_drive_label: "HDD".into(),
            gpu_tier: GpuTier::High,
            native_resolution: (1920, 1080),
            refresh_hz: 60,
            ..HardwareInfo::default()
        };
        let mut cfg = LauncherConfig {
            resolution: DisplayResolution::new(2560, 1440),
            motion_blur: true,
            frame_lock: FRAME_LOCK_VSYNC,
            ..LauncherConfig::default()
        };
        let msg = cfg.apply_auto_optimize(&hw, true, true);
        assert_eq!(cfg.resolution, DisplayResolution::new(1920, 1080), "{msg}");
        assert_eq!(cfg.upscale_quality, UpscaleQuality::Quality, "{msg}");
        let fg = cfg.resolve_frame_gen(&hw, true, true);
        assert!(fg.active, "{msg}");
        assert_eq!(cfg.frame_lock * fg.effective_mult, 60, "{msg}");
        assert!(!cfg.motion_blur, "{msg}");
        assert!(!cfg.allow_tearing, "{msg}");
        assert!(cfg.shadow_quality <= 1, "{msg}");
        assert!(cfg.cpu_draw_boost, "{msg}");
        assert_eq!(cfg.thin_threads, 6, "{msg}");
        assert_eq!(cfg.dstorage_staging_mb, 256, "{msg}");
        assert_eq!(cfg.pipeline_workers, 3, "{msg}");
        assert!(cfg.opt_record_priority && cfg.opus_async && cfg.lasting_live_wait_ms == 50, "{msg}");
        assert!((cfg.draw_scale - 0.45).abs() < 1e-6, "{msg}");
        assert!((cfg.crowd_density - 0.35).abs() < 1e-6 && (cfg.traffic_density - 0.35).abs() < 1e-6, "{msg}");
        assert_eq!(cfg.dlssg_sm86_sr, "precision", "{msg}");
        assert!(msg.contains("60 Hz") && msg.contains("30 fps lock"), "{msg}");
        // The game is on an HDD: the slow-drive caps on people, cars and detail.
        assert!(cfg.crowd_density <= 0.45 && cfg.traffic_density <= 0.45, "{msg}");
        assert!(cfg.lod_scale <= 0.70 && cfg.grass_lod <= 0.40, "{msg}");
        assert!(msg.contains("game on an HDD"), "{msg}");
        let ssd = HardwareInfo { game_is_hdd: false, ..hw.clone() };
        let ssd_msg = cfg.apply_auto_optimize(&ssd, true, true);
        assert!((cfg.crowd_density - 0.55).abs() < 1e-6 && (cfg.lod_scale - 0.70).abs() < 1e-6, "{ssd_msg}");
        assert!((cfg.draw_scale - 0.70).abs() < 1e-6, "{ssd_msg}");
        assert!(!ssd_msg.contains("game on an HDD"), "{ssd_msg}");

        let fast = HardwareInfo { logical_cpus: 24, total_ram_mb: 32_768, refresh_hz: 60, ..hw.clone() };
        let _ = cfg.apply_auto_optimize(&fast, true, true);
        assert!(cfg.frame_gen == FrameGenChoice::Off, "a CPU that reaches 60 needs no frame generation");
        assert_eq!(cfg.frame_lock, 60);
    }

    #[test]
    fn pipelines_go_to_an_ssd_only_from_a_hard_drive_cache_with_room() {
        assert!(auto_pipelines_on_ssd(true, r"F:\ggs\cacge", Some('C'), Some(30.0)));
        assert!(!auto_pipelines_on_ssd(true, r"F:\ggs\cacge", Some('C'), Some(20.0)));
        assert!(!auto_pipelines_on_ssd(true, r"F:\ggs\cacge", Some('C'), None));
        assert!(!auto_pipelines_on_ssd(false, r"C:\miamivice-cache", Some('C'), Some(300.0)));
        assert!(!auto_pipelines_on_ssd(true, r"c:\miamivice-cache", Some('C'), Some(300.0)));
        assert!(!auto_pipelines_on_ssd(true, r"F:\ggs\cacge", None, Some(300.0)));
    }

    #[test]
    fn auto_optimize_6gb_vram_with_sufficient_ram_keeps_2048_textures_and_series_s() {
        let mut hw = HardwareInfo::default();
        hw.gpu_name = "NVIDIA GeForce RTX 4050 Laptop GPU".into();
        hw.gpu_tier = GpuTier::Entry;
        hw.vram_mb = 5920;
        hw.total_ram_mb = 24_284;
        hw.logical_cpus = 12;
        hw.game_is_hdd = false;

        let mut cfg = LauncherConfig::default();
        let _ = cfg.apply_auto_optimize(&hw, true, true);
        assert_eq!(cfg.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(cfg.texture_max_dim, 2048);
        assert!(!cfg.ray_tracing);
        assert_eq!(cfg.resolution, DisplayResolution::new(1920, 1080));

        hw.vram_mb = 4096;
        let _ = cfg.apply_auto_optimize(&hw, true, true);
        assert_eq!(cfg.texture_max_dim, 1024);
    }

    #[test]
    fn auto_optimize_on_mid_cpu_and_hdd_keeps_draw_and_streaming_caps_in_ini() {
        let root = std::env::temp_dir().join(format!("mivc-auto-opt-ini-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let hw = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3080".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 10_051,
            dxr_supported: true,
            avx2_supported: true,
            total_ram_mb: 16_310,
            logical_cpus: 12,
            game_is_hdd: true,
            game_drive_label: "HDD".into(),
            gpu_tier: GpuTier::High,
            native_resolution: (1920, 1080),
            refresh_hz: 60,
            ..HardwareInfo::default()
        };
        let mut cfg = LauncherConfig::default();
        cfg.data_root = root.to_string_lossy().into_owned();
        let _ = cfg.apply_auto_optimize(&hw, true, true);
        cfg.sync_engine_settings_ini();
        let ini = std::fs::read_to_string(root.join("7952987A").join("settings.ini")).unwrap();
        for expected in [
            "tree_quality = low",
            "volumetrics_lighting_quality = low",
            "shadow_grass_shadows = low",
            "shadow_soft_shadows = low",
            "shadow_particle_shadows = off",
            "vehicle_hd_count = 1",
            "imposter_quality = medium",
            "ped_max_texture_quality = medium",
        ] {
            assert!(ini.lines().any(|l| l.trim() == expected), "missing `{expected}` in settings.ini:\n{ini}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_drs_keys_deserialize_cleanly_and_never_serialize() {
        let legacy_json = r#"{
            "drs_target_fps": 60,
            "drs_min_scale": 0.45,
            "upscale_quality": "Balanced"
        }"#;
        let cfg: LauncherConfig = serde_json::from_str(legacy_json).expect("legacy drs keys must deserialize");
        assert_eq!(cfg.upscale_quality, UpscaleQuality::Balanced);
        let serialized = serde_json::to_string_pretty(&cfg).unwrap();
        assert!(!serialized.contains("drs_"), "must never emit DRS keys:\n{serialized}");
    }

    #[test]
    fn auto_optimize_resolves_upscaler_sdk_without_drs() {
        let hw = HardwareInfo {
            gpu_name: "AMD Radeon RX 6700 XT".into(),
            vendor: GpuVendor::Amd,
            vram_mb: 12_272,
            dxr_supported: true,
            avx2_supported: true,
            total_ram_mb: 15_560,
            logical_cpus: 12,
            game_is_hdd: false,
            game_storage_kind: StorageKind::NvmeSsd,
            game_drive_label: "SSD/NVMe".into(),
            gpu_tier: GpuTier::Mid,
            native_resolution: (1920, 1080),
            refresh_hz: 60,
            ..HardwareInfo::default()
        };
        let mut cfg = LauncherConfig::default();
        let _ = cfg.apply_auto_optimize(&hw, false, false);
        assert_eq!(cfg.upscaler, UpscalerChoice::Auto);

        let mut cfg_fsr = LauncherConfig::default();
        let _ = cfg_fsr.apply_auto_optimize(&hw, false, true);
        assert_eq!(cfg_fsr.upscaler, UpscalerChoice::AmdFsr);
    }

    #[test]
    fn auto_optimize_splits_budget_4c8t_from_mid_6c12t_and_caps_16t_hdd_shadows() {
        let base_4c8t = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3060".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 12_288,
            avx2_supported: true,
            total_ram_mb: 16_384,
            logical_cpus: 8,
            game_is_hdd: false,
            game_drive_label: "SSD/NVMe".into(),
            gpu_tier: GpuTier::Mid,
            native_resolution: (1920, 1080),
            ..HardwareInfo::default()
        };
        let mut cfg_8t = LauncherConfig::default();
        let msg_8t = cfg_8t.apply_auto_optimize(&base_4c8t, true, false);
        assert!(msg_8t.contains("Budget CPU"), "{msg_8t}");
        assert!((cfg_8t.draw_scale - 0.60).abs() < 1e-6);
        assert!((cfg_8t.crowd_density - 0.45).abs() < 1e-6);

        let hdd_16t = HardwareInfo {
            gpu_tier: GpuTier::High,
            vram_mb: 16_384,
            dxr_supported: true,
            total_ram_mb: 32_768,
            logical_cpus: 16,
            game_is_hdd: true,
            game_drive_label: "HDD".into(),
            ..base_4c8t
        };
        let mut cfg_hdd16 = LauncherConfig::default();
        let _ = cfg_hdd16.apply_auto_optimize(&hdd_16t, true, false);
        assert!(cfg_hdd16.shadow_quality <= 2);
        assert!(!cfg_hdd16.ray_tracing);
    }

    #[test]
    fn auto_optimize_scales_4k_and_1440p_on_high_headroom_ssd_systems() {
        let high_4k = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 4090".into(),
            vendor: GpuVendor::Nvidia,
            vram_mb: 24_564,
            dxr_supported: true,
            avx2_supported: true,
            total_ram_mb: 32_768,
            logical_cpus: 16,
            game_is_hdd: false,
            game_drive_label: "SSD/NVMe".into(),
            gpu_tier: GpuTier::High,
            native_resolution: (3840, 2160),
            ..HardwareInfo::default()
        };
        let mut cfg_4k = LauncherConfig::default();
        let _ = cfg_4k.apply_auto_optimize(&high_4k, true, false);
        assert_eq!(cfg_4k.resolution, DisplayResolution::new(3840, 2160));
        assert_eq!(cfg_4k.upscale_quality, UpscaleQuality::Quality);

        let mid_1440p = HardwareInfo {
            gpu_name: "NVIDIA GeForce RTX 3060".into(),
            vram_mb: 12_288,
            gpu_tier: GpuTier::Mid,
            native_resolution: (2560, 1440),
            ..high_4k
        };
        let mut cfg_1440 = LauncherConfig::default();
        let _ = cfg_1440.apply_auto_optimize(&mid_1440p, true, false);
        assert_eq!(cfg_1440.resolution, DisplayResolution::new(2560, 1440));
        assert_eq!(cfg_1440.upscale_quality, UpscaleQuality::Balanced);
    }

    #[test]
    fn streaming_auto_optimize_sets_ssd_shaders_stage_tier_and_page_file_caps() {
        let mut cfg = LauncherConfig::default();
        let hw = HardwareInfo {
            vram_mb: 10_240,
            total_ram_mb: 32_768,
            commit_limit_mb: 65_536,
            logical_cpus: 12,
            ..HardwareInfo::default()
        };

        let _ = cfg.apply_streaming_auto_optimize_with(&hw, true, "F: HDD", false, "C: SSD/NVMe", Some(100.0));
        assert!(cfg.ssd_shaders_enabled);

        let _ = cfg.apply_streaming_auto_optimize_with(&hw, false, "D: SSD/NVMe", false, "C: SSD/NVMe", Some(100.0));
        assert!(!cfg.ssd_shaders_enabled);

        let _ = cfg.apply_streaming_auto_optimize_with(&hw, true, "F: HDD", true, "D: HDD", Some(100.0));
        assert!(!cfg.ssd_shaders_enabled);

        let short_pf = HardwareInfo {
            total_ram_mb: 24_284,
            commit_limit_mb: 25_819,
            logical_cpus: 16,
            ..hw
        };
        let _ = cfg.apply_streaming_auto_optimize_with(&short_pf, false, "D: SSD/NVMe", false, "C: SSD/NVMe", Some(100.0));
        assert!(cfg.pipeline_workers <= 2);
        assert!(cfg.dstorage_staging_mb <= 128);
    }

    #[test]
    fn auto_optimize_matrix_covers_14_hardware_and_storage_combinations() {
        let make_hw = |gpu: &str, vendor: GpuVendor, vram: u64, cpus: usize, ram: u64, commit: u64, storage: StorageKind, native: (u32, u32), hz: u32, cpu_name: &str| {
            HardwareInfo {
                gpu_name: gpu.into(),
                vendor,
                vram_mb: vram,
                dxr_supported: !gpu.contains("GTX "),
                avx2_supported: true,
                cpu_name: cpu_name.into(),
                total_ram_mb: ram,
                commit_limit_mb: commit,
                logical_cpus: cpus,
                game_is_hdd: storage.is_hdd(),
                game_storage_kind: storage,
                game_drive_label: storage.short_label().into(),
                gpu_tier: crate::gpu::classify_gpu(gpu, vram),
                native_resolution: native,
                refresh_hz: hz,
                ..HardwareInfo::default()
            }
        };

        // 1. Ryzen 5 3600X (6C/12T) + 16 GB RAM + RTX 3080 10 GB + 7200 RPM HDD
        let hw1 = make_hw("NVIDIA GeForce RTX 3080", GpuVendor::Nvidia, 10_051, 12, 16_384, 32_768, StorageKind::Hdd7200, (1920, 1080), 60, "AMD Ryzen 5 3600X");
        let mut c1 = LauncherConfig::default();
        let _ = c1.apply_auto_optimize(&hw1, true, true);
        assert_eq!(c1.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(c1.resolution, DisplayResolution::new(1920, 1080));
        assert_eq!(c1.texture_max_dim, 2048);
        assert!(!c1.ray_tracing);
        assert!(c1.dstorage_hdd_io);
        assert_eq!(c1.thin_threads, 6);
        assert_eq!(c1.stream_budget_mb, 3600);
        assert_eq!(c1.kept_mips_mb, 512);
        assert_eq!(c1.hdd_cache_mb, 3072);
        assert_eq!(c1.effective_pipeline_smooth(&hw1), Some(true));

        // 1b. Friend's RTX 4050 Laptop (6 GB VRAM) + 4P+4E hybrid (12T/8P) + 24 GB RAM + 144 Hz + NVMe
        let mut hw_4050 = make_hw(
            "NVIDIA GeForce RTX 4050 Laptop GPU",
            GpuVendor::Nvidia,
            5_920,
            12,
            24_284,
            32_768,
            StorageKind::NvmeSsd,
            (1920, 1080),
            144,
            "13th Gen Intel(R) Core(TM) i5-13420H",
        );
        hw_4050.cpu_topology = crate::gpu::CpuTopology {
            physical_cores: 8,
            logical_cpus: 12,
            p_cores: 4,
            p_logical_cpus: 8,
            e_cores: 4,
            is_hybrid: true,
        };
        let mut c_4050 = LauncherConfig::default();
        let _ = c_4050.apply_auto_optimize(&hw_4050, true, false);
        assert_eq!(hw_4050.cpu_tier(), CpuTier::Budget4C8T);
        assert_eq!(c_4050.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(c_4050.upscale_quality, UpscaleQuality::Balanced);
        assert_eq!(c_4050.stream_budget_mb, 1800);
        assert_eq!(c_4050.kept_mips_mb, 128);
        assert_eq!(c_4050.thin_threads, 5);
        assert_eq!(c_4050.pipeline_workers, 4);
        assert!(!c_4050.ray_tracing);
        let fg_4050 = c_4050.resolve_frame_gen(&hw_4050, true, false);
        assert!(fg_4050.active && fg_4050.effective_mult == 2, "6 GB Ada MFG must cap at 2x, got {}", fg_4050.effective_mult);
        assert_eq!(c_4050.effective_pipeline_smooth(&hw_4050), Some(true));

        // 1c. RTX 4050 Laptop 6 GB + 16 GB RAM + tight pagefile disables FG to avoid OOM/spill
        let mut hw_4050_tight = hw_4050.clone();
        hw_4050_tight.total_ram_mb = 16_384;
        hw_4050_tight.commit_limit_mb = 20_480;
        let mut c_4050_tight = LauncherConfig::default();
        let _ = c_4050_tight.apply_auto_optimize(&hw_4050_tight, true, false);
        assert_eq!(c_4050_tight.frame_gen, FrameGenChoice::Off);
        assert_eq!(c_4050_tight.pipeline_workers, 2);
        assert_eq!(c_4050_tight.dstorage_staging_mb, 128);

        // 1d. RTX 4060 Laptop 8 GB + 6P+8E hybrid (20T/12P) + 32 GB RAM + 165 Hz NVMe
        let mut hw_4060 = make_hw(
            "NVIDIA GeForce RTX 4060 Laptop GPU",
            GpuVendor::Nvidia,
            8_192,
            20,
            32_768,
            49_152,
            StorageKind::NvmeSsd,
            (1920, 1080),
            165,
            "13th Gen Intel(R) Core(TM) i7-13700H",
        );
        hw_4060.cpu_topology = crate::gpu::CpuTopology {
            physical_cores: 14,
            logical_cpus: 20,
            p_cores: 6,
            p_logical_cpus: 12,
            e_cores: 8,
            is_hybrid: true,
        };
        let mut c_4060 = LauncherConfig::default();
        let _ = c_4060.apply_auto_optimize(&hw_4060, true, false);
        assert_eq!(hw_4060.cpu_tier(), CpuTier::Mid6C12T);
        assert_eq!(c_4060.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(c_4060.stream_budget_mb, 2400);
        assert_eq!(c_4060.kept_mips_mb, 192);
        assert_eq!(c_4060.thin_threads, 6);
        assert_eq!(c_4060.pipeline_workers, 8);
        assert_eq!(c_4060.dstorage_workers, 8);
        let fg_4060 = c_4060.resolve_frame_gen(&hw_4060, true, false);
        assert!(fg_4060.active && fg_4060.effective_mult == 2, "8 GB Ada laptop MFG must cap at 2x");

        // 2. Entry 4C/8T + 16 GB RAM + RTX 3050 8 GB + 5400 RPM HDD
        let hw2 = make_hw("NVIDIA GeForce RTX 3050", GpuVendor::Nvidia, 8_192, 8, 16_384, 32_768, StorageKind::Hdd5400, (1920, 1080), 60, "");
        let mut c2 = LauncherConfig::default();
        let _ = c2.apply_auto_optimize(&hw2, true, true);
        assert_eq!(c2.preset, HardwarePreset::XboxSeriesS);
        assert!(c2.cpu_draw_boost);
        assert_eq!(c2.hdd_concurrency, 1);
        assert_eq!(c2.hdd_merge_gap_kb, 512);
        assert!(c2.draw_scale <= 0.40);

        // 3. AMD RX 9060 XT 16 GB mid-tier guard + 8C/16T + 32 GB + NVMe SSD
        let hw3 = make_hw("AMD Radeon RX 9060 XT", GpuVendor::Amd, 16_384, 16, 32_768, 65_536, StorageKind::NvmeSsd, (3840, 2160), 144, "");
        let mut c3 = LauncherConfig::default();
        let _ = c3.apply_auto_optimize(&hw3, false, true);
        assert_eq!(hw3.gpu_tier, GpuTier::Mid);
        assert_eq!(c3.preset, HardwarePreset::XboxSeriesX);
        assert_eq!(c3.resolution, DisplayResolution::new(2560, 1440));
        assert_eq!(c3.texture_max_dim, 0);
        assert!(!c3.ray_tracing);

        // 4. AMD RX 9070 XT 16 GB + Ryzen 7 7800X3D (8C/16T X3D) + 32 GB + NVMe SSD
        let hw4 = make_hw("AMD Radeon RX 9070 XT", GpuVendor::Amd, 16_384, 16, 32_768, 65_536, StorageKind::NvmeSsd, (2560, 1440), 144, "AMD Ryzen 7 7800X3D 8-Core Processor");
        let mut c4 = LauncherConfig::default();
        let _ = c4.apply_auto_optimize(&hw4, false, true);
        assert_eq!(hw4.cpu_tier(), CpuTier::Ultra12CPlus);
        assert_eq!(c4.resolution, DisplayResolution::new(2560, 1440));
        assert_eq!(c4.upscale_quality, UpscaleQuality::Quality);
        assert_eq!(c4.shadow_quality, 3);
        assert!(!c4.cpu_draw_boost);

        // 5. Intel Arc B580 12 GB + 6C/12T + 24 GB + SATA SSD
        let hw5 = make_hw("Intel(R) Arc(TM) B580 Graphics", GpuVendor::Intel, 12_288, 12, 24_576, 49_152, StorageKind::SataSsd, (2560, 1440), 120, "");
        let mut c5 = LauncherConfig::default();
        let _ = c5.apply_auto_optimize(&hw5, false, false);
        assert_eq!(hw5.gpu_tier, GpuTier::Mid);
        assert_eq!(c5.preset, HardwarePreset::XboxSeriesX);
        assert_eq!(c5.texture_max_dim, 0);

        // 6. Intel Arc A380 6 GB + 4C/8T + 16 GB + SATA SSD
        let hw6 = make_hw("Intel(R) Arc(TM) A380 Graphics", GpuVendor::Intel, 6_144, 8, 16_384, 32_768, StorageKind::SataSsd, (1920, 1080), 60, "");
        let mut c6 = LauncherConfig::default();
        let _ = c6.apply_auto_optimize(&hw6, false, false);
        assert_eq!(c6.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(c6.texture_max_dim, 2048);

        // 7. NVIDIA RTX 4070 Laptop GPU (8 GB) + 16T + 16 GB + NVMe SSD
        let hw7 = make_hw("NVIDIA GeForce RTX 4070 Laptop GPU", GpuVendor::Nvidia, 8_192, 16, 16_384, 32_768, StorageKind::NvmeSsd, (2560, 1440), 165, "");
        let mut c7 = LauncherConfig::default();
        let _ = c7.apply_auto_optimize(&hw7, true, false);
        assert_eq!(hw7.gpu_tier, GpuTier::Mid);
        assert_eq!(c7.preset, HardwarePreset::XboxSeriesS);
        assert_eq!(c7.resolution, DisplayResolution::new(1920, 1080));
        assert_eq!(c7.texture_max_dim, 2048);

        // 8. NVIDIA RTX 5090 32 GB + 24T + 64 GB + NVMe SSD (4K)
        let hw8 = make_hw("NVIDIA GeForce RTX 5090", GpuVendor::Nvidia, 32_607, 24, 65_536, 98_304, StorageKind::NvmeSsd, (3840, 2160), 120, "");
        let mut c8 = LauncherConfig::default();
        let _ = c8.apply_auto_optimize(&hw8, true, false);
        assert_eq!(c8.preset, HardwarePreset::XboxSeriesX);
        assert_eq!(c8.resolution, DisplayResolution::new(3840, 2160));
        assert!(c8.ray_tracing);
        assert_eq!(c8.texture_max_dim, 0);

        // 9. NVIDIA RTX 2080 Ti 11 GB + 16T + 32 GB + SATA SSD
        let hw9 = make_hw("NVIDIA GeForce RTX 2080 Ti", GpuVendor::Nvidia, 11_264, 16, 32_768, 65_536, StorageKind::SataSsd, (2560, 1440), 144, "");
        let mut c9 = LauncherConfig::default();
        let _ = c9.apply_auto_optimize(&hw9, true, false);
        assert_eq!(hw9.gpu_tier, GpuTier::High);
        assert_eq!(c9.dlssg_sm86_sr, "precision");
        assert_eq!(c9.resolution, DisplayResolution::new(2560, 1440));

        // 10. AMD RX 5700 XT 8 GB + 12T + 16 GB + SATA SSD
        let hw10 = make_hw("AMD Radeon RX 5700 XT", GpuVendor::Amd, 8_192, 12, 16_384, 32_768, StorageKind::SataSsd, (1920, 1080), 75, "");
        let mut c10 = LauncherConfig::default();
        let _ = c10.apply_auto_optimize(&hw10, false, true);
        assert_eq!(hw10.gpu_tier, GpuTier::Mid);
        assert_eq!(c10.preset, HardwarePreset::XboxSeriesS);

        // 11. 16 GB RAM with tight pagefile forces Series S safety & caps textures/workers
        let hw11 = make_hw("NVIDIA GeForce RTX 4070", GpuVendor::Nvidia, 12_288, 16, 16_384, 20_480, StorageKind::NvmeSsd, (2560, 1440), 144, "");
        let mut c11 = LauncherConfig::default();
        let _ = c11.apply_auto_optimize(&hw11, true, false);
        assert_eq!(c11.preset, HardwarePreset::XboxSeriesS);
        assert!(!c11.ray_tracing);
        assert_eq!(c11.texture_max_dim, 2048);
        assert!(c11.pipeline_workers <= 2);

        // 12. 8 GB System RAM extreme constraint preserves non-empty preset without panic
        let hw12 = make_hw("NVIDIA GeForce RTX 3060", GpuVendor::Nvidia, 12_288, 8, 8_192, 16_384, StorageKind::SataSsd, (1920, 1080), 60, "");
        let mut c12 = LauncherConfig::default();
        let _ = c12.apply_auto_optimize(&hw12, true, false);
        assert_eq!(c12.preset, HardwarePreset::LowMaxFps);
        assert_eq!(c12.resolution, DisplayResolution::new(1280, 720));

        // 13-16. Distinct non-overlapping streaming presets across NVMe, SATA, Mixed, 7200 RPM, and 5400 RPM HDD
        let ref_hw = make_hw("NVIDIA GeForce RTX 4080", GpuVendor::Nvidia, 16_384, 20, 32_768, 65_536, StorageKind::NvmeSsd, (2560, 1440), 144, "");
        let mut s_nvme = LauncherConfig::default();
        let _ = s_nvme.apply_streaming_auto_optimize_for_kinds(&ref_hw, StorageKind::NvmeSsd, "C: NVMe SSD", StorageKind::NvmeSsd, "C: NVMe SSD", Some(200.0));
        let mut s_sata = LauncherConfig::default();
        let _ = s_sata.apply_streaming_auto_optimize_for_kinds(&ref_hw, StorageKind::SataSsd, "D: SATA SSD", StorageKind::SataSsd, "D: SATA SSD", Some(200.0));
        let mut s_mixed = LauncherConfig::default();
        let _ = s_mixed.apply_streaming_auto_optimize_for_kinds(&ref_hw, StorageKind::Hdd7200, "E: HDD (7200 RPM)", StorageKind::NvmeSsd, "C: NVMe SSD", Some(200.0));
        let mut s_7200 = LauncherConfig::default();
        let _ = s_7200.apply_streaming_auto_optimize_for_kinds(&ref_hw, StorageKind::Hdd7200, "E: HDD (7200 RPM)", StorageKind::Hdd7200, "E: HDD (7200 RPM)", Some(200.0));
        let mut s_5400 = LauncherConfig::default();
        let _ = s_5400.apply_streaming_auto_optimize_for_kinds(&ref_hw, StorageKind::Hdd5400, "F: HDD (5400 RPM)", StorageKind::Hdd5400, "F: HDD (5400 RPM)", Some(200.0));

        let tuple = |c: &LauncherConfig| (c.dstorage_hdd_io, c.dstorage_workers, c.dstorage_staging_mb, c.ssd_shaders_enabled, c.hdd_concurrency, c.hdd_merge_gap_kb, c.hdd_prefetch);
        let presets = [tuple(&s_nvme), tuple(&s_sata), tuple(&s_mixed), tuple(&s_7200), tuple(&s_5400)];
        for i in 0..presets.len() {
            for j in (i + 1)..presets.len() {
                assert_ne!(presets[i], presets[j], "storage streaming presets {i} and {j} must be distinct");
            }
        }
        assert!(!s_nvme.dstorage_hdd_io && !s_nvme.hdd_prefetch && s_nvme.dstorage_staging_mb == 512);
        assert!(!s_sata.dstorage_hdd_io && s_sata.dstorage_staging_mb == 256);
        assert!(s_mixed.dstorage_hdd_io && s_mixed.ssd_shaders_enabled && s_mixed.hdd_prefetch);
        assert!(s_7200.dstorage_hdd_io && !s_7200.ssd_shaders_enabled && s_7200.hdd_concurrency == 3);
        assert!(s_5400.dstorage_hdd_io && s_5400.hdd_concurrency == 1 && s_5400.hdd_overlapped_qd == 2 && s_5400.hdd_merge_gap_kb == 512);

        // Series X/S visual parity: GI, lighting, and timecycle stay at default for Series X/S & PC Mid/High/Ultra.
        let root = std::env::temp_dir().join(format!("mivc-parity-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let title_dir = root.join("7952987A");
        std::fs::create_dir_all(&title_dir).unwrap();
        std::fs::write(
            title_dir.join("settings.ini"),
            "[untested]\ntimecycle_quality = low\nalpha_transmission = low\ndeepsurface_quality = low\n",
        )
        .unwrap();
        c1.data_root = root.to_string_lossy().into_owned();
        c1.sync_engine_settings_ini();
        let ini = std::fs::read_to_string(title_dir.join("settings.ini")).unwrap();
        assert!(ini.contains("global_illumination_quality = default"), "{ini}");
        assert!(ini.contains("lighting_quality = default"), "{ini}");
        assert!(ini.contains("timecycle_quality = default"), "{ini}");
        assert!(ini.contains("alpha_transmission = default"), "{ini}");
        assert!(ini.contains("deepsurface_quality = default"), "{ini}");
        assert!(ini.contains("transfer_queues_enabled = default"), "{ini}");
        assert!(!ini.contains("timecycle_quality = low"), "{ini}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frame_warp_tristate_supports_auto_and_legacy_bool_configs() {
        let def = LauncherConfig::default();
        assert_eq!(def.reflex_frame_warp, TriState::Auto);
        assert_eq!(def.frame_warp_reach, 0);

        let c_true: LauncherConfig = serde_json::from_str(r#"{"reflex_frame_warp":true}"#).unwrap();
        assert_eq!(c_true.reflex_frame_warp, TriState::On);
        let c_false: LauncherConfig = serde_json::from_str(r#"{"reflex_frame_warp":false}"#).unwrap();
        assert_eq!(c_false.reflex_frame_warp, TriState::Off);
        let c_auto: LauncherConfig = serde_json::from_str(r#"{"reflex_frame_warp":"Auto"}"#).unwrap();
        assert_eq!(c_auto.reflex_frame_warp, TriState::Auto);
    }

    #[test]
    fn frame_warp_reach_round_trips_the_runtime_choices_verbatim() {
        let root = std::env::temp_dir().join(format!("mivc-reach-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ini_path = root.join("7952987A").join("settings.ini");
        let cases = [(0u32, "1.9"), (10, "1.0"), (15, "1.5"), (19, "1.9"), (20, "1.9"), (7, "1.0"), (25, "2.5"), (30, "3.0"), (40, "4.0")];
        for (tenths, text) in cases {
            let cfg = LauncherConfig {
                data_root: root.to_string_lossy().into_owned(),
                reflex_frame_warp: TriState::On,
                frame_warp_reach: tenths,
                ..LauncherConfig::default()
            };
            assert!(cfg.engine_settings_ini_text().contains(&format!("frame_warp_reach = {text}")), "{tenths}");
            cfg.sync_engine_settings_ini();
            let ini = std::fs::read_to_string(&ini_path).unwrap();
            assert!(ini.contains(&format!("frame_warp_reach = {text}")), "{tenths}: {ini}");
            assert_eq!(ini.matches("frame_warp_reach =").count(), 1, "{ini}");
        }
        let _ = std::fs::remove_dir_all(&root);

        // Revision 4 stored whole degrees: 2 deg becomes 1.9, past 4 deg becomes 4.0, Auto stays Auto.
        let load = |json: &str| {
            let mut c: LauncherConfig = serde_json::from_str(json).unwrap();
            c.apply_migrations();
            c.frame_warp_reach
        };
        for (old, new) in [(0u32, 0u32), (1, 10), (2, 19), (3, 30), (4, 40), (7, 40)] {
            assert_eq!(load(&format!(r#"{{"config_revision": 4, "frame_warp_reach": {old}}}"#)), new, "rev 4: {old}");
        }
        // Revision 5 on keeps listed tenths across loads and snaps off-list ones to the nearest choice.
        for t in FRAME_WARP_REACH_TENTHS {
            let mut c: LauncherConfig =
                serde_json::from_str(&format!(r#"{{"config_revision": {CURRENT_CONFIG_REVISION}, "frame_warp_reach": {t}}}"#)).unwrap();
            assert!(!c.apply_migrations() && !c.apply_migrations(), "{t}");
            assert_eq!(c.frame_warp_reach, t);
        }
        assert_eq!(load(r#"{"config_revision": 5, "frame_warp_reach": 20}"#), 19);
        assert_eq!(load(r#"{"config_revision": 5, "frame_warp_reach": 7}"#), 10);
        assert_eq!(load(r#"{"config_revision": 5}"#), 0);
    }

    #[test]
    fn frame_warp_reach_texts_are_the_runtime_choices() {
        let src = include_str!("../../crates/mivc-game/src/settings.rs");
        let block = &src[src.find("key: \"frame_warp_reach\"").expect("runtime frame_warp_reach setting")..];
        let line = block.lines().find(|l| l.trim_start().starts_with("choices:")).unwrap();
        let runtime: Vec<&str> = line.split("c(\"").skip(1).filter_map(|s| s.split('"').next()).collect();
        let ours: Vec<&str> = FRAME_WARP_REACH_TENTHS.iter().map(|t| frame_warp_reach_text(*t)).collect();
        assert_eq!(ours, runtime);
        for (text, deg) in runtime.iter().zip(FRAME_WARP_REACH_TENTHS) {
            assert_eq!(text.parse::<f32>().unwrap(), deg as f32 / 10.0, "{text}");
        }
    }

    #[test]
    fn launcher_language_goes_to_the_runtime_language_key() {
        let src = include_str!("../../crates/mivc-game/src/settings.rs");
        let block = &src[src.find("key: \"language\"").expect("runtime language setting")..];
        let end = block.find("],").expect("mivc-game settings.rs language `choices: &[...],` block changed shape; update this test");
        let runtime: Vec<&str> = block[..end].split("c(\"").skip(1).filter_map(|s| s.split('"').next()).collect();
        let root = std::env::temp_dir().join(format!("mivc-lang-test-{}", std::process::id()));
        for tag in crate::i18n::LANGUAGES.iter().map(|(t, _)| *t).filter(|t| *t != "auto") {
            assert!(runtime.contains(&tag), "runtime has no {tag}");
            let cfg = LauncherConfig { data_root: root.to_string_lossy().into_owned(), launcher_language: tag.into(), ..LauncherConfig::default() };
            assert!(cfg.engine_settings_ini_text().contains(&format!("language = {tag}")), "{tag}");
        }
        let cfg = LauncherConfig { data_root: root.to_string_lossy().into_owned(), launcher_language: "auto".into(), ..LauncherConfig::default() };
        assert!(cfg.engine_settings_ini_text().contains("language = default"));
    }

    #[test]
    fn language_key_follows_the_last_launcher_choice_across_syncs() {
        let root = std::env::temp_dir().join(format!("mivc-lang-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let ini_path = root.join("7952987A").join("settings.ini");
        for (lang, want) in [("fa", "fa"), ("auto", "default"), ("en", "en")] {
            let cfg = LauncherConfig { data_root: root.to_string_lossy().into_owned(), launcher_language: lang.into(), ..LauncherConfig::default() };
            cfg.sync_engine_settings_ini();
            let ini = std::fs::read_to_string(&ini_path).unwrap();
            let lines: Vec<&str> = ini.lines().filter(|l| l.trim_start().starts_with("language =")).collect();
            assert_eq!(lines, [format!("language = {want}").as_str()], "{lang}: {ini}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn config_load_ignores_the_old_menu_text_files() {
        let dir = std::env::temp_dir().join(format!("mivc-menu-txt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let txt = dir.join("miamivice-settings.txt");
        std::fs::write(&txt, "MIAMIVICE_MENU_FPS=37\r\nMIAMIVICE_FULLSCREEN=1\r\n").unwrap();
        let path = dir.join("miamivice_launcher.json");
        let json = format!(
            r#"{{"config_revision": {CURRENT_CONFIG_REVISION}, "frame_lock": 60, "runtime_dir": {:?}}}"#,
            dir.to_string_lossy()
        );
        std::fs::write(&path, json).unwrap();
        let cfg = LauncherConfig::load_from(&[path], &HardwareInfo::default(), false);
        assert_eq!(cfg.frame_lock, 60);
        assert_eq!(std::fs::read_to_string(&txt).unwrap(), "MIAMIVICE_MENU_FPS=37\r\nMIAMIVICE_FULLSCREEN=1\r\n");
        assert!(!dir.join("victory-settings.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn engine_settings_ini_text_writes_nothing() {
        let root = std::env::temp_dir().join(format!("mivc-ini-text-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cfg = LauncherConfig { data_root: root.to_string_lossy().into_owned(), ..LauncherConfig::default() };
        assert!(cfg.engine_settings_ini_text().contains("[picture]"));
        assert!(!root.exists());
    }

    #[test]
    fn readonly_load_migrates_in_memory_and_leaves_the_file_alone() {
        let dir = std::env::temp_dir().join(format!("mivc-readonly-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("miamivice_launcher.json");
        let json = format!(
            r#"{{"config_revision": 5, "texture_max_dim": 2048, "runtime_dir": {:?}}}"#,
            dir.to_string_lossy()
        );
        std::fs::write(&path, &json).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let hw = HardwareInfo { vram_mb: 16_384, ..HardwareInfo::default() };
        let cfg = LauncherConfig::load_from(&[path.clone()], &hw, false);
        assert_eq!(cfg.config_revision, CURRENT_CONFIG_REVISION);
        assert_eq!(cfg.texture_max_dim, 0);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn texture_choice_keeps_its_streaming_level_on_upgrade() {
        // Revision 5 streamed 2048/4096 full on >10.5 GB cards and one level down otherwise.
        let load = |dim: u32, vram: u64| {
            let mut c: LauncherConfig =
                serde_json::from_str(&format!(r#"{{"config_revision": 5, "texture_max_dim": {dim}}}"#)).unwrap();
            c.migrate_texture_detail(vram);
            c.apply_migrations();
            (c.texture_max_dim, c.config_revision)
        };
        for (dim, vram, want) in [
            (4096u32, 16_376u64, 0u32),
            (4096, 10_051, 2048),
            (2048, 16_376, 0),
            (2048, 10_051, 2048),
            (0, 10_051, 0),
            (1024, 16_376, 1024),
        ] {
            assert_eq!(load(dim, vram), (want, CURRENT_CONFIG_REVISION), "{dim} @ {vram}");
        }
        // From revision 6 the stored choice is kept on every card.
        let mut c: LauncherConfig =
            serde_json::from_str(&format!(r#"{{"config_revision": {CURRENT_CONFIG_REVISION}, "texture_max_dim": 2048}}"#)).unwrap();
        assert!(!c.migrate_texture_detail(16_376) && !c.apply_migrations());
        assert_eq!(c.texture_max_dim, 2048);
    }

    #[test]
    fn removed_density_fields_load_and_leave_crowd_traffic_alone() {
        let json = format!(
            r#"{{"config_revision": {CURRENT_CONFIG_REVISION}, "population_density": 0.4, "vehicle_density": 0.5, "postfx_vignette": "Off", "postfx_dark_edges": "Auto", "postfx_heat_haze": "On", "ambient_light": false, "ambient_specular": true, "early_depth": false, "gamepad_vibration": false, "gamepad_deadzone": 0.2, "timer_log": true, "levels_on_demand": "1", "skip_mips": 2, "texture_stage_ms": 24, "texture_catchup": true, "disk_texture_store": false, "crowd_density": 0.35, "traffic_density": 0.6}}"#
        );
        let mut c: LauncherConfig = serde_json::from_str(&json).expect("removed fields are ignored on load");
        assert!(!c.apply_migrations());
        assert_eq!((c.crowd_density, c.traffic_density), (0.35, 0.6));
        let saved = serde_json::to_string(&c).unwrap();
        let gone = [
            "population_density", "vehicle_density", "postfx_vignette", "postfx_dark_edges", "postfx_heat_haze",
            "ambient_light", "ambient_specular", "early_depth", "gamepad_vibration", "gamepad_deadzone",
            "timer_log", "levels_on_demand", "skip_mips", "texture_stage_ms", "texture_catchup", "disk_texture_store",
        ];
        for gone in gone {
            assert!(!saved.contains(gone), "{gone}");
        }
    }

    #[test]
    fn hdd_streaming_fields_survive_the_dead_field_removal() {
        // This PC (RTX 3080 10 GB, 16 GB, 12T, game on a 7200 HDD): the same test passes at cc4fb2ea.
        let hw = HardwareInfo {
            logical_cpus: 12,
            total_ram_mb: 16_295,
            vram_mb: 10_051,
            commit_limit_mb: 16_295 + 16_384,
            ..HardwareInfo::default()
        };
        let real = |c: &LauncherConfig| {
            (
                (c.dstorage_hdd_io, c.hdd_layout_enabled, c.ssd_shaders_enabled, c.hdd_prefetch),
                (c.dstorage_workers, c.hdd_concurrency, c.hdd_overlapped_qd, c.hdd_merge_gap_kb),
                (c.hdd_cache_mb, c.dstorage_staging_mb, c.pipeline_workers),
            )
        };
        let run = |cache: StorageKind, label: &str| {
            let mut c = LauncherConfig::default();
            let msg = c.apply_streaming_auto_optimize_for_kinds(&hw, StorageKind::Hdd7200, "F: HDD (7200 RPM)", cache, label, Some(80.0));
            assert!(!msg.contains("ms budget"), "{msg}");
            assert_eq!(c.stream_budget_mb, auto_stream_budget_mb(&hw));
            assert_eq!(c.kept_mips_mb, auto_kept_mips_mb_for(&hw));
            c
        };
        let ssd_cache = run(StorageKind::NvmeSsd, "C: NVMe SSD");
        assert_eq!(real(&ssd_cache), ((true, true, true, true), (4, 3, 8, 512), (3_072, 256, 3)));
        let hdd_cache = run(StorageKind::Hdd7200, "F: HDD (7200 RPM)");
        assert_eq!(real(&hdd_cache), ((true, true, false, true), (4, 3, 8, 512), (1_536, 192, 3)));
    }
}
