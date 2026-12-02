// Upstream attribution: Built originally for MiamiVice Launcher v1.0.4
// (forked ecosystem around Marvisak/VIctory, trustno1-coder/VIctory-NVIDIA,
// readmet3xt-lab/foxhound, fxceless/victory-fork, edsuuu/VI-BR-PORT,
// stellarr-studio/kelvaroq, TaynanGT/Vice-Tay, vitutu1/victory-perf; GPL-3.0).
//! Borderless Vice City UI with animated sky backdrop, Dark & Light coral/violet
//! palettes, smooth sliding sidebar, vector-crisp custom chrome & icons,
//! Quick Settings gear popup, Auto-Optimize, Frame Lock slider (`0..=241`),
//! transparent Tommy Vercetti shader progress bar, and native folder pickers.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, ColorImage, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, TextureHandle, TextureOptions, Vec2,
};

use crate::config::{
    ControlsMode, DisplayMode, FRAME_LOCK_MAX_CAP, FRAME_LOCK_UNLIMITED, FRAME_LOCK_VSYNC,
    FrameGenChoice, HardwarePreset, KeybindConfig, LauncherConfig, Resolution, UpscaleQuality,
    UpscalerChoice, VendorCacheMode, frame_lock_label,
};
use crate::embedded::{
    install_fonts, load_bg_frames, load_github_icon, load_icon, load_logo, load_palms, load_tommy,
};
use crate::gpu::{
    GameValidation, GpuVendor, HardwareInfo, SpecTier, drive_space_gb, locate_game_exe_in_dir,
    validate_game_path,
};
use crate::runner::{
    ActiveTask, CacheStats, WorkerState, effective_compiler_exe, effective_compiler_target,
    open_folder, scan_cache_stats, spawn_compile_shaders_only, spawn_desktop_shortcut, spawn_export_diagnostics, spawn_game, spawn_preload, spawn_sdk_fetch,
    spawn_warm_psos_only, stop_worker_process, victory_exe_path,
};
use crate::saves::{
    CriminalPreset, RelationshipPreset, SaveEditorDraft, SaveInventory, apply_save_stats,
    archive_and_delete_slot, backup_all_saves, backup_single_slot, inspect_save_slot,
    restore_backup, scan_saves,
};
use crate::updater::{
    GITHUB_REPO_URL, UpdateRelease, UpdateState, UpdateStatus, launch_apply_target, open_url,
    spawn_update_check, spawn_update_download,
};

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg_base: Color32,
    bg_sidebar: Color32,
    bg_topbar: Color32,
    card: Color32,
    card_alt: Color32,
    border: Color32,
    text: Color32,
    text_muted: Color32,
    pink: Color32,
    pink_deep: Color32,
    magenta: Color32,
    coral: Color32,
    peach: Color32,
    cyan: Color32,
    purple: Color32,
}

impl Palette {
    fn dark() -> Self {
        Self {
            dark: true,
            // Mixed Deep Violet / Plum / Warm Neon Sunset palette (never harsh black)
            bg_base: Color32::from_rgb(29, 14, 52),      // #1D0E34
            bg_sidebar: Color32::from_rgb(23, 10, 42),   // #170A2A
            bg_topbar: Color32::from_rgb(33, 15, 58),    // #210F3A
            card: Color32::from_rgb(46, 21, 77),         // #2E154D
            card_alt: Color32::from_rgb(63, 27, 98),     // #3F1B62
            border: Color32::from_rgb(123, 46, 145),     // #7B2E91
            text: Color32::from_rgb(246, 234, 248),      // Soft warm cream-lavender
            text_muted: Color32::from_rgb(209, 177, 219),// Soft orchid muted
            pink: Color32::from_rgb(255, 92, 168),       // #FF5CA8 Sunset Pink
            pink_deep: Color32::from_rgb(201, 52, 155),  // #C9349B Magenta
            magenta: Color32::from_rgb(201, 52, 155),    // #C9349B
            coral: Color32::from_rgb(243, 90, 120),      // #F35A78 Coral Pink
            peach: Color32::from_rgb(255, 184, 107),     // #FFB86B Miami Peach
            cyan: Color32::from_rgb(0, 240, 255),        // #00F0FF Vice Cyan
            purple: Color32::from_rgb(189, 108, 255),    // #BD6CFF Neon Purple
        }
    }

    fn light() -> Self {
        Self {
            dark: false,
            // Warm sunrise coral / peach / soft lilac palette
            bg_base: Color32::from_rgb(255, 242, 234),   // #FFF2EA Warm sunrise cream
            bg_sidebar: Color32::from_rgb(253, 226, 218),// #FDE2DA Soft peach-rose
            bg_topbar: Color32::from_rgb(255, 232, 223), // #FFE8DF
            card: Color32::from_rgb(255, 251, 248),      // Crisp warm card
            card_alt: Color32::from_rgb(255, 234, 224),  // #FFEAE0 Coral tint
            border: Color32::from_rgb(232, 162, 192),    // Soft magenta-rose border
            text: Color32::from_rgb(52, 21, 84),         // #341554 Soft deep violet
            text_muted: Color32::from_rgb(115, 70, 138), // #73468A Soft plum muted
            pink: Color32::from_rgb(225, 52, 126),       // Rich Sunset Pink
            pink_deep: Color32::from_rgb(190, 38, 136),  // Deep Magenta
            magenta: Color32::from_rgb(186, 44, 140),
            coral: Color32::from_rgb(232, 78, 104),      // #E84E68 Coral
            peach: Color32::from_rgb(245, 134, 72),      // #F58648 Orange Peach
            cyan: Color32::from_rgb(0, 146, 170),        // Rich contrast Cyan
            purple: Color32::from_rgb(132, 62, 212),     // Crisp Neon Purple
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Graphics,
    Performance,
    Game,
    Controls,
    Saves,
    Advanced,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::Home,
        Self::Graphics,
        Self::Performance,
        Self::Game,
        Self::Controls,
        Self::Saves,
        Self::Advanced,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Home => "Home",
            Self::Graphics => "Graphics",
            Self::Performance => "Performance",
            Self::Game => "Game & Paths",
            Self::Controls => "Controls",
            Self::Saves => "Save Manager",
            Self::Advanced => "Others",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::Home => "",
            Self::Graphics => "Display window, frame lock slider, upscaling, and far-texture LODs.",
            Self::Performance => "Built-in shader & PSO compiler dashboard, vendor caches, and streaming.",
            Self::Game => "Game folder auto-validation, hardware preflight spec tiers, and upscaler SDKs.",
            Self::Controls => "Controller priority, mouse feel, and vibration settings.",
            Self::Saves => "Inspect save progress & last mission, manage backups, and configure save editor options.",
            Self::Advanced => "Shortcuts, diagnostic bundle export, developer telemetry, and runtime logs.",
        }
    }
}

pub struct MiamiViceApp {
    cfg: LauncherConfig,
    hw: HardwareInfo,
    tab: Tab,
    quick_popup_open: bool,
    gfx_advanced_open: bool,
    perf_advanced_open: bool,
    diag_expanded: bool,
    demo_progress: Option<f32>,
    status_toast: String,
    toast_until: Option<Instant>,
    worker: Arc<Mutex<WorkerState>>,
    updater: Arc<Mutex<UpdateState>>,
    bg_raw_frames: Vec<ColorImage>,
    bg_tex: Option<TextureHandle>,
    bg_blend_buf: Vec<Color32>,
    bg_cached_key: Option<(usize, usize, u16)>,
    bg_started: Instant,
    icon_tex: Option<TextureHandle>,
    logo_tex: Option<TextureHandle>,
    github_tex: Option<TextureHandle>,
    tommy_tex: Option<TextureHandle>,
    palms_tex: Option<TextureHandle>,
    nvidia_stats: CacheStats,
    amd_stats: CacheStats,
    game_val: GameValidation,
    save_inv: SaveInventory,
    selected_save_idx: Option<usize>,
    save_draft: SaveEditorDraft,
    save_job_result: Arc<Mutex<Option<Result<(SaveEditorDraft, Option<String>), String>>>>,
    last_dark_applied: Option<bool>,
    frame_tick: u32,
}

