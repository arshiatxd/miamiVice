// Upstream attribution: Built for MiamiVice Launcher v1.0.4
// (Marvisak/VIctory, trustno1-coder/VIctory-NVIDIA, fxceless/victory-fork,
// edsuuu/VI-BR-PORT, TaynanGT/Vice-Tay, vitutu1/victory-perf; GPL-3.0).
//! Persistent launcher settings, concise Xbox Series X/S hardware presets,
//! smart Auto-Optimize engine, and bidirectional `victory-settings.txt` (`F1` menu) sync.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::gpu::{GpuTier, GpuVendor, HardwareInfo};

pub const FRAME_LOCK_VSYNC: u32 = 0;
pub const FRAME_LOCK_MAX_CAP: u32 = 240;
pub const FRAME_LOCK_UNLIMITED: u32 = 241;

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
    Custom,
}

impl HardwarePreset {
    pub fn label(self) -> &'static str {
        match self {
            Self::XboxSeriesX => "Xbox Series X",
            Self::XboxSeriesS => "Xbox Series S",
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Resolution {
    R720p,
    R1080p,
    R1440p,
}

impl Resolution {
    pub fn label(self) -> &'static str {
        match self {
            Self::R720p => "1280 × 720 (720p)",
            Self::R1080p => "1920 × 1080 (1080p)",
            Self::R1440p => "2560 × 1440 (1440p)",
        }
    }

    pub fn dims(self) -> (u32, u32) {
        match self {
            Self::R720p => (1280, 720),
            Self::R1080p => (1920, 1080),
            Self::R1440p => (2560, 1440),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpscalerChoice {
    Auto,
    NvidiaDlss,
    AmdFsr,
    Native,
}

impl UpscalerChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (DLSS / FSR)",
            Self::NvidiaDlss => "NVIDIA DLSS",
            Self::AmdFsr => "AMD FidelityFX FSR",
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
    pub fn label(self) -> &'static str {
        match self {
            Self::Quality => "Quality (67%)",
            Self::Balanced => "Balanced (58%)",
            Self::Performance => "Performance (50%)",
            Self::DlaaNative => "DLAA / Native (100%)",
        }
    }

    pub fn dlss_arg(self) -> &'static str {
        match self {
            Self::Quality => "quality",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
            Self::DlaaNative => "dlaa",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameGenChoice {
    Off,
    Auto,
    DlssFg,
    Fsr3,
}

impl FrameGenChoice {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Auto => "Auto (DLSS FG / FSR 3)",
            Self::DlssFg => "NVIDIA DLSS FG (RTX 40+)",
            Self::Fsr3 => "AMD FSR 3 Frame Gen (2x)",
        }
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KeybindConfig {
    pub move_forward: String,
    pub move_back: String,
    pub move_left: String,
    pub move_right: String,
    pub sprint_confirm: String,
    pub reload_cancel: String,
    pub jump_handbrake: String,
    pub enter_vehicle: String,
    pub shoot_accel: String,
    pub aim_brake: String,
    pub weapon_wheel: String,
    pub cover: String,
    pub crouch_stealth: String,
    pub look_behind: String,
    pub special_ability: String,
    pub camera: String,
    pub pause: String,
    pub dpad_up: String,
    pub dpad_down: String,
    pub dpad_left: String,
    pub dpad_right: String,
    pub scroll_weapons: bool,
    pub drive_ws_triggers: bool,
}

impl KeybindConfig {
    pub fn gta_v_defaults() -> Self {
        Self {
            move_forward: "W".into(),
            move_back: "S".into(),
            move_left: "A".into(),
            move_right: "D".into(),
            sprint_confirm: "LShift,Enter".into(),
            reload_cancel: "R,Backspace".into(),
            jump_handbrake: "Space".into(),
            enter_vehicle: "F".into(),
            shoot_accel: "MouseLeft".into(),
            aim_brake: "MouseRight".into(),
            weapon_wheel: "Tab".into(),
            cover: "Q".into(),
            crouch_stealth: "LControl".into(),
            look_behind: "C".into(),
            special_ability: "CapsLock".into(),
            camera: "V".into(),
            pause: "Escape,P".into(),
            dpad_up: "Up".into(),
            dpad_down: "Down".into(),
            dpad_left: "G,Left".into(),
            dpad_right: "E,Right".into(),
            scroll_weapons: true,
            drive_ws_triggers: false,
        }
    }
}

impl Default for KeybindConfig {
    fn default() -> Self {
        Self::gta_v_defaults()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherConfig {
    pub dark_mode: bool,
    pub sidebar_open: bool,
    pub advanced_ui: bool,
    pub preset: HardwarePreset,
    pub display_mode: DisplayMode,
    pub resolution: Resolution,
    #[serde(alias = "fps_limit")]
    pub frame_lock: u32,
    pub allow_tearing: bool,
    pub upscaler: UpscalerChoice,
    pub upscale_quality: UpscaleQuality,
    pub frame_gen: FrameGenChoice,
    pub ray_tracing: bool,
    pub ambient_light: bool,
    pub ambient_specular: bool,
    pub early_depth: bool,
    pub cpu_draw_boost: bool,
    pub texture_max_dim: u32,
    pub mip_lod_bias: f32,
    pub anisotropic: u32,
    pub levels_on_demand: String,
    pub skip_mips: u32,
    pub lod_scale: f32,
    pub grass_lod: f32,
    pub dstorage_hdd_io: bool,
    pub dstorage_staging_mb: u32,
    pub texture_stage_ms: u32,
    pub texture_catchup: bool,
    pub thin_threads: u32,
    pub pipeline_workers: u32,
    pub vendor_cache_mode: VendorCacheMode,
    pub pipeline_binary_cache: bool,
    pub disk_texture_store: bool,
    pub preload_before_launch: bool,
    pub controls_mode: ControlsMode,
    pub use_both_inputs: bool,
    pub keybinds: KeybindConfig,
    pub mouse_sensitivity: f32,
    pub invert_y: bool,
    pub gamepad_vibration: bool,
    pub gamepad_deadzone: f32,
    pub game_exe: String,
    pub runtime_dir: String,
    pub compiler_target_dir: String,
    pub compiler_exe_override: String,
    pub cache_root: String,
    pub data_root: String,
    pub close_on_launch: bool,
    pub use_diag_build: bool,
    pub dred: bool,
    pub gpu_timing: bool,
    pub timer_log: bool,
    pub pending_shader_task: String,
    pub last_shader_fingerprint: String,
}

pub fn is_valid_runtime_dir(p: &Path) -> bool {
    p.join("target").join("release").join("victory.exe").is_file()
        || p.join("target").join("diag").join("victory.exe").is_file()
        || (p.join("Cargo.toml").is_file() && p.join("crates").is_dir())
}

pub fn detect_runtime_dir() -> String {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.to_path_buf());
        if let Some(parent) = dir.parent() {
            candidates.push(parent.to_path_buf());
            candidates.push(parent.join("MiamiVice"));
        }
    }
    candidates.push(PathBuf::from(r"F:\ggs\MiamiVice"));

    for c in candidates {
        if is_valid_runtime_dir(&c) {
            return c.to_string_lossy().into_owned();
        }
    }
    r"F:\ggs\MiamiVice".into()
}

impl Default for LauncherConfig {
    fn default() -> Self {
        let mut cfg = Self {
            dark_mode: true,
            sidebar_open: true,
            advanced_ui: false,
            preset: HardwarePreset::XboxSeriesX,
            display_mode: DisplayMode::Borderless,
            resolution: Resolution::R1080p,
            frame_lock: FRAME_LOCK_UNLIMITED,
            allow_tearing: true,
            upscaler: UpscalerChoice::Auto,
            upscale_quality: UpscaleQuality::Quality,
            frame_gen: FrameGenChoice::Off,
            ray_tracing: false,
            ambient_light: true,
            ambient_specular: true,
            early_depth: true,
            cpu_draw_boost: false,
            texture_max_dim: 0,
            mip_lod_bias: 0.0,
            anisotropic: 16,
            levels_on_demand: "0".into(),
            skip_mips: 0,
            lod_scale: 1.0,
            grass_lod: 0.8,
            dstorage_hdd_io: true,
            dstorage_staging_mb: 256,
            texture_stage_ms: 16,
            texture_catchup: false,
            thin_threads: 0,
            pipeline_workers: 4,
            vendor_cache_mode: VendorCacheMode::AutoDetect,
            pipeline_binary_cache: true,
            disk_texture_store: true,
            preload_before_launch: false,
            controls_mode: ControlsMode::Auto,
            use_both_inputs: true,
            keybinds: KeybindConfig::gta_v_defaults(),
            mouse_sensitivity: 1.0,
            invert_y: false,
            gamepad_vibration: true,
            gamepad_deadzone: 0.08,
            game_exe: r"F:\ggs\videogame2\game_scarlett_master.exe".into(),
            runtime_dir: detect_runtime_dir(),
            compiler_target_dir: String::new(),
            compiler_exe_override: String::new(),
            cache_root: r"C:\miamivice-cache".into(),
            data_root: r"C:\miamivice-data".into(),
            close_on_launch: false,
            use_diag_build: false,
            dred: false,
            gpu_timing: false,
            timer_log: false,
            pending_shader_task: String::new(),
            last_shader_fingerprint: String::new(),
        };
        cfg.apply_preset(HardwarePreset::XboxSeriesX, &HardwareInfo::default());
        cfg
    }
}

impl LauncherConfig {
    pub fn apply_preset(&mut self, preset: HardwarePreset, hw: &HardwareInfo) {
        self.preset = preset;
        match preset {
            HardwarePreset::XboxSeriesS => {
                self.resolution = Resolution::R720p;
                self.frame_lock = 30;
                self.upscaler = if hw.vendor == GpuVendor::Nvidia && hw.dxr_supported {
                    UpscalerChoice::NvidiaDlss
                } else {
                    UpscalerChoice::AmdFsr
                };
                self.upscale_quality = UpscaleQuality::Performance;
                self.frame_gen = FrameGenChoice::Off;
                self.ray_tracing = false;
                self.ambient_light = true;
                self.ambient_specular = false;
                self.early_depth = true;
                self.texture_max_dim = 1024;
                self.mip_lod_bias = 1.0;
                self.anisotropic = 8;
                self.levels_on_demand = "0".into();
                self.skip_mips = 0;
                self.lod_scale = 0.50;
                self.grass_lod = 0.25;
                self.cpu_draw_boost = true;
                self.dstorage_hdd_io = hw.game_is_hdd;
                self.dstorage_staging_mb = 128;
                self.texture_stage_ms = 16;
                self.texture_catchup = false;
                self.thin_threads = 0;
                self.pipeline_workers = 2;
            }
            HardwarePreset::XboxSeriesX => {
                let constrained = hw.vram_mb <= 11_000 || hw.is_16gb_or_less();
                self.resolution = Resolution::R1080p;
                self.frame_lock = FRAME_LOCK_UNLIMITED;
                self.upscaler = UpscalerChoice::Auto;
                self.upscale_quality = UpscaleQuality::Quality;
                self.frame_gen = FrameGenChoice::Auto;
                self.ray_tracing = false;
                self.ambient_light = true;
                self.ambient_specular = true;
                self.early_depth = true;
                self.texture_max_dim = if constrained { 2048 } else { 0 };
                self.mip_lod_bias = 0.0;
                self.anisotropic = 16;
                self.levels_on_demand = "0".into();
                self.skip_mips = 0;
                self.lod_scale = 1.0;
                self.grass_lod = 0.8;
                self.cpu_draw_boost = hw.logical_cpus <= 12;
                self.dstorage_hdd_io = hw.game_is_hdd;
                self.dstorage_staging_mb = if constrained { 256 } else { 512 };
                self.texture_stage_ms = 16;
                self.texture_catchup = false;
                self.thin_threads = 0;
                self.pipeline_workers = if hw.logical_cpus >= 16 { 6 } else if hw.logical_cpus >= 12 { 4 } else { 2 };
            }
            HardwarePreset::Custom => {}
        }
        if !hw.dxr_supported {
            self.ray_tracing = false;
        }
    }

    /// Intelligently configures resolution, upscaler, frame target, LODs, and streaming
    /// from live detected GPU/VRAM, RAM, CPU threads, and game drive HDD vs SSD state.
    pub fn apply_auto_optimize(&mut self, hw: &HardwareInfo) -> String {
        self.vendor_cache_mode = VendorCacheMode::AutoDetect;
        self.display_mode = DisplayMode::Borderless;
        self.allow_tearing = true;
        self.early_depth = true;
        self.pipeline_binary_cache = true;
        self.disk_texture_store = true;
        self.texture_catchup = false;
        self.ambient_light = true;
        self.dstorage_hdd_io = hw.game_is_hdd;

        // Tier 1 — 720p30 Minimum (i5-9400 6T / R3 3100 8T, 16 GB RAM, 8 GB GPU like RTX 2060 / RX 5700 / Arc A580)
        if hw.is_8gb_tier() || hw.gpu_tier == GpuTier::Entry || hw.logical_cpus <= 8 {
            self.apply_preset(HardwarePreset::XboxSeriesS, hw);
            self.upscale_quality = if hw.vram_mb <= 6_500 || hw.gpu_tier == GpuTier::Entry {
                UpscaleQuality::Performance
            } else {
                UpscaleQuality::Balanced
            };
            self.pipeline_workers = 2;
            return format!(
                "Auto-Optimized [720p30 Min]: {} ({} · {} GB RAM · {}T) -> 720p 30 FPS, {}, RT Off",
                hw.gpu_name,
                hw.game_drive_label,
                (hw.total_ram_mb as f64 / 1024.0).round() as u64,
                hw.logical_cpus,
                self.upscaler.label()
            );
        }

        // Tiers 2-4 — 10+ GB VRAM & 10+ logical threads (720p60 / 1080p30 / 1080p60 Recommended)
        self.apply_preset(HardwarePreset::XboxSeriesX, hw);
        self.upscaler = match hw.vendor {
            GpuVendor::Nvidia => UpscalerChoice::NvidiaDlss,
            GpuVendor::Amd => UpscalerChoice::AmdFsr,
            _ => UpscalerChoice::Auto,
        };
        if hw.gpu_tier == GpuTier::High && !hw.is_16gb_or_less() && !hw.game_is_hdd {
            // Tier 4 — 1080p60 Recommended (32 GB RAM, RTX 3080 / RX 6800 XT, NVMe SSD)
            self.resolution = if hw.vram_mb >= 14_000 {
                Resolution::R1440p
            } else {
                Resolution::R1080p
            };
            self.upscale_quality = UpscaleQuality::Quality;
            self.frame_lock = FRAME_LOCK_UNLIMITED;
            self.texture_max_dim = if hw.vram_mb <= 11_000 { 2048 } else { 0 };
            self.mip_lod_bias = 0.0;
            self.texture_stage_ms = 16;
            self.dstorage_staging_mb = if hw.vram_mb <= 11_000 { 256 } else { 512 };
            self.pipeline_workers = if hw.logical_cpus >= 16 { 6 } else { 4 };
        } else {
            // Tiers 2-3 — 720p60 / 1080p30 (16 GB RAM or 10-12 GB VRAM or HDD: cap textures at 2048 px to prevent shared-VRAM spill)
            let constrained = hw.vram_mb <= 11_000 || hw.is_16gb_or_less();
            self.resolution = Resolution::R1080p;
            self.upscale_quality = UpscaleQuality::Quality;
            self.frame_lock = FRAME_LOCK_UNLIMITED;
            self.texture_max_dim = if constrained { 2048 } else { 0 };
            self.mip_lod_bias = 0.0;
            self.levels_on_demand = "0".into();
            self.texture_stage_ms = 16;
            self.dstorage_staging_mb = if constrained { 256 } else { 512 };
            self.pipeline_workers = if hw.logical_cpus >= 12 { 4 } else { 2 };
        }
        format!(
            "Auto-Optimized: {} · {} -> {} ({})",
            hw.gpu_name,
            hw.game_drive_label,
            self.resolution.label(),
            frame_lock_label(self.frame_lock)
        )
    }

    pub fn effective_vendor(&self, hw: &HardwareInfo) -> GpuVendor {
        self.vendor_cache_mode.resolve(hw)
    }

    pub fn effective_cache_dir(&self, hw: &HardwareInfo) -> PathBuf {
        Path::new(&self.cache_root).join(self.effective_vendor(hw).cache_subdir())
    }

    /// Fast (<5ms) fingerprint of the game's executable & top-level archives to detect shader/title changes.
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

    pub fn menu_file_path(&self) -> PathBuf {
        Path::new(&self.runtime_dir).join("victory-settings.txt")
    }

    pub fn load_or_default(hw: &HardwareInfo) -> Self {
        let mut cfg = Self::default();
        let candidates = [
            cfg.config_file_path(),
            PathBuf::from("miamivice_launcher.json"),
        ];
        for path in candidates {
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(parsed) = serde_json::from_str::<Self>(&text)
            {
                cfg = parsed;
                break;
            }
        }
        if !is_valid_runtime_dir(Path::new(&cfg.runtime_dir)) {
            cfg.runtime_dir = detect_runtime_dir();
        }
        cfg.frame_lock = cfg.frame_lock.min(FRAME_LOCK_UNLIMITED);
        if !hw.dxr_supported {
            cfg.ray_tracing = false;
        }
        cfg.import_ingame_menu_overrides();
        cfg
    }

    /// Reads overrides saved inside the in-game `F1` menu (`victory-settings.txt`).
    pub fn import_ingame_menu_overrides(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.menu_file_path()) else {
            return;
        };
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "VICTORY_MENU_DLSS" => match v {
                    "quality" => self.upscale_quality = UpscaleQuality::Quality,
                    "balanced" => self.upscale_quality = UpscaleQuality::Balanced,
                    "performance" => self.upscale_quality = UpscaleQuality::Performance,
                    "dlaa" => self.upscale_quality = UpscaleQuality::DlaaNative,
                    "off" => self.upscaler = UpscalerChoice::Native,
                    _ => {}
                },
                "VICTORY_MENU_FRAMEGEN" => match v {
                    "0" => self.frame_gen = FrameGenChoice::Off,
                    "2" | "3" | "4" | "5" | "6" => {
                        if self.frame_gen == FrameGenChoice::Off {
                            self.frame_gen = FrameGenChoice::Auto;
                        }
                    }
                    _ => {}
                },
                "VICTORY_MENU_FG_TYPE" => match v {
                    "dlss" => self.frame_gen = FrameGenChoice::DlssFg,
                    "fsr" => self.frame_gen = FrameGenChoice::Fsr3,
                    _ => {}
                },
                "VICTORY_MENU_FPS" => {
                    if let Ok(n) = v.parse::<u32>() {
                        self.frame_lock = if n >= 999 {
                            FRAME_LOCK_UNLIMITED
                        } else {
                            n.min(FRAME_LOCK_MAX_CAP)
                        };
                    }
                }
                "VICTORY_FULLSCREEN" => {
                    self.display_mode = if v == "1" {
                        DisplayMode::Borderless
                    } else {
                        DisplayMode::Windowed
                    };
                }
                "VICTORY_AMBIENT" => {
                    self.ambient_light = !v.is_empty() && v != "0";
                }
                "VICTORY_AMBIENT_SPECULAR" => {
                    self.ambient_specular = v == "1";
                }
                _ => {}
            }
        }
    }

    pub fn save_json_only(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(self.config_file_path(), &json).map_err(|e| e.to_string())
    }

    pub fn save_all(&self, hw: &HardwareInfo) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(self.config_file_path(), &json).map_err(|e| e.to_string())?;

        // Keep runtime miamivice.toml in sync for CLI `victory.exe` runs too.
        let cache_dir = self.effective_cache_dir(hw);
        let toml_text = format!(
            "[paths]\ngame_dir = '{}'\ncache_dir = '{}'\ndata_dir = '{}'\ntest_titles = []\n",
            escape_toml_single(
                Path::new(&self.game_exe)
                    .parent()
                    .unwrap_or(Path::new(&self.game_exe))
                    .to_string_lossy()
                    .as_ref()
            ),
            escape_toml_single(&cache_dir.to_string_lossy()),
            escape_toml_single(&self.data_root),
        );
        let _ = std::fs::write(Path::new(&self.runtime_dir).join("miamivice.toml"), toml_text);

        // Keep F1 in-game menu overrides synced so changes bidirectional-persist.
        self.write_ingame_menu_seed();
        self.sync_game_xml();
        Ok(())
    }