impl MiamiViceApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_fonts(&cc.egui_ctx);
        let mut hw = HardwareInfo::detect(None);
        let mut cfg = LauncherConfig::load_or_default(&hw);
        hw.refresh_drive(&cfg.game_exe);

        // Optional automated screenshot preview mode
        let preview_mode = std::env::var("MIAMIVICE_PREVIEW_STATE").ok();
        let mut tab = Tab::Home;
        let mut quick_popup_open = false;
        let mut gfx_advanced_open = false;
        let mut perf_advanced_open = false;
        let mut demo_progress = None;
        let updater = Arc::new(Mutex::new(UpdateState::default()));
        if let Some(mode) = preview_mode.as_deref() {
            match mode {
                "home_light_popup" => {
                    cfg.dark_mode = false;
                    quick_popup_open = true;
                }
                "home_update" => {
                    cfg.dark_mode = true;
                    updater.lock().unwrap_or_else(|e| e.into_inner()).status =
                        UpdateStatus::Available(UpdateRelease {
                            version: "1.0.2".into(),
                            html_url: format!("{GITHUB_REPO_URL}/releases/latest"),
                            download_url: Some(format!(
                                "{GITHUB_REPO_URL}/releases/latest/download/MiamiVice.exe"
                            )),
                            asset_name: Some("MiamiVice.exe".into()),
                            asset_size: 11_000_000,
                        });
                }
                "perf_tommy" => {
                    cfg.dark_mode = true;
                    tab = Tab::Performance;
                    perf_advanced_open = true;
                    demo_progress = Some(0.62);
                }
                "game" => {
                    cfg.dark_mode = true;
                    tab = Tab::Game;
                }
                "graphics" => {
                    cfg.dark_mode = true;
                    tab = Tab::Graphics;
                    gfx_advanced_open = true;
                }
                "others" => {
                    cfg.dark_mode = true;
                    tab = Tab::Advanced;
                }
                "others_light" => {
                    cfg.dark_mode = false;
                    tab = Tab::Advanced;
                }
                "saves" | "saves_editor" => {
                    cfg.dark_mode = true;
                    tab = Tab::Saves;
                }
                "saves_light" => {
                    cfg.dark_mode = false;
                    tab = Tab::Saves;
                }
                "controls" => {
                    cfg.dark_mode = true;
                    tab = Tab::Controls;
                }
                "controls_light" => {
                    cfg.dark_mode = false;
                    tab = Tab::Controls;
                }
                _ => {
                    cfg.dark_mode = true;
                    demo_progress = Some(0.45);
                }
            }
        } else {
            spawn_update_check(Arc::clone(&updater));
        }

        let pal = if cfg.dark_mode { Palette::dark() } else { Palette::light() };
        apply_vice_theme(&cc.egui_ctx, &pal);
        let initial_dark_mode = Some(cfg.dark_mode);

        let (icon_img, _) = load_icon();
        let icon_tex = Some(cc.egui_ctx.load_texture("mv_icon", icon_img, TextureOptions::LINEAR));
        let logo_tex = load_logo().map(|img| {
            cc.egui_ctx.load_texture("mv_logo", img, TextureOptions::LINEAR)
        });
        let github_tex = load_github_icon().map(|img| {
            cc.egui_ctx.load_texture("mv_github", img, TextureOptions::LINEAR)
        });
        let tommy_tex = Some(cc.egui_ctx.load_texture("mv_tommy", load_tommy(), TextureOptions::LINEAR));
        let palms_tex = Some(cc.egui_ctx.load_texture("mv_palms", load_palms(), TextureOptions::LINEAR));

        let bg_raw_frames: Vec<ColorImage> = load_bg_frames().into_iter().map(|(img, _)| img).collect();
        let (bg_tex, bg_blend_buf) = if let Some(first) = bg_raw_frames.first() {
            let tex = cc
                .egui_ctx
                .load_texture("mv_bg_composited", first.clone(), TextureOptions::LINEAR);
            let buf = first.pixels.clone();
            (Some(tex), buf)
        } else {
            (None, Vec::new())
        };

        let nvidia_stats = scan_cache_stats(&Path::new(&cfg.cache_root).join("nvidia"));
        let amd_stats = scan_cache_stats(&Path::new(&cfg.cache_root).join("amd"));
        let game_val = validate_game_path(&cfg.game_exe);
        let save_inv = scan_saves(Path::new(&cfg.data_root));
        let selected_save_idx = if !save_inv.slots.is_empty() && (tab == Tab::Saves || matches!(preview_mode.as_deref(), Some("saves" | "saves_light"))) {
            Some(0)
        } else {
            None
        };
        let mut save_draft = SaveEditorDraft::default();
        if let Some(i) = selected_save_idx
            && let Some(slot) = save_inv.slots.get(i)
        {
            let vexe = victory_exe_path(&cfg);
            let gexe = PathBuf::from(&cfg.game_exe);
            if let Ok(loaded) = inspect_save_slot(&vexe, &gexe, slot) {
                save_draft = loaded;
            }
        }

        let mut worker_state = WorkerState::default();
        worker_state.status = "Ready.".into();
        worker_state.push_log(format!(
            "Detected: {} ({} GB VRAM, DXR={}) | {} GB RAM | {} threads (AVX2={}) | {}",
            hw.gpu_name,
            (hw.vram_mb as f64 / 1024.0).round() as u64,
            hw.dxr_supported,
            (hw.total_ram_mb as f64 / 1024.0).round() as u64,
            hw.logical_cpus,
            hw.avx2_supported,
            hw.game_drive_label
        ));

        Self {
            cfg,
            hw,
            tab,
            quick_popup_open,
            gfx_advanced_open,
            perf_advanced_open,
            diag_expanded: false,
            demo_progress,
            status_toast: String::new(),
            toast_until: None,
            worker: Arc::new(Mutex::new(worker_state)),
            updater,
            bg_raw_frames,
            bg_tex,
            bg_blend_buf,
            bg_cached_key: None,
            bg_started: Instant::now(),
            icon_tex,
            logo_tex,
            github_tex,
            tommy_tex,
            palms_tex,
            nvidia_stats,
            amd_stats,
            game_val,
            save_inv,
            selected_save_idx,
            save_draft,
            save_job_result: Arc::new(Mutex::new(None)),
            last_dark_applied: initial_dark_mode,
            frame_tick: 0,
        }
    }

    fn palette(&self) -> Palette {
        if self.cfg.dark_mode {
            Palette::dark()
        } else {
            Palette::light()
        }
    }

    fn set_toast(&mut self, msg: impl Into<String>) {
        self.status_toast = msg.into();
        self.toast_until = Some(Instant::now() + Duration::from_secs(5));
    }

    fn refresh_cache_stats(&mut self) {
        self.nvidia_stats = scan_cache_stats(&Path::new(&self.cfg.cache_root).join("nvidia"));
        self.amd_stats = scan_cache_stats(&Path::new(&self.cfg.cache_root).join("amd"));
    }

    fn refresh_saves(&mut self) {
        self.save_inv = scan_saves(Path::new(&self.cfg.data_root));
        if let Some(idx) = self.selected_save_idx
            && idx >= self.save_inv.slots.len()
        {
            self.selected_save_idx = if self.save_inv.slots.is_empty() {
                None
            } else {
                Some(0)
            };
        }
        self.save_draft.loaded_for_dir = None;
    }

    fn start_inspect_selected_save(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.selected_save_idx else { return };
        let Some(slot) = self.save_inv.slots.get(idx).cloned() else { return };
        if self.save_draft.loading {
            return;
        }
        self.save_draft.loading = true;
        self.save_draft.loaded_for_dir = Some(slot.container_dir.clone());
        self.save_draft.error_message = None;
        self.save_draft.status_message = format!("Decrypting {} (ASAV + JSAV)...", slot.slot_id);
        let vexe = victory_exe_path(&self.cfg);
        let gexe = PathBuf::from(&self.cfg.game_exe);
        let sink = Arc::clone(&self.save_job_result);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let res = inspect_save_slot(&vexe, &gexe, &slot).map(|d| (d, None));
            *sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            ctx_c.request_repaint();
        });
    }

    fn start_apply_selected_save(&mut self, ctx: &egui::Context) {
        let Some(idx) = self.selected_save_idx else { return };
        let Some(slot) = self.save_inv.slots.get(idx).cloned() else { return };
        if self.save_draft.loading {
            return;
        }
        self.save_draft.loading = true;
        self.save_draft.error_message = None;
        self.save_draft.status_message = format!("Backing up, patching & re-signing {}...", slot.slot_id);
        let vexe = victory_exe_path(&self.cfg);
        let gexe = PathBuf::from(&self.cfg.game_exe);
        let inv = self.save_inv.clone();
        let draft = self.save_draft.clone();
        let sink = Arc::clone(&self.save_job_result);
        let ctx_c = ctx.clone();
        std::thread::spawn(move || {
            let res = apply_save_stats(&vexe, &gexe, &inv, &slot, &draft)
                .map(|updated| (updated, Some(format!("Saved & re-signed {} cleanly (backup saved).", slot.slot_id))));
            *sink.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
            ctx_c.request_repaint();
        });
    }

    fn poll_save_job(&mut self) {
        let pending = self.save_job_result.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(res) = pending {
            match res {
                Ok((draft, toast)) => {
                    self.save_draft = draft;
                    if let Some(msg) = toast {
                        self.refresh_saves();
                        self.save_draft.loaded_for_dir = self
                            .selected_save_idx
                            .and_then(|i| self.save_inv.slots.get(i))
                            .map(|s| s.container_dir.clone());
                        self.set_toast(msg);
                    }
                }
                Err(err) => {
                    self.save_draft.loading = false;
                    self.save_draft.error_message = Some(err.clone());
                    self.set_toast(err);
                }
            }
        }
    }

    fn refresh_game_validation(&mut self) {
        self.hw.refresh_drive(&self.cfg.game_exe);
        self.game_val = validate_game_path(&self.cfg.game_exe);
    }

    fn save_with_feedback(&mut self) {
        match self.cfg.save_all(&self.hw) {
            Ok(()) => self.set_toast("Saved settings."),
            Err(e) => self.set_toast(format!("Save error: {e}")),
        }
    }

    fn advance_bg_gif(&mut self, ctx: &egui::Context) {
        if self.bg_raw_frames.is_empty() {
            return;
        }
        if self.tab == Tab::Home {
            // Smooth 60 FPS single-texture CPU blend refresh
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    fn start_shader_task(&mut self, task_id: &str, vendor: GpuVendor) {
        self.cfg.pending_shader_task = task_id.to_string();
        let _ = self.cfg.save_json_only();
        match task_id {
            "compile_only" => spawn_compile_shaders_only(
                self.cfg.clone(),
                self.hw.clone(),
                vendor,
                Arc::clone(&self.worker),
            ),
            "warm_active" => spawn_warm_psos_only(
                self.cfg.clone(),
                self.hw.clone(),
                vendor,
                true,
                Arc::clone(&self.worker),
            ),
            "warm_all" => spawn_warm_psos_only(
                self.cfg.clone(),
                self.hw.clone(),
                vendor,
                false,
                Arc::clone(&self.worker),
            ),
            _ => spawn_preload(
                self.cfg.clone(),
                self.hw.clone(),
                vendor,
                Arc::clone(&self.worker),
            ),
        }
    }

    fn resume_pending_shader_task(&mut self) {
        let task = self.cfg.pending_shader_task.clone();
        if task.is_empty() {
            return;
        }
        let vendor = if self.hw.vendor == GpuVendor::Amd {
            GpuVendor::Amd
        } else {
            GpuVendor::Nvidia
        };
        let (task_id, v) = if let Some(rest) = task.strip_prefix("amd:") {
            (rest, GpuVendor::Amd)
        } else if let Some(rest) = task.strip_prefix("nvidia:") {
            (rest, GpuVendor::Nvidia)
        } else {
            (task.as_str(), vendor)
        };
        self.start_shader_task(task_id, v);
    }

    fn current_bg_tex(&mut self) -> Option<&TextureHandle> {
        let n = self.bg_raw_frames.len();
        if n == 0 {
            return None;
        }
        if n == 1 {
            return self.bg_tex.as_ref();
        }
        // Calm 8.0s ping-pong cycle across denoised frames with smoothstep easing
        let half_secs = 4.0_f32;
        let phase = (self.bg_started.elapsed().as_secs_f32() / half_secs) % 2.0;
        let tri = if phase <= 1.0 { phase } else { 2.0 - phase };
        let pos = tri * ((n - 1) as f32);
        let idx0 = (pos.floor() as usize).min(n - 1);
        let idx1 = (idx0 + 1).min(n - 1);
        let t = pos - pos.floor();
        let frac = t * t * (3.0 - 2.0 * t);
        let w1 = (frac * 256.0).round().clamp(0.0, 256.0) as u16;

        if self.bg_cached_key != Some((idx0, idx1, w1)) {
            let f0 = &self.bg_raw_frames[idx0];
            let f1 = &self.bg_raw_frames[idx1];
            let w0 = 256 - w1;
            if f0.pixels.len() == f1.pixels.len() && self.bg_blend_buf.len() == f0.pixels.len() {
                for ((dst, p0), p1) in self
                    .bg_blend_buf
                    .iter_mut()
                    .zip(f0.pixels.iter())
                    .zip(f1.pixels.iter())
                {
                    let r = ((p0.r() as u16 * w0 + p1.r() as u16 * w1 + 128) >> 8) as u8;
                    let g = ((p0.g() as u16 * w0 + p1.g() as u16 * w1 + 128) >> 8) as u8;
                    let b = ((p0.b() as u16 * w0 + p1.b() as u16 * w1 + 128) >> 8) as u8;
                    *dst = Color32::from_rgb(r, g, b);
                }
                if let Some(tex) = &mut self.bg_tex {
                    tex.set(
                        ColorImage {
                            size: f0.size,
                            pixels: self.bg_blend_buf.clone(),
                        },
                        TextureOptions::LINEAR,
                    );
                }
            }
            self.bg_cached_key = Some((idx0, idx1, w1));
        }
        self.bg_tex.as_ref()
    }

    fn draw_merged_topbar(&mut self, ctx: &egui::Context, pal: &Palette) {
        egui::TopBottomPanel::top("merged_topbar")
            .exact_height(56.0)
            .frame(
                Frame::new()
                    .fill(pal.bg_topbar)
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.35)))
                    .inner_margin(Margin::symmetric(14, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    // Original MiamiVice header logo (`assets/logo.png`)
                    if let Some(tex) = &self.logo_tex {
                        let sz = tex.size_vec2();
                        let logo_h = 42.0;
                        let logo_w = logo_h * (sz.x / sz.y.max(1.0));
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::new(logo_w, logo_h), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else if let Some(tex) = &self.icon_tex {
                        let (logo_rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
                        ui.painter().image(
                            tex.id(),
                            logo_rect,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    }

                    // Center drag zone across empty top bar space
                    let right_controls_w = 150.0;
                    let drag_w = (ui.available_width() - right_controls_w).max(20.0);
                    let (_drag_rect, drag_resp) =
                        ui.allocate_exact_size(Vec2::new(drag_w, 32.0), Sense::click_and_drag());
                    if drag_resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if drag_resp.double_clicked() {
                        let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        // Borderless Close X
                        if top_win_btn(ui, pal, WinBtnKind::Close, "Close") {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        // Borderless Maximize / Restore
                        if top_win_btn(ui, pal, WinBtnKind::Maximize, "Maximize / Restore") {
                            let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_max));
                        }
                        // Borderless Minimize
                        if top_win_btn(ui, pal, WinBtnKind::Minimize, "Minimize") {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                        ui.add_space(6.0);

                        // Minimalistic monochrome Sun / Moon icon (no coloring)
                        let (t_rect, t_resp) = ui.allocate_exact_size(Vec2::new(28.0, 26.0), Sense::click());
                        if t_resp.hovered() {
                            ui.painter().rect_filled(
                                t_rect,
                                CornerRadius::same(5),
                                pal.card_alt.gamma_multiply(0.75),
                            );
                        }
                        let mono_col = if t_resp.hovered() { pal.text } else { pal.text_muted };
                        if self.cfg.dark_mode {
                            paint_moon_icon(ui.painter(), t_rect.center(), 7.0, mono_col, pal.bg_topbar);
                        } else {
                            paint_sun_icon(ui.painter(), t_rect.center(), 7.0, mono_col);
                        }
                        if t_resp
                            .on_hover_text(if self.cfg.dark_mode {
                                "Switch to Light Mode"
                            } else {
                                "Switch to Dark Mode"
                            })
                            .clicked()
                        {
                            self.cfg.dark_mode = !self.cfg.dark_mode;
                        }
                    });
                });
            });
    }

    fn draw_sidebar_animated(&mut self, ctx: &egui::Context, pal: &Palette) -> f32 {
        let width_t = ctx.animate_bool_with_time(
            egui::Id::new("sidebar_slide_anim"),
            self.cfg.sidebar_open,
            0.22,
        );
        if width_t <= 0.01 {
            return 0.0;
        }
        let target_w = 196.0 * width_t;
        egui::SidePanel::left("sidebar")
            .exact_width(target_w)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(pal.bg_sidebar)
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.4))),
            )
            .show(ctx, |ui| {
                ui.set_clip_rect(ui.max_rect());
                ui.add_space(12.0);

                for &t in &Tab::ALL {
                    let selected = self.tab == t;
                    let row_w = (ui.available_width() - 16.0).max(10.0);
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::new(row_w, 38.0), Sense::click());
                        let fill = if selected {
                            pal.pink_deep.gamma_multiply(if pal.dark { 0.34 } else { 0.22 })
                        } else if resp.hovered() {
                            pal.card_alt.gamma_multiply(0.75)
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter()
                            .rect_filled(rect, CornerRadius::same(6), fill);
                        let text_col = if selected { pal.pink } else { pal.text };
                        ui.painter().text(
                            Pos2::new(rect.left() + 14.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            t.title(),
                            FontId::proportional(14.5),
                            text_col,
                        );
                        if resp.clicked() {
                            self.tab = t;
                            self.quick_popup_open = false;
                            if t == Tab::Saves {
                                self.refresh_saves();
                            } else if t == Tab::Game {
                                self.refresh_game_validation();
                            }
                        }
                    });
                    ui.add_space(4.0);
                }

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.add_space(10.0);
                    let (foot_rect, _) =
                        ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
                    let tx = foot_rect.left() + 14.0;
                    ui.painter().text(
                        Pos2::new(tx, foot_rect.top() + 7.0),
                        egui::Align2::LEFT_CENTER,
                        "F1 Menu · F3 Stats",
                        FontId::proportional(10.5),
                        pal.text_muted,
                    );
                    ui.painter().text(
                        Pos2::new(tx, foot_rect.top() + 21.0),
                        egui::Align2::LEFT_CENTER,
                        "Alt+Enter Fullscreen",
                        FontId::proportional(10.5),
                        pal.text_muted,
                    );
                    ui.painter().text(
                        Pos2::new(tx, foot_rect.top() + 36.0),
                        egui::Align2::LEFT_CENTER,
                        format!("v{} · MiamiVice", env!("CARGO_PKG_VERSION")),
                        FontId::proportional(11.0),
                        pal.text_muted,
                    );

                    let gh_rect = Rect::from_center_size(
                        Pos2::new(foot_rect.right() - 24.0, foot_rect.center().y + 3.0),
                        Vec2::splat(28.0),
                    );
                    let gh_resp = ui.allocate_rect(gh_rect, Sense::click());
                    if gh_resp.hovered() {
                        ui.painter().rect_filled(
                            gh_rect,
                            CornerRadius::same(6),
                            pal.card_alt.gamma_multiply(0.8),
                        );
                    }
                    let gh_col = if gh_resp.hovered() { pal.text } else { pal.text_muted };
                    if let Some(tex) = &self.github_tex {
                        let icon_r = Rect::from_center_size(gh_rect.center(), Vec2::splat(20.0));
                        ui.painter().image(
                            tex.id(),
                            icon_r,
                            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                            gh_col,
                        );
                    } else {
                        ui.painter().circle_stroke(
                            gh_rect.center(),
                            8.0,
                            Stroke::new(1.5_f32, gh_col),
                        );
                    }
                    if gh_resp
                        .on_hover_text(format!("GitHub Repository\n{GITHUB_REPO_URL}"))
                        .clicked()
                    {
                        open_url(GITHUB_REPO_URL);
                    }
                });
            });
        target_w
    }

    fn paint_palms_backdrop(&self, ui: &egui::Ui, rect: Rect, pal: &Palette, alpha_u8: u8) {
        if let Some(tex) = &self.palms_tex {
            let tint = if pal.dark {
                Color32::from_rgba_unmultiplied(230, 175, 255, alpha_u8)
            } else {
                Color32::from_rgba_unmultiplied(150, 75, 130, alpha_u8)
            };
            let tex_sz = tex.size_vec2();
            let scale = (rect.width() / tex_sz.x).max(rect.height() / tex_sz.y);
            let draw_sz = tex_sz * scale;
            let draw_rect = Rect::from_center_size(rect.center(), draw_sz);
            ui.painter().image(
                tex.id(),
                draw_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
        }
    }

    fn draw_home(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, pal: &Palette) {
        let full = ui.max_rect();
        ui.set_clip_rect(full);

        // Full-bleed animated background GIF (`download.gif` denoised + CPU-blended to single opaque GPU texture -> zero flicker)
        if let Some(tex) = self.current_bg_tex() {
            let tex_sz = tex.size_vec2();
            let scale = (full.width() / tex_sz.x.max(1.0)).max(full.height() / tex_sz.y.max(1.0));
            let draw_sz = tex_sz * scale;
            let img_rect = Rect::from_center_size(full.center(), draw_sz);
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
            ui.painter().image(tex.id(), img_rect, uv, Color32::WHITE);
        }

        // Theme veil: Dark mode gently dims GIF with violet tint; Light mode gives airy sunrise haze
        let veil = if pal.dark {
            Color32::from_rgba_unmultiplied(22, 9, 42, 96)
        } else {
            Color32::from_rgba_unmultiplied(255, 232, 224, 34)
        };
        ui.painter().rect_filled(full, 0.0, veil);

        // Smooth single-mesh vertical bottom gradient scrim (zero horizontal banding lines)
        let scrim_top = full.bottom() - 104.0;
        let top_col = Color32::TRANSPARENT;
        let bot_col = if pal.dark {
            Color32::from_rgba_unmultiplied(18, 7, 34, 130)
        } else {
            Color32::from_rgba_unmultiplied(255, 226, 214, 110)
        };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(Pos2::new(full.left(), scrim_top), top_col);
        mesh.colored_vertex(Pos2::new(full.right(), scrim_top), top_col);
        mesh.colored_vertex(Pos2::new(full.right(), full.bottom()), bot_col);
        mesh.colored_vertex(Pos2::new(full.left(), full.bottom()), bot_col);
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(egui::Shape::mesh(mesh));

        // Top-left subtle GitHub Update Available notifier (faded gray + (!) icon + low-opacity buttons)
        let (upd_status, upd_dismissed) = {
            let st = self.updater.lock().unwrap_or_else(|e| e.into_inner());
            (st.status.clone(), st.dismissed)
        };
        let mut upd_progress: Option<(f32, String)> = None;
        if !upd_dismissed {
            let faded_txt = if pal.dark {
                Color32::from_rgba_unmultiplied(214, 214, 224, 168)
            } else {
                Color32::from_rgba_unmultiplied(64, 58, 76, 178)
            };
            let btn_fill = if pal.dark {
                Color32::from_rgba_unmultiplied(210, 210, 222, 24)
            } else {
                Color32::from_rgba_unmultiplied(64, 58, 76, 22)
            };
            let btn_stroke = if pal.dark {
                Color32::from_rgba_unmultiplied(215, 215, 228, 52)
            } else {
                Color32::from_rgba_unmultiplied(64, 58, 76, 56)
            };
            let banner_rect = Rect::from_min_size(
                Pos2::new(full.left() + 20.0, full.top() + 14.0),
                Vec2::new((full.width() - 40.0).max(260.0), 30.0),
            );
            match upd_status {
                UpdateStatus::Available(release) => {
                    let mut b_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(banner_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    b_ui.spacing_mut().item_spacing.x = 8.0;
                    let (ic_r, _) = b_ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_alert_icon(b_ui.painter(), ic_r.center(), 7.0, faded_txt);
                    b_ui.label(
                        RichText::new(format!("Update available (v{})", release.version))
                            .size(12.5)
                            .color(faded_txt),
                    );
                    let dl_btn = egui::Button::new(
                        RichText::new("Download Now").size(11.5).color(faded_txt),
                    )
                    .fill(btn_fill)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(92.0, 23.0));
                    if b_ui.add(dl_btn).clicked() {
                        spawn_update_download(
                            Arc::clone(&self.updater),
                            release,
                            self.cfg.runtime_dir.clone(),
                        );
                    }
                    let later_btn = egui::Button::new(
                        RichText::new("Later").size(11.5).color(faded_txt.gamma_multiply(0.85)),
                    )
                    .fill(Color32::from_rgba_unmultiplied(
                        btn_fill.r(),
                        btn_fill.g(),
                        btn_fill.b(),
                        14,
                    ))
                    .stroke(Stroke::new(1.0_f32, btn_stroke.gamma_multiply(0.75)))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(50.0, 23.0));
                    if b_ui.add(later_btn).clicked() {
                        self.updater.lock().unwrap_or_else(|e| e.into_inner()).dismissed = true;
                    }
                }
                UpdateStatus::Downloading {
                    version,
                    progress,
                    status,
                } => {
                    ctx.request_repaint_after(Duration::from_millis(80));
                    upd_progress = Some((progress, status));
                    let mut b_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(banner_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    b_ui.spacing_mut().item_spacing.x = 7.0;
                    let (ic_r, _) = b_ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_alert_icon(b_ui.painter(), ic_r.center(), 7.0, faded_txt);
                    b_ui.label(
                        RichText::new(format!(
                            "Downloading update v{} ({:.0}%)...",
                            version,
                            progress * 100.0
                        ))
                        .size(12.5)
                        .color(faded_txt),
                    );
                }
                UpdateStatus::ReadyToApply {
                    version,
                    apply_target,
                    is_exe_script,
                } => {
                    let mut b_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(banner_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    b_ui.spacing_mut().item_spacing.x = 8.0;
                    let (ic_r, _) = b_ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_alert_icon(b_ui.painter(), ic_r.center(), 7.0, faded_txt);
                    b_ui.label(
                        RichText::new(format!("Update v{} downloaded", version))
                            .size(12.5)
                            .color(faded_txt),
                    );
                    let apply_label = if is_exe_script {
                        "Restart & Apply"
                    } else {
                        "Open Update"
                    };
                    let apply_btn = egui::Button::new(
                        RichText::new(apply_label).size(11.5).color(faded_txt),
                    )
                    .fill(btn_fill)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(98.0, 23.0));
                    if b_ui.add(apply_btn).clicked()
                        && launch_apply_target(&apply_target, is_exe_script)
                    {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    let later_btn = egui::Button::new(
                        RichText::new("Later").size(11.5).color(faded_txt.gamma_multiply(0.85)),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, btn_stroke.gamma_multiply(0.75)))
                    .corner_radius(CornerRadius::same(5))
                    .min_size(Vec2::new(50.0, 23.0));
                    if b_ui.add(later_btn).clicked() {
                        self.updater.lock().unwrap_or_else(|e| e.into_inner()).dismissed = true;
                    }
                }
                UpdateStatus::Failed(err) => {
                    let mut b_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(banner_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    b_ui.spacing_mut().item_spacing.x = 8.0;
                    let (ic_r, _) = b_ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    paint_alert_icon(b_ui.painter(), ic_r.center(), 7.0, faded_txt);
                    b_ui.label(RichText::new(err).size(12.0).color(faded_txt));
                    let later_btn = egui::Button::new(
                        RichText::new("Later").size(11.5).color(faded_txt),
                    )
                    .fill(btn_fill)
                    .stroke(Stroke::new(1.0_f32, btn_stroke))
                    .corner_radius(CornerRadius::same(5));
                    if b_ui.add(later_btn).clicked() {
                        self.updater.lock().unwrap_or_else(|e| e.into_inner()).dismissed = true;
                    }
                }
                UpdateStatus::Idle | UpdateStatus::UpToDate => {}
            }
        }

        let (busy, progress, status_txt) = {
            let st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            (st.busy, st.progress, st.status.clone())
        };
        let active_progress = if let Some((p, ref s)) = upd_progress {
            Some((p, s.as_str()))
        } else if busy && progress > 0.01 {
            Some((progress, status_txt.as_str()))
        } else if let Some(dp) = self.demo_progress {
            Some((dp, "Preloading shaders & warm cache..."))
        } else {
            None
        };

        // Bottom-left: Tommy Vercetti Progress Bar (when preloading) OR discreet toast
        if let Some((pct, msg)) = active_progress {
            let bar_rect = Rect::from_min_size(
                Pos2::new(full.left() + 26.0, full.bottom() - 102.0),
                Vec2::new((full.width() - 320.0).clamp(240.0, 520.0), 84.0),
            );
            self.draw_tommy_progress(ui, pal, bar_rect, pct, msg);
        } else if !self.status_toast.is_empty() {
            let toast_pos = Pos2::new(full.left() + 26.0, full.bottom() - 38.0);
            ui.painter().text(
                toast_pos,
                egui::Align2::LEFT_CENTER,
                &self.status_toast,
                FontId::proportional(13.0),
                if pal.dark { pal.peach } else { pal.text },
            );
        }

        // Bottom-right ONLY: Minimalistic frosted Gear button + Vice City Play button
        let (busy, active_task) = {
            let st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            (st.busy, st.active_task)
        };
        let resume_pending = !busy && !self.cfg.pending_shader_task.is_empty();
        let play_size = Vec2::new(164.0, 48.0);
        let gear_size = Vec2::new(46.0, 48.0);
        let margin_r = 26.0;
        let margin_b = 24.0;
        let play_rect = Rect::from_min_size(
            Pos2::new(full.right() - margin_r - play_size.x, full.bottom() - margin_b - play_size.y),
            play_size,
        );
        let gear_rect = Rect::from_min_size(
            Pos2::new(play_rect.left() - 10.0 - gear_size.x, play_rect.top()),
            gear_size,
        );
        if busy && active_task != ActiveTask::GameRunning {
            let icon_sz = Vec2::new(36.0, 48.0);
            let cancel_rect = Rect::from_min_size(
                Pos2::new(gear_rect.left() - 8.0 - icon_sz.x, play_rect.top()),
                icon_sz,
            );
            let pause_rect = Rect::from_min_size(
                Pos2::new(cancel_rect.left() - 6.0 - icon_sz.x, play_rect.top()),
                icon_sz,
            );
            let bg = if pal.dark {
                Color32::from_rgba_unmultiplied(20, 12, 34, 110)
            } else {
                Color32::from_rgba_unmultiplied(255, 252, 250, 145)
            };
            let stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 50));
            let p_resp = ui.allocate_rect(pause_rect, Sense::click());
            ui.painter().rect(pause_rect, CornerRadius::same(8), bg, stroke, egui::StrokeKind::Inside);
            paint_pause_icon(ui.painter(), pause_rect.center(), 6.5, pal.cyan);
            if p_resp.on_hover_text("Pause (progress saved — resume anytime)").clicked() {
                stop_worker_process(&self.worker, true);
            }
            let c_resp = ui.allocate_rect(cancel_rect, Sense::click());
            ui.painter().rect(cancel_rect, CornerRadius::same(8), bg, stroke, egui::StrokeKind::Inside);
            paint_cancel_icon(ui.painter(), cancel_rect.center(), 5.5, pal.coral);
            if c_resp.on_hover_text("Cancel current process").clicked() {
                stop_worker_process(&self.worker, false);
            }
        }

        let gear_resp = ui.allocate_rect(gear_rect, Sense::click());
        let gear_active = self.quick_popup_open || gear_resp.hovered();
        let gear_bg = if pal.dark {
            if gear_active {
                Color32::from_rgba_unmultiplied(245, 245, 255, 38)
            } else {
                Color32::from_rgba_unmultiplied(20, 12, 34, 88)
            }
        } else if gear_active {
            Color32::from_rgba_unmultiplied(54, 42, 74, 38)
        } else {
            Color32::from_rgba_unmultiplied(255, 252, 250, 125)
        };
        let gear_stroke = if pal.dark {
            if gear_active {
                Color32::from_rgba_unmultiplied(255, 255, 255, 110)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 42)
            }
        } else if gear_active {
            Color32::from_rgba_unmultiplied(72, 58, 92, 105)
        } else {
            Color32::from_rgba_unmultiplied(72, 58, 92, 48)
        };
        let gear_fg = if pal.dark {
            if gear_active {
                Color32::from_rgba_unmultiplied(255, 255, 255, 240)
            } else {
                Color32::from_rgba_unmultiplied(235, 232, 244, 195)
            }
        } else if gear_active {
            Color32::from_rgba_unmultiplied(46, 36, 62, 240)
        } else {
            Color32::from_rgba_unmultiplied(64, 52, 82, 190)
        };
        ui.painter().rect(
            gear_rect,
            CornerRadius::same(8),
            gear_bg,
            Stroke::new(1.0_f32, gear_stroke),
            egui::StrokeKind::Inside,
        );
        paint_gear_icon(ui.painter(), gear_rect.center(), 9.2, gear_fg);
        if gear_resp.on_hover_text("Quick Settings").clicked() {
            self.quick_popup_open = !self.quick_popup_open;
        }

        let play_resp = ui.allocate_rect(play_rect, if busy { Sense::hover() } else { Sense::click() });
        let play_fill = if busy {
            pal.card_alt
        } else if play_resp.hovered() {
            pal.pink
        } else {
            pal.coral
        };
        let play_rim = if play_resp.hovered() { pal.peach } else { pal.pink };
        // Soft neon outer glow on hover
        if !busy && play_resp.hovered() {
            ui.painter().rect_filled(
                play_rect.expand(3.0),
                CornerRadius::same(10),
                pal.pink.gamma_multiply(0.28),
            );
        }
        ui.painter().rect(
            play_rect,
            CornerRadius::same(8),
            play_fill,
            Stroke::new(1.4_f32, play_rim),
            egui::StrokeKind::Inside,
        );
        paint_play_triangle(
            ui.painter(),
            Pos2::new(play_rect.left() + 34.0, play_rect.center().y),
            7.2,
            Color32::WHITE,
        );
        let play_label = if busy {
            match active_task {
                ActiveTask::CompilingShaders => "Compiling...",
                ActiveTask::WarmingPsos => "Warming...",
                ActiveTask::InstallingSdk => "Installing SDK...",
                ActiveTask::GameRunning | ActiveTask::Idle => "Running...",
            }
        } else if resume_pending {
            "Resume"
        } else {
            "Play"
        };
        let font_sz = if play_label.len() > 11 { 18.5 } else { 26.0 };
        let play_font = FontId::new(font_sz, FontFamily::Name("play_vice".into()));
        let label_pos = Pos2::new(play_rect.center().x + 12.0, play_rect.center().y - 1.0);
        // Subtle crisp GTA shadow behind Pricedown text
        ui.painter().text(
            label_pos + Vec2::new(1.5, 1.5),
            egui::Align2::CENTER_CENTER,
            play_label,
            play_font.clone(),
            Color32::from_rgba_unmultiplied(18, 6, 30, 120),
        );
        ui.painter().text(
            label_pos,
            egui::Align2::CENTER_CENTER,
            play_label,
            play_font,
            Color32::WHITE,
        );
        if !busy && play_resp.clicked() {
            if resume_pending {
                self.set_toast("Resuming shader caching...");
                self.resume_pending_shader_task();
            } else {
                let active_vendor = if self.hw.vendor == GpuVendor::Amd {
                    GpuVendor::Amd
                } else {
                    GpuVendor::Nvidia
                };
                if self.cfg.cache_root.trim().is_empty() {
                    if let Some(folder) = rfd::FileDialog::new()
                        .set_title("Select Shader Cache Folder")
                        .pick_folder()
                    {
                        self.cfg.cache_root = folder.to_string_lossy().into_owned();
                        self.save_with_feedback();
                        if let Ok(mut st) = self.worker.lock() {
                            st.launch_after_compile = true;
                        }
                        self.set_toast("Cache folder selected — compiling shaders before launch...");
                        self.start_shader_task("preload", active_vendor);
                    } else {
                        self.set_toast("Select a shader cache folder to compile shaders before playing.");
                    }
                } else {
                    let cache_dir = self.cfg.effective_cache_dir(&self.hw);
                    let stats = scan_cache_stats(&cache_dir);
                    let cur_fp = self.cfg.shader_source_fingerprint(&self.hw);
                    let shaders_missing = stats.shader_files < 25_000;
                    let shaders_changed = !self.cfg.last_shader_fingerprint.is_empty()
                        && self.cfg.last_shader_fingerprint != cur_fp;
                    if shaders_missing || shaders_changed {
                        if let Ok(mut st) = self.worker.lock() {
                            st.launch_after_compile = true;
                        }
                        self.set_toast(if shaders_missing {
                            "Shader cache empty/incomplete — compiling before launch..."
                        } else {
                            "Shader changes detected — recompiling before launch..."
                        });
                        self.start_shader_task("preload", active_vendor);
                    } else {
                        if self.cfg.last_shader_fingerprint.is_empty() {
                            self.cfg.last_shader_fingerprint = cur_fp;
                        }
                        self.save_with_feedback();
                        spawn_game(self.cfg.clone(), self.hw.clone(), Arc::clone(&self.worker));
                        if self.cfg.close_on_launch {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                }
            }
        }

        // Smooth cubic ease-out Quick Settings popup in a dedicated foreground Area
        let popup_anim = ctx.animate_bool_with_time(
            egui::Id::new("quick_popup_fade"),
            self.quick_popup_open,
            0.15,
        );
        if popup_anim > 0.01 {
            let ease = 1.0 - (1.0 - popup_anim).powi(3);
            let pop_w = (full.width() - 36.0).clamp(320.0, 464.0);
            let pop_h = (full.height() - 106.0).clamp(300.0, 412.0);
            let slide_y = (1.0 - ease) * 10.0;
            let pop_pos = Pos2::new(
                (play_rect.right() - pop_w).max(full.left() + 18.0),
                (play_rect.top() - 12.0 - pop_h + slide_y).max(full.top() + 12.0),
            );
            egui::Area::new(egui::Id::new("quick_settings_popup_area"))
                .order(egui::Order::Foreground)
                .fixed_pos(pop_pos)
                .interactable(self.quick_popup_open)
                .show(ctx, |area_ui| {
                    area_ui.set_opacity(ease);
                    let (pop_rect, _) =
                        area_ui.allocate_exact_size(Vec2::new(pop_w, pop_h), Sense::hover());
                    self.draw_quick_settings_popup(ctx, area_ui, pal, pop_rect, ease);
                });
        }
    }

    fn draw_quick_settings_popup(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        pal: &Palette,
        rect: Rect,
        alpha_t: f32,
    ) {
        let shadow = Color32::from_rgba_unmultiplied(12, 4, 24, (130.0 * alpha_t) as u8);
        ui.painter()
            .rect_filled(rect.translate(Vec2::new(0.0, 5.0)).expand(2.0), CornerRadius::same(12), shadow);
        ui.painter().rect(
            rect,
            CornerRadius::same(10),
            pal.card.gamma_multiply(if pal.dark { 0.97 } else { 0.99 }),
            Stroke::new(1.5_f32, pal.border),
            egui::StrokeKind::Inside,
        );

        let inner = rect.shrink(18.0);
        let mut child_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::LEFT)));
        child_ui.horizontal(|ui| {
            ui.label(RichText::new("Quick Settings").size(16.5).strong().color(pal.pink));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if small_round_btn(ui, pal, "×", true) {
                    self.quick_popup_open = false;
                }
                ui.add_space(6.0);
                let opt_btn = egui::Button::new(
                    RichText::new("Auto-Optimize")
                        .size(12.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(pal.magenta)
                .stroke(Stroke::new(1.0_f32, pal.cyan))
                .min_size(Vec2::new(118.0, 28.0))
                .corner_radius(CornerRadius::same(6));
                if ui.add(opt_btn).clicked() {
                    let msg = self.cfg.apply_auto_optimize(&self.hw);
                    self.set_toast(msg);
                }
            });
        });

        child_ui.add_space(8.0);
        child_ui.separator();
        child_ui.add_space(8.0);

        egui::Grid::new("quick_popup_grid")
            .num_columns(2)
            .spacing([14.0, 10.0])
            .show(&mut child_ui, |ui| {
                ui.label(RichText::new("Preset").color(pal.text_muted));
                let mut chosen = self.cfg.preset;
                egui::ComboBox::from_id_salt("pop_preset")
                    .width(248.0)
                    .selected_text(chosen.label())
                    .show_ui(ui, |ui| {
                        for p in [
                            HardwarePreset::XboxSeriesX,
                            HardwarePreset::XboxSeriesS,
                            HardwarePreset::Custom,
                        ] {
                            ui.selectable_value(&mut chosen, p, p.label());
                        }
                    });
                if chosen != self.cfg.preset {
                    self.cfg.apply_preset(chosen, &self.hw);
                }
                ui.end_row();

                ui.label(RichText::new("Display Mode").color(pal.text_muted));
                egui::ComboBox::from_id_salt("pop_disp")
                    .width(248.0)
                    .selected_text(match self.cfg.display_mode {
                        DisplayMode::Borderless => "Borderless Fullscreen",
                        DisplayMode::Windowed => "Windowed",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cfg.display_mode, DisplayMode::Borderless, "Borderless Fullscreen");
                        ui.selectable_value(&mut self.cfg.display_mode, DisplayMode::Windowed, "Windowed");
                    });
                ui.end_row();

                ui.label(RichText::new("Resolution").color(pal.text_muted));
                egui::ComboBox::from_id_salt("pop_res")
                    .width(248.0)
                    .selected_text(self.cfg.resolution.label())
                    .show_ui(ui, |ui| {
                        for r in [Resolution::R720p, Resolution::R1080p, Resolution::R1440p] {
                            if ui.selectable_value(&mut self.cfg.resolution, r, r.label()).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
                ui.end_row();

                ui.label(RichText::new("Upscaler").color(pal.text_muted));
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("pop_up")
                        .width(126.0)
                        .selected_text(self.cfg.upscaler.label())
                        .show_ui(ui, |ui| {
                            for u in [
                                UpscalerChoice::Auto,
                                UpscalerChoice::NvidiaDlss,
                                UpscalerChoice::AmdFsr,
                                UpscalerChoice::Native,
                            ] {
                                if ui.selectable_value(&mut self.cfg.upscaler, u, u.label()).changed() {
                                    self.cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("pop_uq")
                        .width(114.0)
                        .selected_text(self.cfg.upscale_quality.label())
                        .show_ui(ui, |ui| {
                            for q in [
                                UpscaleQuality::Quality,
                                UpscaleQuality::Balanced,
                                UpscaleQuality::Performance,
                                UpscaleQuality::DlaaNative,
                            ] {
                                if ui.selectable_value(&mut self.cfg.upscale_quality, q, q.label()).changed() {
                                    self.cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                });
                ui.end_row();

                ui.label(RichText::new("GPU Cache").color(pal.text_muted));
                egui::ComboBox::from_id_salt("pop_cache")
                    .width(248.0)
                    .selected_text(self.cfg.vendor_cache_mode.label())
                    .show_ui(ui, |ui| {
                        for m in [VendorCacheMode::AutoDetect, VendorCacheMode::Nvidia, VendorCacheMode::Amd] {
                            ui.selectable_value(&mut self.cfg.vendor_cache_mode, m, m.label());
                        }
                    });
                ui.end_row();
            });

        child_ui.add_space(10.0);
        // Frame Lock Slider (0 = V-Sync, 1..=240 = FPS cap, 241 = Unlimited)
        draw_frame_lock_slider(&mut child_ui, pal, &mut self.cfg.frame_lock, &mut self.cfg.preset);
        setting_desc(
            &mut child_ui,
            pal,
            "Slide left for V-Sync, middle for a custom FPS cap, or far right for Unlimited FPS.",
        );
        setting_desc(
            &mut child_ui,
            pal,
            "Auto-Optimize picks the best resolution, upscaler, and cache route for your PC.",
        );

        child_ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let save_btn = egui::Button::new(RichText::new("Save & Apply").size(13.5).strong().color(Color32::WHITE))
                        .fill(pal.coral)
                        .stroke(Stroke::new(1.0_f32, pal.peach))
                        .min_size(Vec2::new(132.0, 32.0))
                        .corner_radius(CornerRadius::same(6));
                    if ui.add(save_btn).clicked() {
                        self.save_with_feedback();
                    }
                });
            });
        });
        let _ = ctx;
    }

    /// Renders the shader preload progress bar with transparent Tommy Vercetti riding
    /// seamlessly INSIDE the bar fill (no yellowish head tip, zero protruding edges)
    /// and a crisp percentage readout on the right.
    fn draw_tommy_progress(
        &self,
        ui: &egui::Ui,
        pal: &Palette,
        area: Rect,
        pct: f32,
        status: &str,
    ) {
        let clamped = pct.clamp(0.0, 1.0);
        let pct_int = (clamped * 100.0).round() as u32;

        // Clean status label above bar
        ui.painter().text(
            Pos2::new(area.left() + 2.0, area.top() + 8.0),
            egui::Align2::LEFT_CENTER,
            status,
            FontId::proportional(12.5),
            pal.text,
        );

        let track_w = (area.width() - 48.0).max(120.0);
        let track_h = 16.0;
        let track = Rect::from_min_size(
            Pos2::new(area.left(), area.bottom() - 18.0 - track_h),
            Vec2::new(track_w, track_h),
        );
        ui.painter().rect(
            track,
            CornerRadius::same(8),
            pal.card,
            Stroke::new(1.0_f32, pal.purple),
            egui::StrokeKind::Inside,
        );

        let aspect = self
            .tommy_tex
            .as_ref()
            .map_or(1.06, |t| t.size()[0] as f32 / (t.size()[1].max(1) as f32));
        let rider_h = 42.0;
        let rider_w = rider_h * aspect;
        let rider_left = track.left() + 2.0 + clamped * (track.width() - rider_w - 4.0).max(0.0);
        let fill_right = if clamped > 0.0 {
            (rider_left + rider_w * 0.50).clamp(track.left() + 8.0, track.right() - 1.0)
        } else {
            track.left() + 1.0
        };

        // Clipped strictly inside the bar border so the gradient fill never protrudes
        let clip = ui.painter().with_clip_rect(track.shrink(1.0));
        if fill_right > track.left() + 2.0 {
            let fill_rect = Rect::from_min_max(
                Pos2::new(track.left() + 1.0, track.top() + 1.0),
                Pos2::new(fill_right, track.bottom() - 1.0),
            );
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(fill_rect.left_top(), pal.magenta);
            mesh.colored_vertex(fill_rect.right_top(), pal.pink);
            mesh.colored_vertex(fill_rect.right_bottom(), pal.coral);
            mesh.colored_vertex(fill_rect.left_bottom(), pal.magenta);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            clip.add(egui::Shape::mesh(mesh));
        }

        if let Some(tex) = &self.tommy_tex {
            let rider_rect = Rect::from_min_size(
                Pos2::new(rider_left, track.center().y - rider_h * 0.5),
                Vec2::new(rider_w, rider_h),
            );
            ui.painter().image(
                tex.id(),
                rider_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        // Percentage indicator cleanly on the right side of the bar
        ui.painter().text(
            Pos2::new(track.right() + 10.0, track.center().y),
            egui::Align2::LEFT_CENTER,
            format!("{pct_int}%"),
            FontId::proportional(13.5),
            pal.peach,
        );
    }

    fn draw_graphics(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        rounded_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Display & Frame Pacing").size(14.5).strong().color(pal.pink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let opt_btn = egui::Button::new(
                        RichText::new("Auto-Optimize")
                            .size(12.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(pal.magenta)
                    .stroke(Stroke::new(1.0_f32, pal.cyan))
                    .min_size(Vec2::new(118.0, 26.0))
                    .corner_radius(CornerRadius::same(6));
                    if ui.add(opt_btn).clicked() {
                        let msg = self.cfg.apply_auto_optimize(&self.hw);
                        self.set_toast(msg);
                    }
                });
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Display mode").color(pal.text_muted));
                ui.add_space(6.0);
                egui::ComboBox::from_id_salt("gfx_disp")
                    .width(205.0)
                    .selected_text(match self.cfg.display_mode {
                        DisplayMode::Borderless => "Borderless Fullscreen",
                        DisplayMode::Windowed => "Windowed",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cfg.display_mode, DisplayMode::Borderless, "Borderless Fullscreen");
                        ui.selectable_value(&mut self.cfg.display_mode, DisplayMode::Windowed, "Windowed");
                    });
                ui.add_space(16.0);
                ui.label(RichText::new("Resolution").color(pal.text_muted));
                ui.add_space(6.0);
                egui::ComboBox::from_id_salt("gfx_res")
                    .width(190.0)
                    .selected_text(self.cfg.resolution.label())
                    .show_ui(ui, |ui| {
                        for r in [Resolution::R720p, Resolution::R1080p, Resolution::R1440p] {
                            if ui.selectable_value(&mut self.cfg.resolution, r, r.label()).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
            });
            setting_desc(
                ui,
                pal,
                "Borderless Fullscreen fills your screen safely without Alt+Tab freezes. Lower resolution boosts FPS on mid-range GPUs.",
            );
            ui.add_space(6.0);
            draw_frame_lock_slider(ui, pal, &mut self.cfg.frame_lock, &mut self.cfg.preset);
            setting_desc(
                ui,
                pal,
                "Set to 0 for V-Sync, 1-240 to cap FPS for steadier frame times, or drag all the way right for Unlimited FPS.",
            );
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Upscaling & Frame Generation");
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Upscaler").color(pal.text_muted));
                egui::ComboBox::from_id_salt("gfx_up")
                    .width(185.0)
                    .selected_text(self.cfg.upscaler.label())
                    .show_ui(ui, |ui| {
                        for u in [
                            UpscalerChoice::Auto,
                            UpscalerChoice::NvidiaDlss,
                            UpscalerChoice::AmdFsr,
                            UpscalerChoice::Native,
                        ] {
                            if ui.selectable_value(&mut self.cfg.upscaler, u, u.label()).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
                ui.add_space(14.0);
                ui.label(RichText::new("Quality").color(pal.text_muted));
                egui::ComboBox::from_id_salt("gfx_uq")
                    .width(175.0)
                    .selected_text(self.cfg.upscale_quality.label())
                    .show_ui(ui, |ui| {
                        for q in [
                            UpscaleQuality::Quality,
                            UpscaleQuality::Balanced,
                            UpscaleQuality::Performance,
                            UpscaleQuality::DlaaNative,
                        ] {
                            if ui.selectable_value(&mut self.cfg.upscale_quality, q, q.label()).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
            });
            setting_desc(
                ui,
                pal,
                "Renders at a slightly lower internal resolution and reconstructs a crisp image using NVIDIA DLSS or AMD FSR.",
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Frame Generation").color(pal.text_muted));
                egui::ComboBox::from_id_salt("gfx_fg")
                    .width(220.0)
                    .selected_text(self.cfg.frame_gen.label())
                    .show_ui(ui, |ui| {
                        for f in [
                            FrameGenChoice::Off,
                            FrameGenChoice::Auto,
                            FrameGenChoice::DlssFg,
                            FrameGenChoice::Fsr3,
                        ] {
                            if ui.selectable_value(&mut self.cfg.frame_gen, f, f.label()).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
            });
            setting_desc(
                ui,
                pal,
                "Generates an extra frame between real frames (2x visual smoothness). AMD FSR 3 works on RTX 20/30 and RX GPUs.",
            );
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Texture Quality");
            let tex_label = match self.cfg.texture_max_dim {
                0 => "Native (Full Detail)",
                4096 => "Ultra (4096 px)",
                2048 => "High (2048 px)",
                _ => "Medium (1024 px)",
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Texture Detail").color(pal.text_muted));
                egui::ComboBox::from_id_salt("gfx_texdim")
                    .width(185.0)
                    .selected_text(tex_label)
                    .show_ui(ui, |ui| {
                        for (d, lbl) in [
                            (0u32, "Native (Full Detail)"),
                            (4096, "Ultra (4096 px)"),
                            (2048, "High (2048 px)"),
                            (1024, "Medium (1024 px)"),
                        ] {
                            if ui.selectable_value(&mut self.cfg.texture_max_dim, d, lbl).changed() {
                                self.cfg.preset = HardwarePreset::Custom;
                            }
                        }
                    });
            });
            setting_desc(
                ui,
                pal,
                "Controls maximum texture resolution. Keep Native on 10 GB+ GPUs to avoid missing or blurry textures; lower for 8 GB cards.",
            );
        });

        ui.add_space(12.0);
        // Collapsible Advanced Graphics Settings dropdown right beneath normal settings
        rounded_card(ui, pal, |ui| {
            let hdr_w = ui.available_width();
            let (hdr_rect, hdr_resp) = ui.allocate_exact_size(Vec2::new(hdr_w, 34.0), Sense::click());
            if hdr_resp.hovered() {
                ui.painter().rect_filled(
                    hdr_rect,
                    CornerRadius::same(6),
                    pal.card_alt.gamma_multiply(0.55),
                );
            }
            // Vector dropdown arrow
            let cx = hdr_rect.left() + 10.0;
            let cy = hdr_rect.center().y;
            let arrow_col = pal.pink;
            let arrow_st = Stroke::new(1.8_f32, arrow_col);
            if self.gfx_advanced_open {
                ui.painter().line_segment([Pos2::new(cx - 4.5, cy - 2.0), Pos2::new(cx, cy + 3.0)], arrow_st);
                ui.painter().line_segment([Pos2::new(cx, cy + 3.0), Pos2::new(cx + 4.5, cy - 2.0)], arrow_st);
            } else {
                ui.painter().line_segment([Pos2::new(cx - 2.0, cy - 4.5), Pos2::new(cx + 3.0, cy)], arrow_st);
                ui.painter().line_segment([Pos2::new(cx + 3.0, cy), Pos2::new(cx - 2.0, cy + 4.5)], arrow_st);
            }
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 24.0, cy - 6.0),
                egui::Align2::LEFT_CENTER,
                "Advanced Graphics Settings",
                FontId::proportional(14.5),
                pal.pink,
            );
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 24.0, cy + 9.5),
                egui::Align2::LEFT_CENTER,
                "Ray tracing, lighting tweaks, mip LOD bias, streaming detail, and low-latency present",
                FontId::proportional(11.0),
                pal.text_muted.gamma_multiply(0.80),
            );
            if hdr_resp.clicked() {
                self.gfx_advanced_open = !self.gfx_advanced_open;
            }

            if self.gfx_advanced_open {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                if self.cfg.frame_lock != FRAME_LOCK_VSYNC {
                    ui.checkbox(
                        &mut self.cfg.allow_tearing,
                        "Low-Latency Present (Allow Screen Tearing)",
                    );
                    setting_desc(
                        ui,
                        pal,
                        "Uses DXGI immediate present to cut input lag when V-Sync is off.",
                    );
                    ui.add_space(4.0);
                }

                ui.add_enabled(
                    self.hw.dxr_supported && !self.hw.is_8gb_tier(),
                    egui::Checkbox::new(&mut self.cfg.ray_tracing, "Hardware Ray-Traced Shadows (DXR)"),
                );
                setting_desc(
                    ui,
                    pal,
                    "Enables real-time ray-traced shadows on RTX / RX 6000+ GPUs (heavier GPU load; disabled on 8 GB cards).",
                );
                ui.add_space(4.0);

                ui.checkbox(&mut self.cfg.ambient_light, "Soft Ambient Indirect Lighting");
                setting_desc(
                    ui,
                    pal,
                    "Adds balanced ambient fill light so dark interiors and night scenes stay readable.",
                );
                ui.add_space(4.0);

                ui.checkbox(&mut self.cfg.ambient_specular, "Surface Reflection Specular Estimate");
                setting_desc(
                    ui,
                    pal,
                    "Approximates glossy highlights on wet roads, metal, and cars when ray-traced reflections are off.",
                );
                ui.add_space(4.0);

                ui.checkbox(&mut self.cfg.early_depth, "Early Depth-Stencil Optimization");
                setting_desc(
                    ui,
                    pal,
                    "Skips shading hidden pixels behind walls to save GPU time with zero visual loss.",
                );
                ui.add_space(4.0);

                ui.checkbox(
                    &mut self.cfg.cpu_draw_boost,
                    "CPU Draw-Call Boost (Lower World LOD & Secondary Shadows)",
                );
                setting_desc(
                    ui,
                    pal,
                    "Trims redundant world LOD, grass, particle shadow & water reflection passes to lift CPU-bound raw FPS while keeping sharp textures.",
                );
                ui.add_space(6.0);

                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Far Mip LOD Bias").color(pal.text_muted));
                    egui::ComboBox::from_id_salt("gfx_bias")
                        .width(110.0)
                        .selected_text(format!("{:.2}", self.cfg.mip_lod_bias))
                        .show_ui(ui, |ui| {
                            for b in [0.0_f32, 0.25, 0.5, 0.75, 1.0, 1.5] {
                                if ui.selectable_value(&mut self.cfg.mip_lod_bias, b, format!("{b:.2}")).changed() {
                                    self.cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                    ui.add_space(16.0);
                    ui.label(RichText::new("Levels On Demand").color(pal.text_muted));
                    egui::ComboBox::from_id_salt("gfx_lod_demand")
                        .width(120.0)
                        .selected_text(&self.cfg.levels_on_demand)
                        .show_ui(ui, |ui| {
                            for v in ["0", "auto", "1", "2"] {
                                let mut sel = self.cfg.levels_on_demand.as_str();
                                if ui.selectable_value(&mut sel, v, v).changed() {
                                    self.cfg.levels_on_demand = v.to_owned();
                                    self.cfg.preset = HardwarePreset::Custom;
                                }
                            }
                        });
                });
                setting_desc(
                    ui,
                    pal,
                    "Mip Bias 0.00 keeps distant textures sharpest. Levels On Demand 0 loads full mips eagerly to prevent missing/popping textures.",
                );
            }
        });
    }

    fn draw_performance(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        let busy = self.worker.lock().unwrap_or_else(|e| e.into_inner()).busy;
        let active_vendor = self.cfg.effective_vendor(&self.hw);
        let active_stats = if active_vendor == GpuVendor::Amd {
            self.amd_stats.clone()
        } else {
            self.nvidia_stats.clone()
        };

        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Built-In Shader & Pipeline Compiler");
            helper_text(
                ui,
                pal,
                "Compiles Xbox Series shaders to DXIL and warms D3D12 PSOs upfront. Works with other compatible projects too — MiamiVice runtime is default and most compatible.",
            );
            ui.add_space(6.0);
            let active_target = effective_compiler_target(&self.cfg);
            let active_compiler = effective_compiler_exe(&self.cfg);
            Frame::new()
                .fill(pal.card_alt.gamma_multiply(0.55))
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Project Folder:").size(12.0).color(pal.text_muted));
                        ui.label(
                            RichText::new(active_target.display().to_string())
                                .size(11.5)
                                .strong()
                                .color(pal.text),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !self.cfg.compiler_target_dir.is_empty()
                                && ui.add(soft_btn("Use Active", pal)).clicked()
                            {
                                self.cfg.compiler_target_dir.clear();
                            }
                            if ui
                                .add(soft_btn("Browse Project...", pal))
                                .on_hover_text("Compile shaders for another compatible title/project folder without altering your main Game Path")
                                .clicked()
                                && let Some(dir) = rfd::FileDialog::new()
                                    .set_title("Select Target Project Folder for Shader Compiler")
                                    .pick_folder()
                            {
                                self.cfg.compiler_target_dir = dir.to_string_lossy().into_owned();
                            }
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Compiler Engine:").size(12.0).color(pal.text_muted));
                        let comp_label = if self.cfg.compiler_exe_override.trim().is_empty() {
                            format!("MiamiVice Built-In (Most Compatible · {})", active_compiler.file_name().unwrap_or_default().to_string_lossy())
                        } else {
                            format!("Custom · {}", active_compiler.display())
                        };
                        ui.label(RichText::new(comp_label).size(11.5).color(pal.cyan));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !self.cfg.compiler_exe_override.is_empty()
                                && ui.add(soft_btn("Reset Default", pal)).clicked()
                            {
                                self.cfg.compiler_exe_override.clear();
                            }
                            if ui
                                .add(soft_btn("Custom Engine...", pal))
                                .on_hover_text("Optional custom compiler/victory.exe binary")
                                .clicked()
                                && let Some(f) = rfd::FileDialog::new()
                                    .set_title("Select Compatible Compiler Binary (victory.exe)")
                                    .add_filter("Executable", &["exe"])
                                    .pick_file()
                            {
                                self.cfg.compiler_exe_override = f.to_string_lossy().into_owned();
                            }
                        });
                    });
                });
            ui.add_space(8.0);

            // Live 4-column shader & PSO telemetry strip for active GPU cache
            let driver_status = if active_stats.warmed_psos == 0 {
                ("Not warmed yet".to_owned(), pal.peach)
            } else if active_stats.driver_hashes <= 1 {
                ("Driver synced".to_owned(), pal.cyan)
            } else {
                (format!("{} driver revs", active_stats.driver_hashes), pal.peach)
            };
            ui.columns(4, |cols| {
                stat_tile(
                    &mut cols[0],
                    pal,
                    "Compiled Shaders",
                    &format!("{}", active_stats.shader_files),
                    &format!("{:.0} MB · {} skipped", active_stats.shader_mb, active_stats.failed_shaders),
                    pal.cyan,
                );
                stat_tile(
                    &mut cols[1],
                    pal,
                    "Warmed PSOs",
                    &format!("{}", active_stats.warmed_psos),
                    &format!("Lib {:.0} MB · {} early", active_stats.pso_lib_mb, active_stats.early_psos),
                    pal.pink,
                );
                stat_tile(
                    &mut cols[2],
                    pal,
                    "PSO Health",
                    &format!("{} bad", active_stats.bad_psos),
                    &format!("{} slow · TOC {:.0} MB", active_stats.slow_psos, active_stats.dstorage_toc_mb),
                    if active_stats.bad_psos == 0 { pal.cyan } else { pal.coral },
                );
                stat_tile(
                    &mut cols[3],
                    pal,
                    "Driver Cache",
                    &driver_status.0,
                    &format!("{} route", active_vendor.label()),
                    driver_status.1,
                );
            });

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                let full_btn = egui::Button::new(
                    RichText::new(format!("Compile All + Warm ({})", active_vendor.label()))
                        .size(12.5)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(pal.magenta)
                .stroke(Stroke::new(1.0_f32, pal.cyan))
                .min_size(Vec2::new(190.0, 30.0))
                .corner_radius(CornerRadius::same(6));
                if ui.add_enabled(!busy, full_btn).clicked() {
                    self.start_shader_task("preload", active_vendor);
                }
                if ui
                    .add_enabled(!busy, soft_btn("Compile Shaders Only", pal))
                    .on_hover_text("Translates game shaders into DXIL files without running GPU PSO warmup")
                    .clicked()
                {
                    self.start_shader_task("compile_only", active_vendor);
                }
                if ui
                    .add_enabled(!busy, soft_btn("Warm Active PSOs", pal))
                    .on_hover_text("Warms D3D12 pipelines used during gameplay via victory.exe")
                    .clicked()
                {
                    self.start_shader_task("warm_active", active_vendor);
                }
                if ui
                    .add_enabled(!busy, soft_btn("Warm All PSOs", pal))
                    .on_hover_text("Warms every recorded pipeline in known-pipelines.bin (slower, maximum coverage)")
                    .clicked()
                {
                    self.start_shader_task("warm_all", active_vendor);
                }
            });

            ui.add_space(6.0);
            let (st_busy, st_prog, st_status) = {
                let st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
                (st.busy, st.progress, st.status.clone())
            };
            let show_pct = if st_busy {
                st_prog
            } else {
                self.demo_progress.unwrap_or(1.0)
            };
            let show_msg = if st_busy {
                st_status.as_str()
            } else if self.demo_progress.is_some() {
                "Compiling shaders & warming PSO cache..."
            } else {
                "Shader compiler idle · cache ready"
            };
            let (bar_rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), Sense::hover());
            self.draw_tommy_progress(ui, pal, bar_rect, show_pct, show_msg);
            if st_busy {
                let btn_sz = Vec2::new(26.0, 22.0);
                let cancel_r = Rect::from_min_size(
                    Pos2::new(bar_rect.right() - btn_sz.x, bar_rect.top()),
                    btn_sz,
                );
                let pause_r = Rect::from_min_size(
                    Pos2::new(cancel_r.left() - 6.0 - btn_sz.x, bar_rect.top()),
                    btn_sz,
                );
                let p_resp = ui.allocate_rect(pause_r, Sense::click());
                ui.painter().rect(
                    pause_r,
                    CornerRadius::same(5),
                    if p_resp.hovered() { pal.purple } else { pal.card_alt },
                    Stroke::new(1.0_f32, pal.border),
                    egui::StrokeKind::Inside,
                );
                paint_pause_icon(ui.painter(), pause_r.center(), 5.0, pal.cyan);
                if p_resp
                    .on_hover_text("Pause (progress saved — click Resume on Home to continue)")
                    .clicked()
                {
                    stop_worker_process(&self.worker, true);
                }

                let c_resp = ui.allocate_rect(cancel_r, Sense::click());
                ui.painter().rect(
                    cancel_r,
                    CornerRadius::same(5),
                    if c_resp.hovered() { pal.purple } else { pal.card_alt },
                    Stroke::new(1.0_f32, pal.border),
                    egui::StrokeKind::Inside,
                );
                paint_cancel_icon(ui.painter(), cancel_r.center(), 4.5, pal.coral);
                if c_resp.on_hover_text("Cancel process").clicked() {
                    stop_worker_process(&self.worker, false);
                }
            }
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "NVIDIA & AMD Vendor Caches");
            helper_text(
                ui,
                pal,
                "NVIDIA (Wave32) and AMD (Wave64) caches live side-by-side so switching GPUs never corrupts pipeline hashes.",
            );
            ui.horizontal(|ui| {
                ui.label(RichText::new("Active Cache Route").color(pal.text_muted));
                egui::ComboBox::from_id_salt("perf_route")
                    .width(220.0)
                    .selected_text(self.cfg.vendor_cache_mode.label())
                    .show_ui(ui, |ui| {
                        for m in [VendorCacheMode::AutoDetect, VendorCacheMode::Nvidia, VendorCacheMode::Amd] {
                            ui.selectable_value(&mut self.cfg.vendor_cache_mode, m, m.label());
                        }
                    });
            });
            ui.add_space(8.0);

            ui.columns(2, |cols| {
                vendor_cache_panel(
                    &mut cols[0],
                    pal,
                    "NVIDIA Cache (Wave32)",
                    &self.nvidia_stats,
                    busy,
                    pal.cyan,
                    || {
                        spawn_preload(self.cfg.clone(), self.hw.clone(), GpuVendor::Nvidia, Arc::clone(&self.worker));
                    },
                    || clear_vendor_cache(&Path::new(&self.cfg.cache_root).join("nvidia"), &self.worker),
                );
                vendor_cache_panel(
                    &mut cols[1],
                    pal,
                    "AMD Cache (Wave64)",
                    &self.amd_stats,
                    busy,
                    pal.peach,
                    || {
                        spawn_preload(self.cfg.clone(), self.hw.clone(), GpuVendor::Amd, Arc::clone(&self.worker));
                    },
                    || clear_vendor_cache(&Path::new(&self.cfg.cache_root).join("amd"), &self.worker),
                );
            });
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Storage & Streaming Mode");
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Storage Mode").color(pal.text_muted));
                egui::ComboBox::from_id_salt("perf_storage_mode")
                    .width(235.0)
                    .selected_text(if self.cfg.dstorage_hdd_io {
                        "HDD Mode (Sequential Reader)"
                    } else {
                        "SSD Mode (Multi-Handle I/O)"
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.cfg.dstorage_hdd_io,
                            true,
                            "HDD Mode (Sequential Reader)",
                        );
                        ui.selectable_value(
                            &mut self.cfg.dstorage_hdd_io,
                            false,
                            "SSD Mode (Multi-Handle I/O)",
                        );
                    });
            });
            setting_desc(
                ui,
                pal,
                "HDD Mode serializes disk reads to stop seek thrashing on mechanical drives. Switch to SSD Mode only on NVMe/SATA SSDs.",
            );
            ui.add_space(4.0);
            ui.checkbox(
                &mut self.cfg.preload_before_launch,
                "Verify shader cache automatically before launching",
            );
            setting_desc(
                ui,
                pal,
                "Checks cached shaders before boot so the game avoids compiling new shaders mid-cutscene.",
            );
        });

        ui.add_space(12.0);
        // Collapsible Advanced Performance Settings dropdown right beneath normal settings
        rounded_card(ui, pal, |ui| {
            let hdr_w = ui.available_width();
            let (hdr_rect, hdr_resp) = ui.allocate_exact_size(Vec2::new(hdr_w, 34.0), Sense::click());
            if hdr_resp.hovered() {
                ui.painter().rect_filled(
                    hdr_rect,
                    CornerRadius::same(6),
                    pal.card_alt.gamma_multiply(0.55),
                );
            }
            let cx = hdr_rect.left() + 10.0;
            let cy = hdr_rect.center().y;
            let arrow_st = Stroke::new(1.8_f32, pal.pink);
            if self.perf_advanced_open {
                ui.painter().line_segment([Pos2::new(cx - 4.5, cy - 2.0), Pos2::new(cx, cy + 3.0)], arrow_st);
                ui.painter().line_segment([Pos2::new(cx, cy + 3.0), Pos2::new(cx + 4.5, cy - 2.0)], arrow_st);
            } else {
                ui.painter().line_segment([Pos2::new(cx - 2.0, cy - 4.5), Pos2::new(cx + 3.0, cy)], arrow_st);
                ui.painter().line_segment([Pos2::new(cx + 3.0, cy), Pos2::new(cx - 2.0, cy + 4.5)], arrow_st);
            }
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 24.0, cy - 6.0),
                egui::Align2::LEFT_CENTER,
                "Advanced Performance Settings",
                FontId::proportional(14.5),
                pal.pink,
            );
            ui.painter().text(
                Pos2::new(hdr_rect.left() + 24.0, cy + 9.5),
                egui::Align2::LEFT_CENTER,
                "Pipeline cache, texture catch-up, DirectStorage staging, stage budget, and PSO workers",
                FontId::proportional(11.0),
                pal.text_muted.gamma_multiply(0.80),
            );
            if hdr_resp.clicked() {
                self.perf_advanced_open = !self.perf_advanced_open;
            }

            if self.perf_advanced_open {
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                ui.checkbox(&mut self.cfg.pipeline_binary_cache, "Pipeline Binary Library (Instant Warm Reuse)");
                setting_desc(
                    ui,
                    pal,
                    "Loads pre-compiled D3D12 PSO binaries from disk to slash boot and loading screen time.",
                );
                ui.checkbox(&mut self.cfg.texture_catchup, "Bounded Texture Catch-Up (200 ms Cap)");
                setting_desc(
                    ui,
                    pal,
                    "Lets cutscene texture bursts catch up quickly without freezing the frame loop.",
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("DirectStorage Staging").color(pal.text_muted));
                    egui::ComboBox::from_id_salt("perf_staging")
                        .width(105.0)
                        .selected_text(format!("{} MB", self.cfg.dstorage_staging_mb))
                        .show_ui(ui, |ui| {
                            for mb in [64, 128, 256, 512] {
                                ui.selectable_value(&mut self.cfg.dstorage_staging_mb, mb, format!("{mb} MB"));
                            }
                        });
                    ui.add_space(10.0);
                    ui.label(RichText::new("Stage Budget").color(pal.text_muted));
                    egui::ComboBox::from_id_salt("perf_stage_ms")
                        .width(85.0)
                        .selected_text(format!("{} ms", self.cfg.texture_stage_ms))
                        .show_ui(ui, |ui| {
                            for ms in [16, 32, 48, 64, 96, 128] {
                                ui.selectable_value(&mut self.cfg.texture_stage_ms, ms, format!("{ms} ms"));
                            }
                        });
                    ui.add_space(10.0);
                    ui.label(RichText::new("PSO Workers").color(pal.text_muted));
                    egui::ComboBox::from_id_salt("perf_workers")
                        .width(100.0)
                        .selected_text(format!("{} threads", self.cfg.pipeline_workers))
                        .show_ui(ui, |ui| {
                            for w in [2, 4, 6, 8] {
                                ui.selectable_value(&mut self.cfg.pipeline_workers, w, format!("{w} threads"));
                            }
                        });
                });
                setting_desc(
                    ui,
                    pal,
                    "Staging sets DirectStorage RAM buffer size, Stage Budget controls per-frame texture upload ms, and PSO Workers sets background shader threads.",
                );
            }
        });
    }

    fn draw_game(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        rounded_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Game & Runtime Paths").size(14.5).strong().color(pal.pink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let pick_dir = egui::Button::new(
                        RichText::new("Select Game Folder (Auto-Detect)")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(pal.magenta)
                    .stroke(Stroke::new(1.0_f32, pal.cyan))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(204.0, 26.0));
                    if ui.add(pick_dir).clicked()
                        && let Some(dir) = rfd::FileDialog::new()
                            .set_title("Select Game Folder")
                            .pick_folder()
                    {
                        if let Some(found) = locate_game_exe_in_dir(&dir) {
                            self.cfg.game_exe = found.to_string_lossy().into_owned();
                            self.refresh_game_validation();
                            self.set_toast(format!(
                                "Found game_scarlett_master.exe ({} .rpf archives)",
                                self.game_val.rpf_count
                            ));
                        } else {
                            self.cfg.game_exe = dir
                                .join("game_scarlett_master.exe")
                                .to_string_lossy()
                                .into_owned();
                            self.refresh_game_validation();
                            self.set_toast("Folder set, but game_scarlett_master.exe was not found inside.");
                        }
                    }
                });
            });
            ui.add_space(6.0);

            if path_picker_row(
                ui,
                pal,
                "Title Executable",
                &mut self.cfg.game_exe,
                true,
                "Choose game_scarlett_master.exe",
            ) {
                self.refresh_game_validation();
            }
            path_picker_row(
                ui,
                pal,
                "Runtime Folder",
                &mut self.cfg.runtime_dir,
                false,
                "Choose MiamiVice runtime folder",
            );
            path_picker_row(
                ui,
                pal,
                "Cache Root",
                &mut self.cfg.cache_root,
                false,
                "Choose shader/texture cache folder",
            );
            if path_picker_row(
                ui,
                pal,
                "Save Data Folder",
                &mut self.cfg.data_root,
                false,
                "Choose save data folder",
            ) {
                self.refresh_saves();
            }

            // Free disk space indicators across Game, Cache, and Save volumes
            ui.horizontal_wrapped(|ui| {
                let space_badge = |ui: &mut egui::Ui, label: &str, path: &str, warn_gb: f64| {
                    if let Some((free, total)) = drive_space_gb(path) {
                        let col = if free < warn_gb { pal.coral } else { pal.text_muted };
                        ui.label(
                            RichText::new(format!("{label}: {free:.1} GB free / {total:.0} GB"))
                                .size(11.5)
                                .color(col),
                        );
                        ui.label(RichText::new("·").size(11.5).color(pal.border));
                    }
                };
                space_badge(ui, "Game Drive", &self.cfg.game_exe, 2.0);
                space_badge(ui, "Cache Drive", &self.cfg.cache_root, 5.0);
                if let Some((free, total)) = drive_space_gb(&self.cfg.data_root) {
                    let col = if free < 1.0 { pal.coral } else { pal.text_muted };
                    ui.label(
                        RichText::new(format!("Saves Drive: {free:.1} GB free / {total:.0} GB"))
                            .size(11.5)
                            .color(col),
                    );
                }
            });
            setting_desc(
                ui,
                pal,
                "Select the game folder to auto-locate game_scarlett_master.exe; keep Cache Root on your fastest SSD.",
            );
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            let tier = self.hw.matched_spec_tier();
            let tier_col = match tier {
                SpecTier::Rec1080p60 => pal.cyan,
                SpecTier::High1080p30 | SpecTier::Mid720p60 => pal.pink,
                SpecTier::Min720p30 => pal.peach,
                SpecTier::BelowMinimum => pal.coral,
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new("Hardware Preflight & Spec Tier").size(14.5).strong().color(pal.pink));
                ui.add_space(8.0);
                Frame::new()
                    .fill(tier_col.gamma_multiply(0.18))
                    .stroke(Stroke::new(1.0_f32, tier_col.gamma_multiply(0.7)))
                    .corner_radius(CornerRadius::same(5))
                    .inner_margin(Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(RichText::new(tier.label()).size(11.5).strong().color(tier_col));
                    });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let opt = egui::Button::new(
                        RichText::new("Auto-Optimize")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(pal.magenta)
                    .stroke(Stroke::new(1.0_f32, pal.cyan))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(112.0, 26.0));
                    if ui.add(opt).clicked() {
                        let msg = self.cfg.apply_auto_optimize(&self.hw);
                        self.set_toast(msg);
                    }
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new(tier.summary()).size(12.0).color(pal.text_muted));
            ui.add_space(8.0);

            let vram_gb = (self.hw.vram_mb as f64 / 1024.0).round() as u64;
            let ram_gb = (self.hw.total_ram_mb as f64 / 1024.0).round() as u64;
            let victory_ok = crate::runner::victory_exe_path(&self.cfg).is_file();

            ui.columns(3, |cols| {
                preflight_pill(
                    &mut cols[0],
                    pal,
                    "CPU & AVX2",
                    &format!("{} threads · AVX2 {}", self.hw.logical_cpus, if self.hw.avx2_supported { "OK" } else { "MISSING" }),
                    self.hw.avx2_supported && self.hw.logical_cpus >= 6,
                );
                preflight_pill(
                    &mut cols[1],
                    pal,
                    "GPU & VRAM",
                    &format!("{} ({} GB)", self.hw.gpu_name, vram_gb),
                    self.hw.vram_mb >= 7_200,
                );
                preflight_pill(
                    &mut cols[2],
                    pal,
                    "System RAM",
                    &format!("{ram_gb} GB {}", if ram_gb >= 32 { "(Rec)" } else if ram_gb >= 16 { "(Min)" } else { "(Low)" }),
                    self.hw.total_ram_mb >= 14_000,
                );
            });
            ui.add_space(6.0);
            ui.columns(3, |cols| {
                preflight_pill(
                    &mut cols[0],
                    pal,
                    "Game Storage",
                    &format!("{}{}", self.hw.game_drive_label, if self.hw.game_is_hdd { " (SSD rec)" } else { "" }),
                    !self.hw.game_is_hdd,
                );
                let game_files_txt = if self.game_val.exe_found {
                    format!("Valid · {} .rpf packs", self.game_val.rpf_count)
                } else {
                    "game_scarlett_master.exe missing".into()
                };
                preflight_pill(
                    &mut cols[1],
                    pal,
                    "Game Files",
                    &game_files_txt,
                    self.game_val.exe_found && self.game_val.shaders_rpf_found,
                );
                preflight_pill(
                    &mut cols[2],
                    pal,
                    "Runtime Binary",
                    if victory_ok { "victory.exe ready" } else { "victory.exe missing" },
                    victory_ok,
                );
            });
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Upscaler SDKs & Shortcuts");
            let sl_ok = Path::new(&self.cfg.runtime_dir)
                .join(r"nvidia-sdk\Streamline\bin\x64\sl.interposer.dll")
                .is_file();
            let fx_bin = Path::new(&self.cfg.runtime_dir).join(r"amd-sdk\FidelityFX\bin");
            let fsr_ok = fx_bin.join("amd_fidelityfx_framegeneration_dx12.dll").is_file()
                || fx_bin.join("amd_fidelityfx_upscaler_dx12.dll").is_file();
            let busy = self.worker.lock().unwrap_or_else(|e| e.into_inner()).busy;

            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if sl_ok {
                        "NVIDIA Streamline DLSS: Ready"
                    } else {
                        "NVIDIA Streamline DLSS: Missing"
                    })
                    .color(if sl_ok { pal.cyan } else { pal.peach }),
                );
                ui.add_space(14.0);
                if ui
                    .add_enabled(!busy, soft_btn("Fetch NVIDIA DLSS SDK", pal))
                    .on_disabled_hover_text("Disabled while the game or a background task is running.")
                    .clicked()
                {
                    spawn_sdk_fetch(self.cfg.runtime_dir.clone(), true, Arc::clone(&self.worker));
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(if fsr_ok {
                        "AMD FidelityFX FSR 3: Ready"
                    } else {
                        "AMD FidelityFX FSR 3: Not Installed"
                    })
                    .color(if fsr_ok { pal.cyan } else { pal.text_muted }),
                );
                ui.add_space(14.0);
                if ui
                    .add_enabled(!busy, soft_btn("Fetch AMD FSR 3 SDK", pal))
                    .on_disabled_hover_text("Disabled while the game or a background task is running.")
                    .clicked()
                {
                    spawn_sdk_fetch(self.cfg.runtime_dir.clone(), false, Arc::clone(&self.worker));
                }
            });
            if busy {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("SDK downloads are disabled while the game or a background task is running.")
                        .size(11.0)
                        .color(pal.peach),
                );
            }
            ui.add_space(8.0);
            let shortcut_res = self
                .worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .shortcut_result
                .clone();
            ui.horizontal_wrapped(|ui| {
                if ui.add(soft_btn("Open Save Data Folder", pal)).clicked() {
                    open_folder(Path::new(&self.cfg.data_root));
                }
                if ui.add(soft_btn("Create Desktop Shortcut", pal)).clicked() {
                    self.set_toast("Creating Desktop shortcut...");
                    spawn_desktop_shortcut(
                        self.cfg.clone(),
                        Arc::clone(&self.worker),
                        ui.ctx().clone(),
                    );
                }
                if let Some(res) = &shortcut_res {
                    match res {
                        Ok(_) => {
                            ui.label(RichText::new("Saved to Desktop").size(12.0).color(pal.cyan));
                        }
                        Err(err) => {
                            ui.label(RichText::new(format!("Failed: {err}")).size(11.5).color(pal.coral));
                        }
                    }
                }
            });
            setting_desc(
                ui,
                pal,
                "Downloads official NVIDIA DLSS or AMD FSR 3 DLLs into the runtime folder, or places a MiamiVice shortcut on your Desktop.",
            );
        });
    }

    fn draw_controls(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Input Mode & Sensitivity");
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Input Priority").color(pal.text_muted));
                egui::ComboBox::from_id_salt("ctrl_mode")
                    .width(240.0)
                    .selected_text(self.cfg.controls_mode.label())
                    .show_ui(ui, |ui| {
                        for c in [ControlsMode::Auto, ControlsMode::KeyboardMouse, ControlsMode::GamepadOnly] {
                            ui.selectable_value(&mut self.cfg.controls_mode, c, c.label());
                        }
                    });
            });
            setting_desc(
                ui,
                pal,
                "Supports simultaneous Controller + Keyboard/Mouse ('Both') or isolated Keyboard & Mouse / Controller modes.",
            );
            if self.cfg.controls_mode == ControlsMode::KeyboardMouse {
                ui.checkbox(
                    &mut self.cfg.use_both_inputs,
                    "Use Both (Keep Controller & Keyboard/Mouse active together)",
                );
            }
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Mouse Sensitivity").color(pal.text_muted));
                ui.add(egui::Slider::new(&mut self.cfg.mouse_sensitivity, 0.25..=3.0).step_by(0.05));
            });
            setting_desc(ui, pal, "Scales camera turn speed when aiming or looking with a mouse.");
            ui.checkbox(&mut self.cfg.invert_y, "Invert Y-Axis");
            ui.checkbox(
                &mut self.cfg.keybinds.scroll_weapons,
                "Mouse Wheel Cycles Weapons / Items",
            );
            ui.checkbox(
                &mut self.cfg.keybinds.drive_ws_triggers,
                "Map W / S directly to Vehicle Throttle & Brake Triggers",
            );
            ui.checkbox(&mut self.cfg.gamepad_vibration, "Gamepad Vibration");
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Stick Deadzone").color(pal.text_muted));
                ui.add(egui::Slider::new(&mut self.cfg.gamepad_deadzone, 0.02..=0.25).step_by(0.01));
            });
            setting_desc(
                ui,
                pal,
                "Ignores tiny thumbstick drift near center; increase slightly if your controller drifts.",
            );
        });

        let kbm_active = self.cfg.controls_mode == ControlsMode::Auto
            || self.cfg.controls_mode == ControlsMode::KeyboardMouse
            || self.cfg.use_both_inputs;
        if kbm_active {
            ui.add_space(12.0);
            rounded_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Keyboard & Mouse Keybinds")
                            .size(14.5)
                            .strong()
                            .color(pal.pink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(soft_btn("Reset to Default", pal)).clicked() {
                            self.cfg.keybinds = KeybindConfig::gta_v_defaults();
                            self.cfg.write_keybinds_file();
                            self.set_toast("Reset keybinds to default.");
                        }
                    });
                });
                setting_desc(
                    ui,
                    pal,
                    "Accepts single keys (W, E, F, R, Q, V), modifiers (Shift, Ctrl, Alt, Space, Tab, Enter, Esc, Back), or mouse buttons (LMB, RMB, MMB). Synced to victory-keybinds.cfg on Launch.",
                );
                ui.add_space(6.0);
                let kb = &mut self.cfg.keybinds;
                ui.columns(2, |cols| {
                    Frame::new()
                        .fill(pal.card_alt.gamma_multiply(0.55))
                        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(10))
                        .show(&mut cols[0], |ui| {
                            ui.label(RichText::new("Movement & Combat").size(12.5).strong().color(pal.cyan));
                            ui.add_space(4.0);
                            egui::Grid::new("kb_left").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                                ui.label("Move Forward"); ui.add(egui::TextEdit::singleline(&mut kb.move_forward).desired_width(110.0)); ui.end_row();
                                ui.label("Move Backward"); ui.add(egui::TextEdit::singleline(&mut kb.move_back).desired_width(110.0)); ui.end_row();
                                ui.label("Strafe Left"); ui.add(egui::TextEdit::singleline(&mut kb.move_left).desired_width(110.0)); ui.end_row();
                                ui.label("Strafe Right"); ui.add(egui::TextEdit::singleline(&mut kb.move_right).desired_width(110.0)); ui.end_row();
                                ui.label("Sprint / Confirm (A)"); ui.add(egui::TextEdit::singleline(&mut kb.sprint_confirm).desired_width(110.0)); ui.end_row();
                                ui.label("Jump / Handbrake (X)"); ui.add(egui::TextEdit::singleline(&mut kb.jump_handbrake).desired_width(110.0)); ui.end_row();
                                ui.label("Fire / Throttle (RT)"); ui.add(egui::TextEdit::singleline(&mut kb.shoot_accel).desired_width(110.0)); ui.end_row();
                                ui.label("Aim / Brake (LT)"); ui.add(egui::TextEdit::singleline(&mut kb.aim_brake).desired_width(110.0)); ui.end_row();
                                ui.label("Reload / Cancel (B)"); ui.add(egui::TextEdit::singleline(&mut kb.reload_cancel).desired_width(110.0)); ui.end_row();
                                ui.label("Take Cover (RB)"); ui.add(egui::TextEdit::singleline(&mut kb.cover).desired_width(110.0)); ui.end_row();
                            });
                        });
                    Frame::new()
                        .fill(pal.card_alt.gamma_multiply(0.55))
                        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(10))
                        .show(&mut cols[1], |ui| {
                            ui.label(RichText::new("Vehicle, Camera & Menu").size(12.5).strong().color(pal.peach));
                            ui.add_space(4.0);
                            egui::Grid::new("kb_right").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                                ui.label("Enter / Exit Vehicle (Y)"); ui.add(egui::TextEdit::singleline(&mut kb.enter_vehicle).desired_width(110.0)); ui.end_row();
                                ui.label("Weapon Wheel (LB)"); ui.add(egui::TextEdit::singleline(&mut kb.weapon_wheel).desired_width(110.0)); ui.end_row();
                                ui.label("Crouch / Stealth (LS)"); ui.add(egui::TextEdit::singleline(&mut kb.crouch_stealth).desired_width(110.0)); ui.end_row();
                                ui.label("Special Ability (LS Alt)"); ui.add(egui::TextEdit::singleline(&mut kb.special_ability).desired_width(110.0)); ui.end_row();
                                ui.label("Look Behind (RS)"); ui.add(egui::TextEdit::singleline(&mut kb.look_behind).desired_width(110.0)); ui.end_row();
                                ui.label("Change Camera (View)"); ui.add(egui::TextEdit::singleline(&mut kb.camera).desired_width(110.0)); ui.end_row();
                                ui.label("Pause Menu (Menu)"); ui.add(egui::TextEdit::singleline(&mut kb.pause).desired_width(110.0)); ui.end_row();
                                ui.label("Phone / Up (DPad-Up)"); ui.add(egui::TextEdit::singleline(&mut kb.dpad_up).desired_width(110.0)); ui.end_row();
                                ui.label("Radio / Left (DPad-L)"); ui.add(egui::TextEdit::singleline(&mut kb.dpad_left).desired_width(110.0)); ui.end_row();
                                ui.label("Interact / Horn (DPad-R)"); ui.add(egui::TextEdit::singleline(&mut kb.dpad_right).desired_width(110.0)); ui.end_row();
                            });
                        });
                });
            });
        }

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "In-Game Hotkeys");
            ui.label(RichText::new("F1            Open / Close MiamiVice In-Game Overlay (Syncs back to launcher)").color(pal.text));
            ui.label(RichText::new("F3            Toggle Performance & Memory Stats Panel").color(pal.text));
            ui.label(RichText::new("Alt + Enter   Safe Borderless Fullscreen Toggle (No DXGI Freeze)").color(pal.text));
            ui.label(RichText::new("F11           Alternate Fullscreen Toggle").color(pal.text));
        });
    }

    fn draw_saves(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        self.poll_save_job();
        if let Some(sel_idx) = self.selected_save_idx
            && let Some(slot) = self.save_inv.slots.get(sel_idx)
            && self.save_draft.loaded_for_dir.as_ref() != Some(&slot.container_dir)
            && !self.save_draft.loading
        {
            self.start_inspect_selected_save(ui.ctx());
        }
        // Card 1: Detected Save Slots with Mission Name & Progress % Bar
        rounded_card(ui, pal, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Detected Save Files").size(14.5).strong().color(pal.pink));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(soft_btn("Open Saves Folder", pal)).clicked() {
                        let target = self
                            .save_inv
                            .active_saves_dir
                            .as_deref()
                            .unwrap_or_else(|| Path::new(&self.cfg.data_root));
                        open_folder(target);
                    }
                    let bkp_btn = egui::Button::new(
                        RichText::new("Backup All Saves")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(pal.magenta)
                    .stroke(Stroke::new(1.0_f32, pal.cyan))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(Vec2::new(124.0, 28.0));
                    if ui.add_enabled(self.save_inv.active_saves_dir.is_some(), bkp_btn).clicked() {
                        match backup_all_saves(&self.save_inv) {
                            Ok(dest) => {
                                self.refresh_saves();
                                self.set_toast(format!(
                                    "Backed up all saves to {}",
                                    dest.file_name().unwrap_or_default().to_string_lossy()
                                ));
                            }
                            Err(e) => self.set_toast(e),
                        }
                    }
                    if ui.add(soft_btn("Refresh", pal)).clicked() {
                        self.refresh_saves();
                        self.set_toast(format!(
                            "Scanned {} save slot(s) and {} backup(s).",
                            self.save_inv.slots.len(),
                            self.save_inv.backups.len()
                        ));
                    }
                });
            });
            ui.add_space(4.0);
            if let Some(dir) = &self.save_inv.active_saves_dir {
                helper_text(
                    ui,
                    pal,
                    &format!(
                        "Source: {}  ·  {} story save(s), {} profile container(s). Click a save below to open its editor & options.",
                        dir.display(),
                        self.save_inv.slots.len(),
                        self.save_inv.profile_containers
                    ),
                );
            } else {
                helper_text(
                    ui,
                    pal,
                    &format!(
                        "No save containers found in {}. Launch the game once or point Save Data Folder in Game & Paths.",
                        self.cfg.data_root
                    ),
                );
            }

            ui.add_space(6.0);
            if self.save_inv.slots.is_empty() {
                Frame::new()
                    .fill(pal.card_alt.gamma_multiply(0.5))
                    .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("No story save files detected yet.")
                                .size(13.0)
                                .color(pal.text_muted),
                        );
                    });
            } else {
                let mut clicked_idx = None;
                for (idx, slot) in self.save_inv.slots.iter().enumerate() {
                    let selected = self.selected_save_idx == Some(idx);
                    let row_w = ui.available_width();
                    let row_h = 68.0;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), Sense::click());
                    let bg = if selected {
                        pal.pink_deep.gamma_multiply(if pal.dark { 0.32 } else { 0.16 })
                    } else if resp.hovered() {
                        pal.card_alt.gamma_multiply(0.95)
                    } else {
                        pal.card_alt.gamma_multiply(0.65)
                    };
                    let stroke = if selected {
                        Stroke::new(1.6_f32, pal.pink)
                    } else if resp.hovered() {
                        Stroke::new(1.1_f32, pal.border)
                    } else {
                        Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5))
                    };
                    ui.painter().rect(
                        rect,
                        CornerRadius::same(7),
                        bg,
                        stroke,
                        egui::StrokeKind::Inside,
                    );

                    // Left: Mission Name + Slot Metadata
                    let left_x = rect.left() + 14.0;
                    let top_y = rect.top() + 14.0;
                    ui.painter().text(
                        Pos2::new(left_x, top_y),
                        egui::Align2::LEFT_TOP,
                        &slot.mission_name,
                        FontId::proportional(14.5),
                        pal.text,
                    );

                    // Type badge (AUTOSAVE / MANUAL)
                    let badge_txt = if slot.is_autosave { "AUTOSAVE" } else { "MANUAL" };
                    let badge_col = if slot.is_autosave { pal.peach } else { pal.cyan };
                    let badge_rect = Rect::from_min_size(
                        Pos2::new(rect.right() - 92.0, rect.top() + 12.0),
                        Vec2::new(78.0, 20.0),
                    );
                    ui.painter().rect(
                        badge_rect,
                        CornerRadius::same(4),
                        badge_col.gamma_multiply(0.18),
                        Stroke::new(1.0_f32, badge_col.gamma_multiply(0.65)),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        badge_txt,
                        FontId::proportional(10.5),
                        badge_col,
                    );

                    // Subtitle line: slot id, version, size, date
                    ui.painter().text(
                        Pos2::new(left_x, rect.top() + 34.0),
                        egui::Align2::LEFT_TOP,
                        format!(
                            "{}  ·  v{}  ·  {:.0} KB ({:.0} KB raw)  ·  {}",
                            slot.slot_id,
                            slot.version_num,
                            slot.size_kb(),
                            slot.uncompressed_kb(),
                            slot.display_date()
                        ),
                        FontId::proportional(11.0),
                        pal.text_muted,
                    );

                    // Progress bar at bottom of slot card
                    let bar_y = rect.bottom() - 12.0;
                    let bar_w = (rect.width() - 96.0).max(120.0);
                    let track = Rect::from_min_size(Pos2::new(left_x, bar_y), Vec2::new(bar_w, 6.0));
                    ui.painter().rect_filled(
                        track,
                        CornerRadius::same(3),
                        if pal.dark {
                            Color32::from_rgb(24, 11, 44)
                        } else {
                            Color32::from_rgb(236, 208, 200)
                        },
                    );
                    let frac = (slot.progress_pct / 100.0).clamp(0.0, 1.0);
                    let fill_w = (bar_w * frac).max(if slot.progress_pct > 0.0 { 6.0 } else { 0.0 });
                    if fill_w > 0.0 {
                        ui.painter().rect_filled(
                            Rect::from_min_size(track.min, Vec2::new(fill_w, 6.0)),
                            CornerRadius::same(3),
                            pal.pink,
                        );
                    }
                    ui.painter().text(
                        Pos2::new(rect.right() - 14.0, bar_y + 3.0),
                        egui::Align2::RIGHT_CENTER,
                        format!("{:.2}%", slot.progress_pct),
                        FontId::proportional(11.5),
                        if selected { pal.pink } else { pal.peach },
                    );

                    if resp.clicked() {
                        clicked_idx = Some(idx);
                    }
                    ui.add_space(6.0);
                }
                if let Some(i) = clicked_idx {
                    self.selected_save_idx = Some(i);
                }
            }
        });

        // Card 2: Selected Save Editor & Manipulation Options (shown when a save is selected!)
        if let Some(sel_idx) = self.selected_save_idx
            && let Some(slot) = self.save_inv.slots.get(sel_idx).cloned()
        {
            ui.add_space(12.0);
            rounded_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Save Editor · {} ({:.2}%)", slot.mission_name, slot.progress_pct))
                            .size(14.5)
                            .strong()
                            .color(pal.pink),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let del_btn = egui::Button::new(
                            RichText::new("Archive & Remove").size(11.5).color(pal.coral),
                        )
                        .fill(pal.card_alt)
                        .stroke(Stroke::new(1.0_f32, pal.coral.gamma_multiply(0.65)))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(118.0, 26.0));
                        if ui
                            .add(del_btn)
                            .on_hover_text("Moves this slot safely into slot_backups/ before removing it from active saves")
                            .clicked()
                        {
                            match archive_and_delete_slot(&self.save_inv, &slot) {
                                Ok(arch) => {
                                    self.refresh_saves();
                                    self.set_toast(format!(
                                        "Archived {} to {}",
                                        slot.slot_id,
                                        arch.file_name().unwrap_or_default().to_string_lossy()
                                    ));
                                }
                                Err(e) => self.set_toast(e),
                            }
                        }
                        if ui.add(soft_btn("Open Slot Folder", pal)).clicked() {
                            open_folder(&slot.container_dir);
                        }
                        if ui.add(soft_btn("Backup Slot", pal)).clicked() {
                            match backup_single_slot(&self.save_inv, &slot) {
                                Ok(dest) => self.set_toast(format!(
                                    "Saved slot snapshot to {}",
                                    dest.file_name().unwrap_or_default().to_string_lossy()
                                )),
                                Err(e) => self.set_toast(e),
                            }
                        }
                    });
                });
                ui.add_space(6.0);

                // Integrity & Decryption Status Strip
                Frame::new()
                    .fill(
                        if self.save_draft.error_message.is_some() {
                            pal.coral
                        } else {
                            pal.cyan
                        }
                        .gamma_multiply(if pal.dark { 0.12 } else { 0.14 }),
                    )
                    .stroke(Stroke::new(
                        1.0_f32,
                        if self.save_draft.error_message.is_some() {
                            pal.coral
                        } else {
                            pal.cyan
                        }
                        .gamma_multiply(0.60),
                    ))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let title_txt = if self.save_draft.loading {
                                "Working on ASAV / JSAV save payload...".to_owned()
                            } else if let Some(ref err) = self.save_draft.error_message {
                                format!("Save Inspection Warning: {err}")
                            } else if self.save_draft.stats_loaded {
                                format!(
                                    "Live JSAV Editor Ready · MAC {} · JOAAT {} · Pos ({:.1}, {:.1}, {:.1})",
                                    if self.save_draft.mac_valid { "OK" } else { "WARN" },
                                    if self.save_draft.header_joaat_valid { "OK" } else { "WARN" },
                                    self.save_draft.pos_x,
                                    self.save_draft.pos_y,
                                    self.save_draft.pos_z,
                                )
                            } else {
                                self.save_draft.status_message.clone()
                            };
                            ui.label(RichText::new(title_txt).size(12.0).strong().color(pal.text));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(!self.save_draft.loading, soft_btn("Reload Save Values", pal))
                                    .clicked()
                                {
                                    self.save_draft.loaded_for_dir = None;
                                    self.start_inspect_selected_save(ui.ctx());
                                }
                            });
                        });
                    });
                ui.add_space(8.0);

                // Real Decrypted JSAV Editable Fields (populated live from the selected save file)
                let busy_save = self.save_draft.loading;
                ui.add_enabled_ui(!busy_save, |ui| {
                    ui.columns(2, |cols| {
                        // Left Column: Bank Balances, Relationship & Criminal Status
                        Frame::new()
                            .fill(pal.card_alt.gamma_multiply(0.65))
                            .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::same(12))
                            .show(&mut cols[0], |ui| {
                                ui.label(RichText::new("Finances, Bond & Reputation").size(13.0).strong().color(pal.cyan));
                                ui.add_space(6.0);
                                egui::Grid::new("save_edit_cash")
                                    .num_columns(2)
                                    .spacing([12.0, 8.0])
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Account #1 Cash ($)").color(pal.text_muted));
                                        ui.add(
                                            egui::DragValue::new(&mut self.save_draft.account0_dollars)
                                                .range(0.0..=999_999_999.0)
                                                .speed(250.0)
                                                .max_decimals(2)
                                                .prefix("$"),
                                        );
                                        ui.end_row();

                                        ui.label(RichText::new("Account #2 Cash ($)").color(pal.text_muted));
                                        ui.add(
                                            egui::DragValue::new(&mut self.save_draft.account1_dollars)
                                                .range(0.0..=999_999_999.0)
                                                .speed(250.0)
                                                .max_decimals(2)
                                                .prefix("$"),
                                        );
                                        ui.end_row();
                                    });
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add(soft_btn("+$100K Both", pal)).clicked() {
                                        self.save_draft.account0_dollars = (self.save_draft.account0_dollars + 100_000.0).min(999_999_999.0);
                                        self.save_draft.account1_dollars = (self.save_draft.account1_dollars + 100_000.0).min(999_999_999.0);
                                    }
                                    if ui.add(soft_btn("Max Cash ($10M)", pal)).clicked() {
                                        self.save_draft.account0_dollars = 10_000_000.0;
                                        self.save_draft.account1_dollars = 10_000_000.0;
                                    }
                                });

                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(6.0);

                                egui::Grid::new("save_edit_rel")
                                    .num_columns(2)
                                    .spacing([12.0, 8.0])
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Relationship Stat").color(pal.text_muted));
                                        ui.add(egui::Slider::new(&mut self.save_draft.relationship_raw, -100..=100));
                                        ui.end_row();
                                    });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("Rel. Preset:").size(11.5).color(pal.text_muted));
                                    for rp in RelationshipPreset::ALL {
                                        if ui.add(soft_btn(rp.label(), pal)).clicked() {
                                            self.save_draft.relationship_raw = rp.value();
                                        }
                                    }
                                });

                                ui.add_space(8.0);
                                ui.separator();
                                ui.add_space(6.0);

                                egui::Grid::new("save_edit_crim")
                                    .num_columns(2)
                                    .spacing([12.0, 8.0])
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Criminal Status").color(pal.text_muted));
                                        ui.add(egui::DragValue::new(&mut self.save_draft.criminal_status_raw).range(0..=999_999));
                                        ui.end_row();

                                        ui.label(RichText::new("Criminal Tier / Flags").color(pal.text_muted));
                                        ui.horizontal(|ui| {
                                            ui.add(egui::DragValue::new(&mut self.save_draft.criminal_tier_raw).range(0..=1000).prefix("Tier: "));
                                            ui.add(egui::DragValue::new(&mut self.save_draft.status_flags_raw).range(0..=99999).prefix("Flags: "));
                                        });
                                        ui.end_row();
                                    });
                                ui.add_space(4.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(RichText::new("Criminal Preset:").size(11.5).color(pal.text_muted));
                                    for cp in CriminalPreset::ALL {
                                        if ui.add(soft_btn(cp.label(), pal)).clicked() {
                                            self.save_draft.criminal_status_raw = cp.value();
                                        }
                                    }
                                });
                            });

                        // Right Column: Characters, Health, Clock & Unlocks
                        Frame::new()
                            .fill(pal.card_alt.gamma_multiply(0.65))
                            .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.55)))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::same(12))
                            .show(&mut cols[1], |ui| {
                                ui.label(RichText::new("Characters, World Clock & Outfits").size(13.0).strong().color(pal.peach));
                                ui.add_space(6.0);
                                egui::Grid::new("save_edit_right")
                                    .num_columns(2)
                                    .spacing([12.0, 8.0])
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("Player Health").color(pal.text_muted));
                                        ui.add(egui::Slider::new(&mut self.save_draft.health, 1.0..=500.0).max_decimals(1));
                                        ui.end_row();

                                        ui.label(RichText::new("Lucia Meter").color(pal.text_muted));
                                        ui.add(egui::Slider::new(&mut self.save_draft.lucia_meter, -100.0..=100.0).max_decimals(1));
                                        ui.end_row();

                                        ui.label(RichText::new("Jason Meter").color(pal.text_muted));
                                        ui.add(egui::Slider::new(&mut self.save_draft.jason_meter, -100.0..=100.0).max_decimals(1));
                                        ui.end_row();

                                        ui.label(RichText::new("In-Game Clock").color(pal.text_muted));
                                        ui.horizontal(|ui| {
                                            ui.add(egui::DragValue::new(&mut self.save_draft.clock_hour).range(0..=23).suffix("h"));
                                            ui.add(egui::DragValue::new(&mut self.save_draft.clock_min).range(0..=59).suffix("m"));
                                            ui.add(egui::DragValue::new(&mut self.save_draft.clock_day).range(0..=9999).prefix("Day "));
                                        });
                                        ui.end_row();
                                    });
                                ui.add_space(6.0);
                                ui.checkbox(
                                    &mut self.save_draft.unlock_outfits,
                                    format!(
                                        "Unlock Secret Outfits & Special Wardrobes ({}/{} unlocked)",
                                        self.save_draft.outfits_unlocked, self.save_draft.outfits_total
                                    ),
                                );
                                ui.checkbox(
                                    &mut self.save_draft.max_lucia_jason_attrs,
                                    "Max All Lucia & Jason Character Attributes (37 Skills)",
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    if ui.add(soft_btn("Unlock & Max All", pal)).clicked() {
                                        self.save_draft.unlock_outfits = true;
                                        self.save_draft.max_lucia_jason_attrs = true;
                                        self.save_draft.health = 200.0;
                                        self.save_draft.relationship_raw = 100;
                                        self.save_draft.lucia_meter = 100.0;
                                        self.save_draft.jason_meter = 100.0;
                                    }
                                    if ui.add(soft_btn("Revert to Save", pal)).clicked() {
                                        self.save_draft.loaded_for_dir = None;
                                        self.start_inspect_selected_save(ui.ctx());
                                    }
                                });
                            });
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let can_apply = self.save_draft.stats_loaded && !self.save_draft.loading;
                            let apply_btn = egui::Button::new(
                                RichText::new(if self.save_draft.loading {
                                    "Applying Changes..."
                                } else {
                                    "Apply Changes to Save"
                                })
                                .size(12.5)
                                .strong()
                                .color(if can_apply { Color32::WHITE } else { pal.text_muted }),
                            )
                            .fill(if can_apply { pal.magenta } else { pal.card_alt })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if can_apply { pal.cyan } else { pal.border.gamma_multiply(0.5) },
                            ))
                            .corner_radius(CornerRadius::same(6))
                            .min_size(Vec2::new(190.0, 30.0));
                            if ui.add_enabled(can_apply, apply_btn).clicked() {
                                self.start_apply_selected_save(ui.ctx());
                            }
                            ui.add_space(12.0);
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new("Saving automatically backs up this slot into slot_backups/ before re-compressing, re-signing MAC & JOAAT, and updating blob 1.")
                                            .size(11.5)
                                            .color(pal.text_muted),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    });
                });
            });
        }

        // Card 3: Save Backups & 1-Click Restore
        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Save Backups & Restore");
            if self.save_inv.backups.is_empty() {
                helper_text(
                    ui,
                    pal,
                    "No save backups yet. Click \"Backup All Saves\" above before experimenting or updating.",
                );
            } else {
                helper_text(
                    ui,
                    pal,
                    "Restoring a backup automatically creates a safety snapshot of your current saves first.",
                );
                let backups = self.save_inv.backups.clone();
                for bkp in &backups {
                    Frame::new()
                        .fill(pal.card_alt.gamma_multiply(0.65))
                        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.45)))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&bkp.name).size(12.5).strong().color(pal.text));
                                    ui.label(
                                        RichText::new(format!(
                                            "{} slot(s) · Latest: {} ({:.2}%) · {:.0} KB",
                                            bkp.slot_count, bkp.latest_mission, bkp.latest_pct, bkp.total_kb
                                        ))
                                        .size(11.0)
                                        .color(pal.text_muted),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.add(soft_btn("Open", pal)).clicked() {
                                        open_folder(&bkp.path);
                                    }
                                    if ui.add(soft_btn("Restore", pal)).clicked() {
                                        match restore_backup(&self.save_inv, bkp) {
                                            Ok(msg) => {
                                                self.refresh_saves();
                                                self.set_toast(msg);
                                            }
                                            Err(e) => self.set_toast(e),
                                        }
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            }
        });
    }

    fn draw_advanced(&mut self, ui: &mut egui::Ui, pal: &Palette) {
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Launcher & Build");
            ui.checkbox(&mut self.cfg.close_on_launch, "Minimize / close launcher after launching game");
            setting_desc(
                ui,
                pal,
                "Frees launcher memory automatically once the title starts.",
            );
            ui.checkbox(&mut self.cfg.preload_before_launch, "Verify shaders automatically before launch");
            setting_desc(
                ui,
                pal,
                "Runs a fast shader integrity check before booting so new shaders compile upfront.",
            );
            ui.add_space(6.0);
            let shortcut_res = self
                .worker
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .shortcut_result
                .clone();
            ui.horizontal_wrapped(|ui| {
                if ui.add(soft_btn("Create Desktop Shortcut", pal)).clicked() {
                    self.set_toast("Creating Desktop shortcut...");
                    spawn_desktop_shortcut(
                        self.cfg.clone(),
                        Arc::clone(&self.worker),
                        ui.ctx().clone(),
                    );
                }
                if ui.add(soft_btn("Save All Settings", pal)).clicked() {
                    self.save_with_feedback();
                }
                if ui
                    .add(soft_btn("Export Diagnostics (.zip)", pal))
                    .on_hover_text("Bundles latest logs, launcher config, settings.xml, and hardware preflight into a single .zip")
                    .clicked()
                {
                    self.set_toast("Exporting diagnostics bundle...");
                    spawn_export_diagnostics(
                        self.cfg.clone(),
                        self.hw.clone(),
                        self.nvidia_stats.clone(),
                        self.amd_stats.clone(),
                        Arc::clone(&self.worker),
                        ui.ctx().clone(),
                    );
                }
                if ui.add(soft_btn("Check for Updates", pal)).clicked() {
                    if let Ok(mut st) = self.updater.lock() {
                        st.dismissed = false;
                        st.status = UpdateStatus::Idle;
                    }
                    self.set_toast("Checking GitHub for updates...");
                    spawn_update_check(Arc::clone(&self.updater));
                }
                if let Some(Ok(_)) = &shortcut_res {
                    ui.label(RichText::new("Shortcut saved on Desktop").size(12.0).color(pal.cyan));
                } else if let Some(Err(err)) = &shortcut_res {
                    ui.label(RichText::new(format!("Shortcut error: {err}")).size(11.5).color(pal.coral));
                }
            });
            let upd_status = self
                .updater
                .lock()
                .map(|g| g.status.clone())
                .unwrap_or(UpdateStatus::Idle);
            match upd_status {
                UpdateStatus::UpToDate => {
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!("You are on the latest version (v{}).", env!("CARGO_PKG_VERSION")))
                            .size(12.0)
                            .color(pal.cyan),
                    );
                }
                UpdateStatus::Available(release) => {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Update v{} available!", release.version))
                                .size(12.0)
                                .color(pal.peach),
                        );
                        if ui.add(soft_btn("Download Now", pal)).clicked() {
                            spawn_update_download(
                                Arc::clone(&self.updater),
                                release,
                                self.cfg.runtime_dir.clone(),
                            );
                        }
                    });
                }
                UpdateStatus::Downloading { progress, status, .. } => {
                    ui.add_space(6.0);
                    ui.label(RichText::new(status).size(12.0).color(pal.text_muted));
                    ui.add(egui::ProgressBar::new(progress).show_percentage());
                }
                UpdateStatus::ReadyToApply { version, apply_target, is_exe_script } => {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Update v{version} ready to install."))
                                .size(12.0)
                                .color(pal.cyan),
                        );
                        if ui.add(soft_btn("Apply & Restart", pal)).clicked() {
                            if launch_apply_target(&apply_target, is_exe_script) {
                                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                    });
                }
                UpdateStatus::Failed(err) => {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).size(11.5).color(pal.coral));
                }
                UpdateStatus::Idle => {}
            }
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            let hdr = if self.diag_expanded { "v  Diagnostics" } else { ">  Diagnostics" };
            if ui.button(RichText::new(hdr).strong().color(pal.pink)).clicked() {
                self.diag_expanded = !self.diag_expanded;
            }
            setting_desc(
                ui,
                pal,
                "Developer crash breadcrumbs and GPU timing counters (leave off for best FPS).",
            );
            if self.diag_expanded {
                ui.add_space(6.0);
                ui.checkbox(&mut self.cfg.use_diag_build, "Use diagnostics build (target/diag/victory.exe)");
                ui.checkbox(&mut self.cfg.dred, "Enable D3D12 DRED breadcrumbs (VICTORY_D3D12_DRED)");
                ui.checkbox(&mut self.cfg.gpu_timing, "Enable GPU timing (VICTORY_GPU_TIMING)");
                ui.checkbox(&mut self.cfg.timer_log, "Log detailed frame pacing telemetry (VICTORY_TIMER_LOG)");
            }
        });

        ui.add_space(12.0);
        rounded_card(ui, pal, |ui| {
            section_header(ui, pal, "Runtime Log");
            ui.horizontal(|ui| {
                if ui.add(soft_btn("Copy Log", pal)).clicked() {
                    let joined = self.worker.lock().unwrap_or_else(|e| e.into_inner()).logs.join("\n");
                    ui.ctx().copy_text(joined);
                    self.set_toast("Copied log.");
                }
                if ui.add(soft_btn("Clear", pal)).clicked() {
                    self.worker.lock().unwrap_or_else(|e| e.into_inner()).logs.clear();
                }
            });
            ui.add_space(6.0);
            Frame::new()
                .fill(pal.bg_sidebar)
                .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5)))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(8))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("adv_logs_scroll")
                        .max_height(190.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            let logs = self.worker.lock().unwrap_or_else(|e| e.into_inner()).logs.clone();
                            for line in &logs {
                                ui.label(RichText::new(line).monospace().size(11.5).color(pal.text));
                            }
                        });
                });
        });
    }
}