    fn write_ingame_menu_seed(&self) {
        let fg_val = match self.frame_gen {
            FrameGenChoice::Off => "0",
            _ => "2",
        };
        let fg_type = match self.frame_gen {
            FrameGenChoice::DlssFg => "dlss",
            FrameGenChoice::Fsr3 => "fsr",
            _ => "auto",
        };
        let fps_val = if self.frame_lock > FRAME_LOCK_MAX_CAP {
            "1000".to_owned()
        } else if self.frame_lock == FRAME_LOCK_VSYNC {
            "60".to_owned()
        } else {
            self.frame_lock.to_string()
        };
        let fs_val = if self.display_mode == DisplayMode::Borderless {
            "1"
        } else {
            ""
        };
        let dlss_val = if self.upscaler == UpscalerChoice::Native {
            "off"
        } else {
            self.upscale_quality.dlss_arg()
        };
        let seed = format!(
            "# Synced between MiamiVice v1.0.4 Launcher and the in-game F1 menu.\r\n\
             VICTORY_MENU_DLSS={dlss_val}\r\n\
             VICTORY_MENU_FRAMEGEN={fg_val}\r\n\
             VICTORY_MENU_FG_TYPE={fg_type}\r\n\
             VICTORY_MENU_FPS={fps_val}\r\n\
             VICTORY_FULLSCREEN={fs_val}\r\n"
        );
        let _ = std::fs::write(self.menu_file_path(), seed);
    }