impl eframe::App for MiamiViceApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frame_tick = self.frame_tick.wrapping_add(1);
        let pal = self.palette();
        if self.last_dark_applied != Some(self.cfg.dark_mode) {
            apply_vice_theme(ctx, &pal);
            self.last_dark_applied = Some(self.cfg.dark_mode);
        }

        if let Some(until) = self.toast_until
            && Instant::now() > until
        {
            self.status_toast.clear();
            self.toast_until = None;
        }

        let (dirty, pending_toast, clear_pending, finished_fp, launch_ready) = {
            let mut st = self.worker.lock().unwrap_or_else(|e| e.into_inner());
            let d = st.stats_dirty;
            st.stats_dirty = false;
            let tp = st.toast_pending.take();
            let cp = st.clear_pending_shader_task;
            st.clear_pending_shader_task = false;
            let fp = st.finished_shader_fingerprint.take();
            let lr = st.launch_ready;
            st.launch_ready = false;
            if st.busy {
                ctx.request_repaint_after(Duration::from_millis(80));
            }
            (d, tp, cp, fp, lr)
        };
        if clear_pending {
            self.cfg.pending_shader_task.clear();
        }
        if let Some(fp) = finished_fp {
            self.cfg.last_shader_fingerprint = fp;
        }
        if launch_ready {
            self.save_with_feedback();
            spawn_game(self.cfg.clone(), self.hw.clone(), Arc::clone(&self.worker));
            if self.cfg.close_on_launch {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if let Some(msg) = pending_toast {
            self.set_toast(msg);
        }
        if dirty {
            self.refresh_cache_stats();
        }
        self.advance_bg_gif(ctx);
        handle_borderless_resize(ctx);

        self.draw_merged_topbar(ctx, &pal);
        let sidebar_width = self.draw_sidebar_animated(ctx, &pal);

        egui::CentralPanel::default()
            .frame(Frame::new().fill(pal.bg_base).inner_margin(Margin::same(0)))
            .show(ctx, |ui| {
                if self.tab == Tab::Home {
                    self.draw_home(ctx, ui, &pal);
                } else {
                    // Paint full-bleed edge-to-edge palm backdrop BEFORE inner content margins
                    let full = ui.max_rect();
                    ui.set_clip_rect(full);
                    self.paint_palms_backdrop(ui, full, &pal, if pal.dark { 24 } else { 18 });
                    Frame::new()
                        .inner_margin(Margin::symmetric(24, 18))
                        .show(ui, |ui| {
                            ui.label(RichText::new(self.tab.title()).size(22.0).strong().color(pal.text));
                            ui.label(RichText::new(self.tab.subtitle()).size(12.5).color(pal.text_muted));
                            ui.add_space(12.0);
                            let mut scroll = ScrollArea::vertical().id_salt("main_scroll");
                            if std::env::var("MIAMIVICE_PREVIEW_STATE").as_deref() == Ok("saves_editor") {
                                scroll = scroll.vertical_scroll_offset(285.0);
                            }
                            scroll.show(ui, |ui| {
                                match self.tab {
                                    Tab::Home => {}
                                    Tab::Graphics => self.draw_graphics(ui, &pal),
                                    Tab::Performance => self.draw_performance(ui, &pal),
                                    Tab::Game => self.draw_game(ui, &pal),
                                    Tab::Controls => self.draw_controls(ui, &pal),
                                    Tab::Saves => self.draw_saves(ui, &pal),
                                    Tab::Advanced => self.draw_advanced(ui, &pal),
                                }
                                ui.add_space(14.0);
                            });
                        });
                }
            });

        // Global floating toast pill on non-Home tabs so feedback (Save, Auto-Optimize, Shortcut) is always visible
        if self.tab != Tab::Home && !self.status_toast.is_empty() {
            let sr = ctx.screen_rect();
            egui::Area::new(egui::Id::new("global_toast_pill"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -16.0))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(pal.card.gamma_multiply(0.96))
                        .stroke(Stroke::new(1.2_f32, pal.pink))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.set_max_width((sr.width() - 80.0).max(200.0));
                            ui.label(
                                RichText::new(&self.status_toast)
                                    .size(12.5)
                                    .color(if pal.dark { pal.peach } else { pal.text }),
                            );
                        });
                });
        }

        // Floating edge drawer tab mounted right on the sidebar vertical divider
        let screen_rect = ctx.screen_rect();
        let handle_x = (sidebar_width - 1.0).max(0.0);
        let handle_y = (screen_rect.center().y + 18.0 - 28.0).max(52.0);
        egui::Area::new(egui::Id::new("sidebar_edge_handle"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(handle_x, handle_y))
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(16.0, 56.0), Sense::click());
                let bg = if resp.hovered() { pal.card_alt } else { pal.card };
                let rim = if resp.hovered() { pal.pink } else { pal.border.gamma_multiply(0.8) };
                ui.painter().rect(
                    rect,
                    CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 },
                    bg,
                    Stroke::new(1.0_f32, rim),
                    egui::StrokeKind::Inside,
                );
                // Vector chevron (‹ when open, › when collapsed)
                let cx = rect.center().x;
                let cy = rect.center().y;
                let dx = if self.cfg.sidebar_open { -2.5 } else { 2.5 };
                let chev_col = if resp.hovered() { pal.pink } else { pal.text };
                let chev_st = Stroke::new(1.8_f32, chev_col);
                ui.painter().line_segment([Pos2::new(cx - dx, cy - 5.5), Pos2::new(cx + dx, cy)], chev_st);
                ui.painter().line_segment([Pos2::new(cx + dx, cy), Pos2::new(cx - dx, cy + 5.5)], chev_st);
                if resp.on_hover_text(if self.cfg.sidebar_open { "Collapse sidebar" } else { "Expand sidebar" }).clicked() {
                    self.cfg.sidebar_open = !self.cfg.sidebar_open;
                }
            });

        if let Ok(shot_path) = std::env::var("MIAMIVICE_SCREENSHOT") {
            let captured = ctx.input(|i| {
                i.events.iter().find_map(|ev| match ev {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(img) = captured {
                let raw: Vec<u8> = img
                    .pixels
                    .iter()
                    .flat_map(|c| [c.r(), c.g(), c.b(), c.a()])
                    .collect();
                let _ = image::save_buffer(
                    &shot_path,
                    &raw,
                    img.width() as u32,
                    img.height() as u32,
                    image::ColorType::Rgba8,
                );
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if self.frame_tick == 12 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            } else if self.frame_tick < 25 {
                ctx.request_repaint();
            }
        }
    }
}

fn draw_frame_lock_slider(
    ui: &mut egui::Ui,
    pal: &Palette,
    frame_lock: &mut u32,
    preset: &mut HardwarePreset,
) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Frame Lock").color(pal.text_muted));
        ui.add_space(8.0);
        let mut val = (*frame_lock).min(FRAME_LOCK_UNLIMITED) as f32;
        let resp = ui.add(
            egui::Slider::new(&mut val, 0.0..=(FRAME_LOCK_UNLIMITED as f32))
                .step_by(1.0)
                .show_value(false),
        );
        if resp.changed() {
            *frame_lock = val.round() as u32;
            *preset = HardwarePreset::Custom;
        }
        ui.add_space(8.0);
        let lbl = frame_lock_label(*frame_lock);
        let badge_col = if *frame_lock == FRAME_LOCK_VSYNC {
            pal.cyan
        } else if *frame_lock > FRAME_LOCK_MAX_CAP {
            pal.peach
        } else {
            pal.pink
        };
        ui.label(RichText::new(lbl).strong().color(badge_col));
    });
}

fn rounded_card(ui: &mut egui::Ui, pal: &Palette, body: impl FnOnce(&mut egui::Ui)) {
    let w = (ui.available_width() - 4.0).max(200.0);
    Frame::new()
        .fill(pal.card.gamma_multiply(if pal.dark { 0.90 } else { 0.96 }))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.65)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_min_width((w - 32.0).max(160.0));
            ui.set_max_width((w - 32.0).max(160.0));
            body(ui);
        });
}

fn section_header(ui: &mut egui::Ui, pal: &Palette, title: &str) {
    ui.label(RichText::new(title).size(14.5).strong().color(pal.pink));
    ui.add_space(6.0);
}

fn helper_text(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text).size(12.0).color(pal.text_muted));
    ui.add_space(4.0);
}

fn setting_desc(ui: &mut egui::Ui, pal: &Palette, text: &str) {
    ui.add_space(1.0);
    ui.label(
        RichText::new(text)
            .size(11.0)
            .color(pal.text_muted.gamma_multiply(0.78)),
    );
    ui.add_space(3.0);
}

/// Enables native 8-way edge & corner resizing on our borderless (`decorations = false`) window.
fn handle_borderless_resize(ctx: &egui::Context) {
    let is_max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    if is_max {
        return;
    }
    let rect = ctx.screen_rect();
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let edge = 6.0_f32;
    let corner = 11.0_f32;
    let left = pos.x <= rect.left() + edge;
    let right = pos.x >= rect.right() - edge;
    let top = pos.y <= rect.top() + edge;
    let bottom = pos.y >= rect.bottom() - edge;
    let near_left = pos.x <= rect.left() + corner;
    let near_right = pos.x >= rect.right() - corner;
    let near_top = pos.y <= rect.top() + corner;
    let near_bottom = pos.y >= rect.bottom() - corner;

    use egui::{CursorIcon, ResizeDirection};
    let dir_and_cursor = if (top && near_left) || (left && near_top) {
        Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe))
    } else if (top && near_right) || (right && near_top) {
        Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw))
    } else if (bottom && near_left) || (left && near_bottom) {
        Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw))
    } else if (bottom && near_right) || (right && near_bottom) {
        Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe))
    } else if left {
        Some((ResizeDirection::West, CursorIcon::ResizeHorizontal))
    } else if right {
        Some((ResizeDirection::East, CursorIcon::ResizeHorizontal))
    } else if top {
        Some((ResizeDirection::North, CursorIcon::ResizeVertical))
    } else if bottom {
        Some((ResizeDirection::South, CursorIcon::ResizeVertical))
    } else {
        None
    };

    if let Some((dir, icon)) = dir_and_cursor {
        ctx.set_cursor_icon(icon);
        if ctx.input(|i| i.pointer.primary_pressed()) && !ctx.is_using_pointer() {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}

fn soft_btn<'a>(label: &'a str, pal: &Palette) -> egui::Button<'a> {
    egui::Button::new(RichText::new(label).size(12.5).color(pal.text))
        .fill(pal.card_alt)
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75)))
        .min_size(Vec2::new(88.0, 28.0))
        .corner_radius(CornerRadius::same(6))
}