    pub fn keybinds_file_path(&self) -> PathBuf {
        Path::new(&self.runtime_dir).join("victory-keybinds.cfg")
    }

    pub fn write_keybinds_file(&self) -> PathBuf {
        fn first_tok(s: &str) -> &str {
            s.split(',').next().unwrap_or("").trim()
        }
        let kb = &self.keybinds;
        let body = format!(
            "# MiamiVice Keyboard & Mouse Keybinds\r\n\
             mouse=1\r\n\
             sensitivity={:.3}\r\n\
             invert_y={}\r\n\
             move_forward={}\r\n\
             move_backward={}\r\n\
             move_left={}\r\n\
             move_right={}\r\n\
             sprint={}\r\n\
             reload={}\r\n\
             jump={}\r\n\
             enter_vehicle={}\r\n\
             fire={}\r\n\
             aim={}\r\n\
             weapon_wheel={}\r\n\
             cover={}\r\n\
             stealth={}\r\n\
             look_behind={}\r\n\
             special={}\r\n\
             camera_mode={}\r\n\
             pause_menu={}\r\n\
             phone={}\r\n\
             interact={}\r\n\
             drive_accel={}\r\n\
             drive_brake={}\r\n\
             handbrake={}\r\n\
             radio_wheel={}\r\n\
             scroll_weapons={}\r\n\
             drive_ws_triggers={}\r\n",
            self.mouse_sensitivity,
            if self.invert_y { 1 } else { 0 },
            first_tok(&kb.move_forward),
            first_tok(&kb.move_back),
            first_tok(&kb.move_left),
            first_tok(&kb.move_right),
            first_tok(&kb.sprint_confirm),
            first_tok(&kb.reload_cancel),
            first_tok(&kb.jump_handbrake),
            first_tok(&kb.enter_vehicle),
            first_tok(&kb.shoot_accel),
            first_tok(&kb.aim_brake),
            first_tok(&kb.weapon_wheel),
            first_tok(&kb.cover),
            first_tok(&kb.crouch_stealth),
            first_tok(&kb.look_behind),
            first_tok(&kb.special_ability),
            first_tok(&kb.camera),
            first_tok(&kb.pause),
            first_tok(&kb.dpad_up),
            first_tok(&kb.dpad_right),
            first_tok(&kb.move_forward),
            first_tok(&kb.move_back),
            first_tok(&kb.jump_handbrake),
            first_tok(&kb.dpad_left),
            if kb.scroll_weapons { 1 } else { 0 },
            if kb.drive_ws_triggers { 1 } else { 0 },
        );
        let p = self.keybinds_file_path();
        let _ = std::fs::write(&p, body);
        p
    }