fn small_round_btn(ui: &mut egui::Ui, pal: &Palette, text: &str, coral: bool) -> bool {
    let btn = egui::Button::new(RichText::new(text).size(14.0).strong().color(pal.text))
        .fill(if coral { pal.coral.gamma_multiply(0.35) } else { pal.card_alt })
        .stroke(Stroke::new(1.0_f32, pal.border))
        .min_size(Vec2::new(26.0, 26.0))
        .corner_radius(CornerRadius::same(6));
    ui.add(btn).clicked()
}

fn path_picker_row(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    value: &mut String,
    is_exe: bool,
    dialog_title: &str,
) -> bool {
    let mut changed = false;
    let label_w = 132.0;
    let btn_w = 34.0;
    let row_w = ui.available_width().min(740.0);
    let field_w = (row_w - label_w - btn_w - 38.0).max(160.0);

    ui.horizontal(|ui| {
        ui.set_max_width(row_w);
        ui.add_sized([label_w, 28.0], egui::Label::new(RichText::new(label).color(pal.text_muted)));
        if ui
            .add_sized(
                [field_w, 28.0],
                egui::TextEdit::singleline(value).margin(Margin::symmetric(10, 6)),
            )
            .changed()
        {
            changed = true;
        }
        let (btn_rect, resp) = ui.allocate_exact_size(Vec2::new(btn_w, 28.0), Sense::click());
        let bg = if resp.hovered() { pal.pink_deep } else { pal.card_alt };
        let fg = if resp.hovered() { Color32::WHITE } else { pal.peach };
        ui.painter().rect(
            btn_rect,
            CornerRadius::same(5),
            bg,
            Stroke::new(1.0_f32, pal.border),
            egui::StrokeKind::Inside,
        );
        paint_folder_icon(ui.painter(), btn_rect.center(), fg);
        if resp.on_hover_text(dialog_title).clicked() {
            let start = PathBuf::from(value.as_str());
            let dir = if is_exe {
                start.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
            } else if start.is_dir() {
                start
            } else {
                PathBuf::from(".")
            };
            let picked = if is_exe {
                rfd::FileDialog::new()
                    .set_title(dialog_title)
                    .set_directory(&dir)
                    .add_filter("Executable", &["exe"])
                    .pick_file()
            } else {
                rfd::FileDialog::new()
                    .set_title(dialog_title)
                    .set_directory(&dir)
                    .pick_folder()
            };
            if let Some(p) = picked {
                *value = p.to_string_lossy().into_owned();
                changed = true;
            }
        }
    });
    ui.add_space(6.0);
    changed
}