    pub fn sync_game_xml(&self) {
        let xml_path = Path::new(&self.data_root)
            .join("7952987A")
            .join("storage")
            .join("settings")
            .join("settings.xml");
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
        let boost = self.cpu_draw_boost || self.preset == HardwarePreset::XboxSeriesS;

        // Preserve texture LOD, FSR quality, and mip bias settings to avoid degrading textures.
        // Force raster screen-space/height/long shadows on whenever DXR dynamic shadows are off,
        // and apply RAGE CPU draw-call reduction when cpu_draw_boost is enabled.
        xml = replace_xml_val(&xml, "desiredFPS", &fps.to_string());
        xml = replace_xml_val(&xml, "frameRateLimit", &fps.to_string());
        xml = replace_xml_val(&xml, "vSync", vsync);
        xml = replace_xml_val(&xml, "anisotropicFiltering", &self.anisotropic.to_string());
        xml = replace_xml_val(&xml, "rtDynamicShadows", rt_str);
        xml = replace_xml_val(&xml, "rtLODLightShadows", rt_str);
        let (res_w, res_h) = self.resolution.dims();
        xml = replace_nested_xml_dims(&xml, "uiResolution", res_w, res_h);
        xml = replace_nested_xml_dims(&xml, "resolutionFullscreen", res_w, res_h);
        if boost {
            let eff_lod = self.lod_scale.min(0.35);
            let eff_grass = if self.cpu_draw_boost { 0.0 } else { self.grass_lod.min(0.20) };
            xml = replace_xml_val(&xml, "lodScale", &format!("{eff_lod:.6}"));
            xml = replace_xml_val(&xml, "grassLod", &format!("{eff_grass:.6}"));
            xml = replace_xml_val(&xml, "smallCullThreshold", "5.000000");
            xml = replace_xml_val(&xml, "asyncComputeEnabled", "false");
            xml = replace_xml_val(&xml, "transferQueuesEnabled", "false");
            xml = replace_xml_val(&xml, "directionalScreenSpaceShadowQuality", "0.000000");
            xml = replace_xml_val(&xml, "worldHeightShadowQuality", "0.000000");
            xml = replace_xml_val(&xml, "manualMipBias", "0.500000");
            xml = replace_xml_val(&xml, "lowFrequencySoundUpdate", "true");
            xml = replace_xml_val(&xml, "shadowLongShadows", "false");
            xml = replace_xml_val(&xml, "shadowParticleShadows", "false");
            xml = replace_xml_val(&xml, "waterReflectionSSR", "false");
            xml = replace_xml_val(&xml, "waterReflectionResX", "256");
            xml = replace_xml_val(&xml, "waterReflectionResY", "128");
            xml = replace_xml_val(&xml, "ssroSampleCount", "0");
            xml = replace_xml_val(&xml, "decorationResolutionShift", "2");
            xml = replace_xml_val(&xml, "vehicleLodBias", "1.000000");
            xml = replace_xml_val(&xml, "motionBlur", "false");
            xml = replace_xml_val(&xml, "maxTexUpgradesPerFrame", "3");
        } else {
            xml = replace_xml_val(&xml, "lodScale", &format!("{:.6}", self.lod_scale));
            xml = replace_xml_val(&xml, "grassLod", &format!("{:.6}", self.grass_lod));
            xml = replace_xml_val(&xml, "smallCullThreshold", "1.000000");
            xml = replace_xml_val(&xml, "asyncComputeEnabled", "true");
            xml = replace_xml_val(&xml, "transferQueuesEnabled", "true");
            xml = replace_xml_val(&xml, "manualMipBias", "-1.500000");
            xml = replace_xml_val(&xml, "lowFrequencySoundUpdate", "false");
            xml = replace_xml_val(&xml, "shadowParticleShadows", "true");
            xml = replace_xml_val(&xml, "waterReflectionSSR", "true");
            xml = replace_xml_val(&xml, "waterReflectionResX", "512");
            xml = replace_xml_val(&xml, "waterReflectionResY", "256");
            xml = replace_xml_val(&xml, "ssroSampleCount", "2");
            xml = replace_xml_val(&xml, "decorationResolutionShift", "1");
            xml = replace_xml_val(&xml, "vehicleLodBias", "0.000000");
            xml = replace_xml_val(&xml, "motionBlur", "true");
            xml = replace_xml_val(&xml, "maxTexUpgradesPerFrame", "5");
            if !self.ray_tracing {
                xml = replace_xml_val(&xml, "shadowLongShadows", "true");
                xml = replace_xml_val(&xml, "directionalScreenSpaceShadowQuality", "1.000000");
                xml = replace_xml_val(&xml, "worldHeightShadowQuality", "1.000000");
            }
        }
        let _ = std::fs::write(&xml_path, xml);
    }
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

fn escape_toml_single(s: &str) -> String {
    s.replace('\'', "''")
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