fn stat_tile(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    value: &str,
    sub: &str,
    accent: Color32,
) {
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.75))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.6)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(label).size(11.0).color(pal.text_muted));
            ui.label(RichText::new(value).size(15.0).strong().color(accent));
            ui.label(RichText::new(sub).size(10.5).color(pal.text_muted.gamma_multiply(0.85)));
        });
}

fn preflight_pill(
    ui: &mut egui::Ui,
    pal: &Palette,
    label: &str,
    detail: &str,
    ok: bool,
) {
    let dot_col = if ok { pal.cyan } else { pal.peach };
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.65))
        .stroke(Stroke::new(1.0_f32, dot_col.gamma_multiply(0.45)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                let (dot_r, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(dot_r.center(), 3.6, dot_col);
                ui.label(RichText::new(label).size(11.5).strong().color(pal.text));
            });
            ui.label(RichText::new(detail).size(11.0).color(pal.text_muted));
        });
}

fn vendor_cache_panel(
    ui: &mut egui::Ui,
    pal: &Palette,
    title: &str,
    stats: &CacheStats,
    busy: bool,
    accent: Color32,
    on_preload: impl FnOnce(),
    on_clear: impl FnOnce(),
) {
    Frame::new()
        .fill(pal.card_alt.gamma_multiply(0.82))
        .stroke(Stroke::new(1.0_f32, pal.border.gamma_multiply(0.7)))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.label(RichText::new(title).strong().color(accent));
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "Shaders: {} ({:.0} MB)\nPSOs: {} ({:.0} MB)\nTextures: {} ({:.0} MB)",
                    stats.shader_files,
                    stats.shader_mb,
                    stats.pipeline_files,
                    stats.pipeline_mb,
                    stats.texture_files,
                    stats.texture_mb
                ))
                .size(12.0)
                .color(pal.text_muted),
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let pre = egui::Button::new(RichText::new("Preload Cache").size(12.5).strong().color(Color32::WHITE))
                    .fill(pal.magenta)
                    .stroke(Stroke::new(1.0_f32, accent))
                    .min_size(Vec2::new(112.0, 28.0))
                    .corner_radius(CornerRadius::same(6));
                if ui.add_enabled(!busy, pre).clicked() {
                    on_preload();
                }
                if ui.add_enabled(!busy, soft_btn("Clear", pal)).clicked() {
                    on_clear();
                }
            });
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WinBtnKind {
    Minimize,
    Maximize,
    Close,
}

fn top_win_btn(ui: &mut egui::Ui, pal: &Palette, kind: WinBtnKind, tip: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), Sense::click());
    let bg = if resp.hovered() {
        if kind == WinBtnKind::Close {
            pal.coral
        } else {
            pal.card_alt.gamma_multiply(0.85)
        }
    } else {
        Color32::TRANSPARENT
    };
    let fg = if resp.hovered() && kind == WinBtnKind::Close {
        Color32::WHITE
    } else {
        pal.text
    };
    ui.painter().rect_filled(rect, CornerRadius::same(5), bg);
    let c = rect.center();
    let st = Stroke::new(1.5_f32, fg);
    match kind {
        WinBtnKind::Minimize => {
            ui.painter()
                .line_segment([Pos2::new(c.x - 5.0, c.y + 2.0), Pos2::new(c.x + 5.0, c.y + 2.0)], st);
        }
        WinBtnKind::Maximize => {
            ui.painter().rect_stroke(
                Rect::from_center_size(c, Vec2::splat(9.0)),
                CornerRadius::same(2),
                st,
                egui::StrokeKind::Inside,
            );
        }
        WinBtnKind::Close => {
            ui.painter()
                .line_segment([Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)], st);
            ui.painter()
                .line_segment([Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x - 4.0, c.y + 4.0)], st);
        }
    }
    resp.on_hover_text(tip).clicked()
}

fn paint_moon_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32, cutout_bg: Color32) {
    painter.circle_filled(c, r, col);
    painter.circle_filled(Pos2::new(c.x + r * 0.45, c.y - r * 0.35), r * 0.82, cutout_bg);
}

fn paint_sun_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    painter.circle_filled(c, r * 0.52, col);
    let st = Stroke::new(1.5_f32, col);
    for k in 0..8 {
        let a = (k as f32) * std::f32::consts::FRAC_PI_4;
        painter.line_segment(
            [
                Pos2::new(c.x + a.cos() * (r * 0.72), c.y + a.sin() * (r * 0.72)),
                Pos2::new(c.x + a.cos() * r, c.y + a.sin() * r),
            ],
            st,
        );
    }
}

fn paint_alert_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    painter.circle_stroke(c, r, Stroke::new(1.2_f32, col));
    painter.line_segment(
        [Pos2::new(c.x, c.y - r * 0.48), Pos2::new(c.x, c.y + r * 0.14)],
        Stroke::new(1.4_f32, col),
    );
    painter.circle_filled(Pos2::new(c.x, c.y + r * 0.44), 0.9, col);
}

fn paint_pause_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    let bar_w = (r * 0.42).max(2.0);
    let bar_h = r * 2.0;
    let gap = (r * 0.48).max(2.2);
    let left = Rect::from_center_size(Pos2::new(c.x - gap * 0.5 - bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h));
    let right = Rect::from_center_size(Pos2::new(c.x + gap * 0.5 + bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h));
    painter.rect_filled(left, CornerRadius::same(1), col);
    painter.rect_filled(right, CornerRadius::same(1), col);
}

fn paint_cancel_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    let st = Stroke::new(1.8_f32, col);
    painter.line_segment([Pos2::new(c.x - r, c.y - r), Pos2::new(c.x + r, c.y + r)], st);
    painter.line_segment([Pos2::new(c.x + r, c.y - r), Pos2::new(c.x - r, c.y + r)], st);
}

fn paint_gear_icon(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    // Minimalistic thin-stroke gear with teeth cleanly outside the outer ring
    let ring_r = r * 0.60;
    painter.circle_stroke(c, ring_r, Stroke::new(1.5_f32, col));
    painter.circle_stroke(c, r * 0.24, Stroke::new(1.4_f32, col));
    let tooth_st = Stroke::new(1.7_f32, col);
    for k in 0..8 {
        let ang = (k as f32) * std::f32::consts::FRAC_PI_4;
        let p0 = Pos2::new(c.x + ang.cos() * (ring_r + 0.6), c.y + ang.sin() * (ring_r + 0.6));
        let p1 = Pos2::new(c.x + ang.cos() * (r * 0.96), c.y + ang.sin() * (r * 0.96));
        painter.line_segment([p0, p1], tooth_st);
    }
}

fn paint_play_triangle(painter: &egui::Painter, c: Pos2, r: f32, col: Color32) {
    let pts = vec![
        Pos2::new(c.x - r * 0.65, c.y - r),
        Pos2::new(c.x + r * 0.95, c.y),
        Pos2::new(c.x - r * 0.65, c.y + r),
    ];
    painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
}

fn paint_folder_icon(painter: &egui::Painter, c: Pos2, col: Color32) {
    let body = Rect::from_min_size(Pos2::new(c.x - 8.0, c.y - 4.0), Vec2::new(16.0, 11.0));
    let tab = Rect::from_min_size(Pos2::new(c.x - 8.0, c.y - 7.0), Vec2::new(7.0, 4.0));
    painter.rect_filled(tab, CornerRadius::same(2), col);
    painter.rect_filled(body, CornerRadius::same(2), col);
}

fn apply_vice_theme(ctx: &egui::Context, pal: &Palette) {
    let mut style = (*ctx.style()).clone();
    style.visuals = if pal.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.spacing.item_spacing = Vec2::new(10.0, 7.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.visuals.window_fill = pal.bg_base;
    style.visuals.panel_fill = pal.bg_base;
    style.visuals.extreme_bg_color = pal.bg_sidebar;
    style.visuals.faint_bg_color = pal.card_alt;
    style.visuals.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 16,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(15, 6, 30, if pal.dark { 160 } else { 55 }),
    };

    let round = CornerRadius::same(6);
    style.visuals.widgets.noninteractive.bg_fill = pal.card;
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.5));
    style.visuals.widgets.noninteractive.corner_radius = round;

    style.visuals.widgets.inactive.bg_fill = pal.card_alt;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border.gamma_multiply(0.75));
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.inactive.corner_radius = round;

    style.visuals.widgets.hovered.bg_fill = pal.card_alt;
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, pal.pink);
    style.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text);
    style.visuals.widgets.hovered.corner_radius = round;

    style.visuals.widgets.active.bg_fill = pal.magenta;
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, pal.peach);
    style.visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.corner_radius = round;

    style.visuals.selection.bg_fill = pal.pink_deep.gamma_multiply(if pal.dark { 0.85 } else { 0.28 });
    style.visuals.selection.stroke = Stroke::new(1.2_f32, pal.pink);
    ctx.set_style(style);
}

fn clear_vendor_cache(dir: &Path, worker: &Arc<Mutex<WorkerState>>) {
    for sub in ["shaders", "pipelines", "textures"] {
        let target = dir.join(sub);
        if target.exists() {
            let _ = std::fs::remove_dir_all(&target);
            let _ = std::fs::create_dir_all(&target);
        }
    }
    worker
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_log(format!("Cleared shader/pipeline/texture cache in {}", dir.display()));
}
